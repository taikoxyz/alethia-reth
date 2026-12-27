//! Error type for backfill operations.

use crate::OpProofsStorageError;
use alloy_primitives::B256;
use reth_execution_errors::StateRootError;
use reth_provider::ProviderError;

/// Error type for backfill operations.
#[derive(Debug, thiserror::Error)]
pub enum BackfillError {
    /// Error bubbled up from proofs storage operations.
    #[error(transparent)]
    Storage(#[from] OpProofsStorageError),
    /// Error from reth provider operations.
    #[error(transparent)]
    Provider(#[from] ProviderError),
    /// State root computation failed.
    #[error(transparent)]
    StateRoot(#[from] StateRootError),
    /// Reth has pruned data needed to recompute the per-block diff.
    ///
    /// Backfill reconstructs each block's state delta from MDBX changesets (via
    /// `from_reverts`). When reth prunes a block it typically prunes the body AND the
    /// account/storage changesets together; the empty revert that comes back would otherwise
    /// surface as a misleading [`Self::StateRootMismatch`]. Detected when the per-block revert is
    /// empty *and* the block actually changed state (`header_n.state_root !=
    /// header_prev.state_root`).
    #[error(
        "Block #{0} has been pruned by reth (changesets missing); cannot backfill. \
         Re-sync reth without history pruning, or reduce the backfill window."
    )]
    BlockBodyPruned(u64),
    /// Computed state root does not match the expected root from the header.
    #[error(
        "State root mismatch at block {block_number}: computed {computed:?}, expected {expected:?}"
    )]
    StateRootMismatch {
        /// Block number being validated (the block whose before-state is being checked).
        block_number: u64,
        /// Computed root from the proofs storage overlay.
        computed: B256,
        /// Expected root from reth's block header.
        expected: B256,
    },
}
