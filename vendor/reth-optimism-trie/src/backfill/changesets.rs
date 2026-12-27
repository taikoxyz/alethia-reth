//! Per-block backfill diff computation. See [`compute_block_backfill_diff`].
//!
//! Reads the trie via caller-supplied cursor factories — typically a history-aware
//! factory at `max_block_number = N` over the proofs storage (making per-block cost
//! scale with the block's diff size, not the backfill window).

use crate::backfill::error::BackfillError;
use alloy_primitives::BlockNumber;
use reth_primitives_traits::AlloyBlockHeader;
use reth_provider::{ChangeSetReader, HeaderProvider, ProviderError, StorageChangeSetReader};
use reth_trie::{
    StateRoot,
    hashed_cursor::{HashedCursorFactory, HashedPostStateCursorFactory},
    trie_cursor::TrieCursorFactory,
};
use reth_trie_common::{HashedPostStateSorted, updates::TrieUpdatesSorted};
use reth_trie_db::DatabaseHashedPostState;

/// Compute the backfill diff for `block_number`:
/// - `HashedPostStateSorted` — per-block leaf revert (state before block N ran), reused as
///   `BlockStateDiff::sorted_post_state`.
/// - `TrieUpdatesSorted` — trie-node before-values for paths block N touched, written into the four
///   `V2*TrieChangeSets` tables by `prepend_block`.
///
/// The trie + hashed cursor factories must read state **at the start of the step**, i.e. after
/// block N ran: history-aware cursors at `max_block_number = N`.
pub(super) fn compute_block_backfill_diff<P, T, H>(
    reth_provider: &P,
    trie_cursor_factory: T,
    hashed_cursor_factory: H,
    block_number: BlockNumber,
) -> Result<(TrieUpdatesSorted, HashedPostStateSorted), BackfillError>
where
    P: ChangeSetReader + HeaderProvider + StorageChangeSetReader,
    T: TrieCursorFactory + Clone,
    H: HashedCursorFactory + Clone,
{
    let individual_state_revert =
        HashedPostStateSorted::from_reverts(reth_provider, block_number..=block_number)?;

    // Reth prunes the per-block changesets together with the body. An empty revert means either:
    // (a) the block genuinely changed nothing — header[N].state_root == header[N-1].state_root, or
    // (b) reth has pruned the changesets we need.
    // Fail fast on (b) with an accurate error; (a) is a legal no-op and falls through.
    if individual_state_revert.is_empty() && block_number > 0 {
        let state_root_n = reth_provider
            .header_by_number(block_number)?
            .ok_or_else(|| ProviderError::HeaderNotFound(block_number.into()))?
            .state_root();
        let state_root_prev = reth_provider
            .header_by_number(block_number - 1)?
            .ok_or_else(|| ProviderError::HeaderNotFound((block_number - 1).into()))?
            .state_root();
        if state_root_n != state_root_prev {
            return Err(BackfillError::BlockBodyPruned(block_number));
        }
    }

    let trie_changesets = compute_trie_changesets_against_proofs(
        trie_cursor_factory,
        hashed_cursor_factory,
        &individual_state_revert,
    )?;
    Ok((trie_changesets, individual_state_revert))
}

/// Recover the previous trie nodes for a reverse step using the current proof window.
fn compute_trie_changesets_against_proofs<T, H>(
    trie_cursor_factory: T,
    hashed_cursor_factory: H,
    individual_state_revert: &HashedPostStateSorted,
) -> Result<TrieUpdatesSorted, BackfillError>
where
    T: TrieCursorFactory + Clone,
    H: HashedCursorFactory + Clone,
{
    // Apply block N's leaf revert as a state overlay on top of the supplied
    // trie cursor at max=N. The returned `TrieUpdates` describes trie@N-1
    // relative to the cursor's view at max=N for the paths block N touched —
    // which is the changeset we want (`Some` for modified/destroyed, `None`
    // for newly created branches).
    let prefix_sets = individual_state_revert.construct_prefix_sets().freeze();
    let (_, trie_updates) = StateRoot::new(
        trie_cursor_factory,
        HashedPostStateCursorFactory::new(hashed_cursor_factory, individual_state_revert),
    )
    .with_prefix_sets(prefix_sets)
    .root_with_updates()?;
    Ok(trie_updates.into_sorted())
}
