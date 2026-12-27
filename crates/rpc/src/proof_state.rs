//! Proof-history backed state provider factory for RPC execution witnesses.

use alloy_eips::BlockId;
use reth_optimism_trie::{
    OpProofsStorage, OpProofsStore, api::OpProofsProviderRO, provider::OpProofsStateProviderRef,
};
use reth_provider::{
    BlockIdReader, BlockNumReader, ProviderError, ProviderResult, StateProvider, StateProviderBox,
};
use reth_rpc_eth_api::helpers::FullEthApi;
use reth_rpc_eth_types::EthApiError;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Semaphore;
use tracing::{debug, warn};

/// Shared flag tracking whether proof-history storage is reconciled against canonical state.
///
/// The sidecar sets the flag once startup reconciliation (or lag recovery) has validated the
/// stored bounds against canonical block hashes, and clears it while reconciliation is pending.
/// The RPC layer refuses to serve proof-history state while the flag is clear: after an
/// ungraceful restart the stored head can describe a branch the canonical chain no longer
/// follows, and bounds alone cannot tell. The flag cannot cover a divergence that has not been
/// *detected* yet (in-flight snapshots, un-received notifications); it closes the known-waiting
/// window where the sidecar itself knows storage is unvalidated.
#[derive(Debug, Clone, Default)]
pub struct ProofHistoryReadiness(Arc<AtomicBool>);

impl ProofHistoryReadiness {
    /// Creates a readiness handle that starts not ready.
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks proof-history storage as reconciled with canonical state.
    pub fn set_ready(&self) {
        self.0.store(true, Ordering::Release);
    }

    /// Marks proof-history storage as pending reconciliation.
    pub fn set_not_ready(&self) {
        self.0.store(false, Ordering::Release);
    }

