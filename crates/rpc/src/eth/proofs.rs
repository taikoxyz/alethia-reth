//! Proof-history backed override for `eth_getProof`.

use crate::proof_state::{ProofHistoryReadiness, ProofHistoryStateProviderFactory};
use alloy_eips::BlockId;
use alloy_primitives::Address;
use alloy_rpc_types_eth::EIP1186AccountProofResponse;
use alloy_serde::JsonStorageKey;
use jsonrpsee::{core::RpcResult, proc_macros::rpc};
use reth_optimism_trie::{MdbxProofsStorage, OpProofsStorage};
use reth_rpc_eth_api::helpers::FullEthApi;
use reth_rpc_eth_types::EthApiError;
use reth_rpc_server_types::constants::DEFAULT_MAX_PROOF_SLOTS;
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Maximum number of concurrent `eth_getProof` computations.
///
/// Each request walks proof-history tries on the blocking pool; the cap keeps a proof storm from
/// starving the pool (stock reth similarly gates `eth_getProof` behind a shared permit).
const MAX_CONCURRENT_PROOF_REQUESTS: usize = 32;

/// Rejects a proof request for more storage keys than [`DEFAULT_MAX_PROOF_SLOTS`].
///
/// Copies the key-count check inlined in reth's `EthState::get_proof` (paradigmxyz/reth#27716),
/// which this override replaces. Re-check upstream's early rejections on every reth bump.
fn ensure_proof_key_count(key_count: usize) -> Result<(), EthApiError> {
    if key_count > DEFAULT_MAX_PROOF_SLOTS {
        return Err(EthApiError::InvalidParams(format!(
            "storage key count {key_count} exceeds limit {DEFAULT_MAX_PROOF_SLOTS}",
        )));
    }
    Ok(())
}

/// RPC server trait for Taiko proof-history backed `eth_getProof`.
#[rpc(server, namespace = "eth")]
pub trait TaikoEthProofApi {
    /// Returns account and storage values with Merkle proofs at a block.
    #[method(name = "getProof")]
    async fn get_proof(
        &self,
        address: Address,
        keys: Vec<JsonStorageKey>,
        block_id: Option<BlockId>,
    ) -> RpcResult<EIP1186AccountProofResponse>;
}

/// `eth_` namespace override that uses proof-history state for account proofs.
#[derive(Debug, Clone)]
pub struct TaikoEthProofExt<Eth> {
    /// Factory for sidecar-backed state providers.
    state_provider_factory: ProofHistoryStateProviderFactory<Eth, Arc<MdbxProofsStorage>>,
    /// Semaphore limiting concurrent proof computations.
    semaphore: Arc<Semaphore>,
}

impl<Eth> TaikoEthProofExt<Eth>
where
    Eth: FullEthApi + Send + Sync + 'static,
{
    /// Creates a new proof-history backed `eth_getProof` override.
    pub fn new(
        eth_api: Eth,
        storage: OpProofsStorage<Arc<MdbxProofsStorage>>,
        readiness: ProofHistoryReadiness,
    ) -> Self {
        Self {
            state_provider_factory: ProofHistoryStateProviderFactory::new(
                eth_api, storage, readiness,
            ),
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_PROOF_REQUESTS)),
        }
    }
}

impl<Eth> TaikoEthProofApiServer for TaikoEthProofExt<Eth>
where
    Eth: FullEthApi + Send + Sync + 'static,
{
    /// Rejects requests over reth's storage-key cap before taking a permit, as upstream does.
    async fn get_proof(
        &self,
        address: Address,
        keys: Vec<JsonStorageKey>,
        block_id: Option<BlockId>,
    ) -> RpcResult<EIP1186AccountProofResponse> {
        ensure_proof_key_count(keys.len())?;

        let storage_keys = keys.iter().map(JsonStorageKey::as_b256).collect::<Vec<_>>();
        let proof = self
            .state_provider_factory
            .with_block_state(&self.semaphore, block_id.unwrap_or_default(), move |state| {
                state.proof(address, &storage_keys).map_err(EthApiError::from)
            })
            .await
            .map_err(Into::into)?;

        Ok(proof.into_eip1186_response(keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_key_count_is_capped() {
        assert!(ensure_proof_key_count(DEFAULT_MAX_PROOF_SLOTS).is_ok());

        let err = ensure_proof_key_count(DEFAULT_MAX_PROOF_SLOTS + 1).unwrap_err();
        let expected = format!(
            "storage key count {} exceeds limit {DEFAULT_MAX_PROOF_SLOTS}",
            DEFAULT_MAX_PROOF_SLOTS + 1
        );
        assert!(
            matches!(&err, EthApiError::InvalidParams(msg) if *msg == expected),
            "unexpected error: {err:?}"
        );
    }
}
