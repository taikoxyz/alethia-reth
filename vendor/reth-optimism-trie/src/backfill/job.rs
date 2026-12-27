//! [`BackfillJob`] implementation.

use super::{changesets::compute_block_backfill_diff, error::BackfillError};
use crate::{
    BlockStateDiff, OpProofsBackfillProvider, OpProofsBackfillStore,
    OpProofsHashedAccountCursorFactory, OpProofsProviderRO, OpProofsTrieCursorFactory,
    proof::DatabaseStateRoot,
};
use alloy_eips::{NumHash, eip1898::BlockWithParent};
use alloy_primitives::BlockNumber;
use reth_primitives_traits::AlloyBlockHeader;
use reth_provider::{
    BlockHashReader, ChangeSetReader, HeaderProvider, ProviderError, StorageChangeSetReader,
};
use reth_trie::StateRoot;
use reth_trie_common::HashedPostState;

/// Default number of blocks written per MDBX transaction.
///
/// `25` measured ~2.6× throughput on a 1.296M-block op-mainnet backfill and sits at the sweet
/// spot on the K sweep: bitmap + commit amortization has done most of its work, but the open
/// tx's dirty-page pressure hasn't yet started slowing cursor reads. Tune via
/// [`BackfillJob::with_batch_size`].
pub const DEFAULT_BACKFILL_BATCH_SIZE: usize = 25;

/// Backfill job for proofs storage.
#[derive(Debug)]
pub struct BackfillJob<P, S: OpProofsBackfillStore + Send> {
    /// Canonical source of block and state history.
    provider: P,
    /// Destination whose lower bound moves toward genesis.
    storage: S,
    /// Blocks per MDBX transaction; see [`DEFAULT_BACKFILL_BATCH_SIZE`].
    batch_size: usize,
}

impl<P, S: OpProofsBackfillStore + Send> BackfillJob<P, S> {
    /// Create a new backfill job using [`DEFAULT_BACKFILL_BATCH_SIZE`].
    pub const fn new(provider: P, storage: S) -> Self {
        Self { provider, storage, batch_size: DEFAULT_BACKFILL_BATCH_SIZE }
    }

    /// Override the batch size (number of blocks per MDBX transaction).
    ///
    /// `batch_size` is clamped to `1` if zero — backfill needs to make per-block progress.
    pub fn with_batch_size(mut self, batch_size: usize) -> Self {
        self.batch_size = batch_size.max(1);
        self
    }
}

impl<P, S> BackfillJob<P, S>
where
    P: BlockHashReader + ChangeSetReader + HeaderProvider + StorageChangeSetReader,
    S: OpProofsBackfillStore + Send,
{
    /// Backfill proofs data down to `target_earliest_block`.
    ///
    /// Extends the stored proof window from `[earliest, latest]` backward to
    /// `[target_earliest_block, latest]`. Blocks are written in batches of
    /// [`Self::with_batch_size`] (default [`DEFAULT_BACKFILL_BATCH_SIZE`]) — each batch holds
    /// one MDBX transaction open across K blocks and commits once, amortizing fsync cost.
    /// A crash mid-batch loses at most K blocks of progress; on restart, resume from the
    /// current `earliest`.
    ///
    /// Returns immediately if `target_earliest_block >= current earliest`.
    pub fn run(&self, target_earliest_block: u64) -> Result<(), BackfillError> {
        let current_earliest = self.storage.provider_ro()?.get_earliest_block()?;

        if target_earliest_block >= current_earliest.number {
            return Ok(());
        }

        let mut next_block = current_earliest.number;
        while next_block > target_earliest_block {
            let batch_end =
                next_block.saturating_sub(self.batch_size as u64).max(target_earliest_block);

            let bp = self.storage.backfill_provider()?;
            for block_number in (batch_end + 1..=next_block).rev() {
                self.backfill_block(&bp, block_number)?;
            }
            bp.commit()?;
            next_block = batch_end;
        }

        Ok(())
    }

    /// Extend the window by one block. Called inside [`Self::run`] with the batch's shared open RW
    /// provider; reads in [`Self::compute_diff_via`] go through it so same-tx writes from earlier
    /// iterations are visible.
    fn backfill_block(
        &self,
        bp: &S::BackfillProvider<'_>,
        block_number: BlockNumber,
    ) -> Result<(), BackfillError> {
        let block_ref = self.resolve_block_ref(block_number)?;
        let diff = self.compute_diff_via(bp, block_number)?;
        bp.prepend_block(block_ref, diff)?;
        self.validate_state_root(bp, block_number)
    }

    /// Resolve the `(block, parent)` hashes for `block_number` from reth.
    fn resolve_block_ref(
        &self,
        block_number: BlockNumber,
    ) -> Result<BlockWithParent, BackfillError> {
        let block_hash = self
            .provider
            .block_hash(block_number)?
            .ok_or_else(|| ProviderError::HeaderNotFound(block_number.into()))?;
        let parent_hash = self
            .provider
            .block_hash(block_number - 1)?
            .ok_or_else(|| ProviderError::HeaderNotFound((block_number - 1).into()))?;
        Ok(BlockWithParent { block: NumHash::new(block_number, block_hash), parent: parent_hash })
    }

    /// Compute the per-block backfill diff (trie node + leaf before-values).
    /// `bp` is the open RW backfill provider, so cursors see the blocks this batch has already
    /// prepended in the same MDBX transaction.
    fn compute_diff_via(
        &self,
        bp: &S::BackfillProvider<'_>,
        block_number: BlockNumber,
    ) -> Result<BlockStateDiff, BackfillError> {
        // History-aware cursors at `max_block_number = block_number`.
        let (sorted_trie_updates, sorted_post_state) = compute_block_backfill_diff(
            &self.provider,
            OpProofsTrieCursorFactory::new(bp, block_number),
            OpProofsHashedAccountCursorFactory::new(bp, block_number),
            block_number,
        )?;
        Ok(BlockStateDiff { sorted_trie_updates, sorted_post_state })
    }

    /// Validate the just-prepended diff by computing a full state root at
    /// `block_number - 1` against the open backfill provider (which sees its
    /// own uncommitted writes) and comparing to the reth header.
    fn validate_state_root(
        &self,
        bp: &S::BackfillProvider<'_>,
        block_number: BlockNumber,
    ) -> Result<(), BackfillError> {
        let expected = self
            .provider
            .header_by_number(block_number - 1)?
            .ok_or_else(|| ProviderError::HeaderNotFound((block_number - 1).into()))?
            .state_root();
        let computed = StateRoot::overlay_root(bp, block_number - 1, HashedPostState::default())?;
        if computed != expected {
            return Err(BackfillError::StateRootMismatch { block_number, computed, expected });
        }
        Ok(())
    }
}