    /// Returns whether proof-history storage is reconciled with canonical state.
    pub fn is_ready(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Maximum distance behind the canonical tip for which an uncovered proof request may fall back
/// to canonical (revert-overlay) state instead of erroring.
///
/// The canonical fallback materializes per-block changesets from the requested block up to the
/// tip, so its cost grows without bound as the request moves into deep history. Near-tip misses
/// (sidecar catch-up lag, persistence gap) stay well within this bound; anything beyond it is
/// rejected instead of risking minutes of CPU and an OOM-sized overlay per request.
const PROOF_HISTORY_CANONICAL_FALLBACK_MAX_DISTANCE: u64 = 1024;

/// Returns whether an uncovered `block_number` falls below the retained window (pruned), as opposed
/// to ahead of it (the sidecar is still catching up) or with storage not yet initialized.
///
/// A pruned miss is a genuine gap worth a `WARN`; an ahead/uninitialized miss is expected and
/// transient, so it should not spam `WARN` on every `eth_getProof` call while proof-history lags.
fn proof_history_miss_is_pruned(block_number: u64, bounds: Option<(u64, u64)>) -> bool {
    matches!(bounds, Some((earliest, _)) if block_number < earliest)
}

/// Returns whether an uncovered `block_number` is close enough to the canonical tip to fall back
/// to canonical (revert-overlay) state instead of erroring.
fn proof_history_fallback_allowed(block_number: u64, canonical_tip: u64) -> bool {
    canonical_tip.saturating_sub(block_number) <= PROOF_HISTORY_CANONICAL_FALLBACK_MAX_DISTANCE
}

/// Returns whether proof-history storage may serve `block_number`: it must be within the retained
/// bounds *and* the bounds must have been reconciled against canonical state.
///
/// `bounds` is `Some((earliest, latest))` when storage is initialized, `None` when it is empty.
fn proof_history_can_serve(
    reconciled: bool,
    block_number: u64,
    bounds: Option<(u64, u64)>,
) -> bool {
    reconciled &&
        matches!(bounds, Some((earliest, latest)) if (earliest..=latest).contains(&block_number))
}

/// Creates state providers that overlay OP Proofs history on top of canonical state.
#[derive(Debug, Clone)]
pub struct ProofHistoryStateProviderFactory<Eth, Storage> {
    /// Ethereum RPC API used to resolve block ids and canonical historical state.
    eth_api: Eth,
    /// Proof-history storage containing retained trie nodes and hashed leaves.
    storage: OpProofsStorage<Storage>,
    /// Whether the sidecar has reconciled the stored bounds against canonical state.
    readiness: ProofHistoryReadiness,
}

impl<Eth, Storage> ProofHistoryStateProviderFactory<Eth, Storage> {
    /// Creates a new proof-history state provider factory.
    pub const fn new(
        eth_api: Eth,
        storage: OpProofsStorage<Storage>,
        readiness: ProofHistoryReadiness,
    ) -> Self {
        Self { eth_api, storage, readiness }
    }
}

impl<Eth, Storage> ProofHistoryStateProviderFactory<Eth, Storage>
where
    Eth: FullEthApi + Send + Sync + 'static,
    Storage: OpProofsStore + Clone + 'static,
{
    /// Resolves a block id to its canonical block number and base canonical state provider.
    pub async fn resolve_block_state(
        &self,
        block_id: BlockId,
    ) -> ProviderResult<(u64, StateProviderBox)> {
        let block_number = self
            .eth_api
            .provider()
            .block_number_for_id(block_id)?
            .ok_or(EthApiError::HeaderNotFound(block_id))
            .map_err(ProviderError::other)?;
        let canonical_state =
            self.eth_api.state_at_block_id(block_id).await.map_err(ProviderError::other)?;
        Ok((block_number, canonical_state))
    }

    /// Runs `read` on a blocking worker against the proof-history state of `block_id`, holding a
    /// permit of the caller's `semaphore`.
    pub(crate) async fn with_block_state<T: Send + 'static>(
        &self,
        semaphore: &Arc<Semaphore>,
        block_id: BlockId,
        read: impl FnOnce(&dyn StateProvider) -> Result<T, EthApiError> + Send + 'static,
    ) -> Result<T, Eth::Error> {
        // The blocking task outlives a cancelled request, so it must own the permit.
        let permit =
            semaphore.clone().acquire_owned().await.expect("the semaphore is never closed");
        let (block_number, canonical_state) =
            self.resolve_block_state(block_id).await.map_err(EthApiError::from)?;
        let factory = self.clone();
        self.eth_api
            .spawn_blocking_io(move |_| {
                let _permit = permit;
                let state_provider = factory
                    .state_provider_at(canonical_state, block_number)
                    .map_err(EthApiError::from)?;
                Ok(read(&*state_provider)?)
            })
            .await
    }

    /// Wraps a resolved canonical state provider with proof-history state for `block_number`.
    ///
    /// The returned provider serves account and storage reads from proof-history storage while
    /// delegating non-state lookups, such as bytecode and block hashes, to the canonical provider.
    /// An uncovered block falls back to the canonical provider within
    /// [`PROOF_HISTORY_CANONICAL_FALLBACK_MAX_DISTANCE`] of the tip and is rejected beyond it.
    ///
    /// Opens a proof-history read snapshot and performs trie I/O: call from a blocking context.
    pub fn state_provider_at(
        &self,
        canonical_state: StateProviderBox,
        block_number: u64,
    ) -> ProviderResult<Box<dyn StateProvider + '_>> {
        let provider_ro = self.storage.provider_ro().map_err(ProviderError::from)?;

        let bounds = match provider_ro.get_proof_window() {
            Ok(window) => Some((window.earliest.number, window.latest.number)),
            Err(reth_optimism_trie::OpProofsStorageError::NoBlocksFound) => None,
            Err(err) => return Err(ProviderError::from(err)),
        };

        let reconciled = self.readiness.is_ready();
        if !proof_history_can_serve(reconciled, block_number, bounds) {
            let canonical_tip = self.eth_api.provider().best_block_number()?;
            if !proof_history_fallback_allowed(block_number, canonical_tip) {
                let distance = canonical_tip.saturating_sub(block_number);
                warn!(
                    target: "reth::taiko::proof_history",
                    block_number,
                    reconciled,
                    ?bounds,
                    distance,
                    "refusing canonical-state fallback for deep-history proof request"
                );
                return Err(ProviderError::other(std::io::Error::other(format!(
                    "block {block_number} cannot be served from proof-history storage (reconciled: \
                     {reconciled}, retained bounds: {bounds:?}) and lies {distance} blocks behind \
                     the canonical tip; deep-history proofs cannot be served from canonical \
                     fallback state"
                ))));
            }
            if reconciled && proof_history_miss_is_pruned(block_number, bounds) {
                warn!(
                    target: "reth::taiko::proof_history",
                    block_number,
                    ?bounds,
                    "proof-history has pruned requested block; serving from canonical state"
                );
            } else {
                debug!(
                    target: "reth::taiko::proof_history",
                    block_number,
                    reconciled,
                    ?bounds,
                    "proof-history does not cover requested block yet; serving from canonical state"
                );
            }
            return Ok(canonical_state);
        }

        Ok(Box::new(OpProofsStateProviderRef::new(canonical_state, provider_ro, block_number)))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ProofHistoryReadiness, proof_history_can_serve, proof_history_fallback_allowed,
        proof_history_miss_is_pruned,
    };

    #[test]
    fn serves_only_reconciled_blocks_within_the_retained_window() {
        let bounds = Some((100, 200));
        // A block above the latest stored one must fall back to canonical state.
        for (block, covered) in [(99, false), (100, true), (200, true), (201, false)] {
            assert_eq!(proof_history_can_serve(true, block, bounds), covered, "block {block}");
            // Until reconciliation, the stored bounds may describe a branch that is not canonical.
            assert!(!proof_history_can_serve(false, block, bounds), "block {block}");
        }
        assert!(!proof_history_can_serve(true, 150, None));
    }

    #[test]
    fn only_a_miss_below_the_window_is_pruned() {
        assert!(proof_history_miss_is_pruned(99, Some((100, 200))));
        assert!(!proof_history_miss_is_pruned(201, Some((100, 200))));
        assert!(!proof_history_miss_is_pruned(150, None));
    }

    #[test]
    fn canonical_fallback_is_bounded_by_distance_from_the_tip() {
        assert!(proof_history_fallback_allowed(100, 1124));
        assert!(!proof_history_fallback_allowed(100, 1125));
        // A block above the tip has no look-back distance.
        assert!(proof_history_fallback_allowed(1000, 900));
    }

    #[test]
    fn readiness_starts_not_ready_and_toggles() {
        let readiness = ProofHistoryReadiness::new();

        assert!(!readiness.is_ready());
        readiness.set_ready();
        assert!(readiness.is_ready());
        readiness.set_not_ready();
        assert!(!readiness.is_ready());
    }
}
