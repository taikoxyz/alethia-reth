//! Storage wrapper that records metrics for all operations.

use crate::{
    BlockStateDiff, OpProofsStorageResult, OpProofsStore,
    api::{
        InitialStateAnchor, OpProofsInitProvider, OpProofsProviderRO, OpProofsProviderRw,
        ProofWindowRange, WriteCounts,
    },
    cursor,
};
use alloy_eips::{BlockNumHash, NumHash, eip1898::BlockWithParent};
use alloy_primitives::{B256, U256, map::HashMap};
use metrics::{Gauge, Histogram};
use reth_db::DatabaseError;
use reth_metrics::Metrics;
use reth_primitives_traits::Account;
use reth_trie::{
    hashed_cursor::{HashedCursor, HashedStorageCursor},
    trie_cursor::{TrieCursor, TrieStorageCursor},
};
use reth_trie_common::{BranchNodeCompact, Nibbles};
use std::{
    fmt::Debug,
    future::Future,
    ops::RangeInclusive,
    sync::Arc,
    time::{Duration, Instant},
};
use strum::{EnumCount, EnumIter, IntoEnumIterator};

/// Alias for [`OpProofsStoreWithMetrics`].
pub type OpProofsStorage<S> = OpProofsStoreWithMetrics<S>;

/// Alias for [`TrieCursor`](cursor::OpProofsTrieCursor) with metrics layer.
pub type OpProofsTrieCursor<C> = cursor::OpProofsTrieCursor<OpProofsTrieCursorWithMetrics<C>>;

/// Alias for [`OpProofsHashedAccountCursor`](cursor::OpProofsHashedAccountCursor) with metrics
/// layer.
pub type OpProofsHashedAccountCursor<C> =
    cursor::OpProofsHashedAccountCursor<OpProofsHashedCursorWithMetrics<C>>;

/// Alias for [`OpProofsHashedStorageCursor`](cursor::OpProofsHashedStorageCursor) with metrics
/// layer.
pub type OpProofsHashedStorageCursor<C> =
    cursor::OpProofsHashedStorageCursor<OpProofsHashedCursorWithMetrics<C>>;

/// Types of storage operations that can be tracked.
#[derive(Debug, Clone, Copy, Eq, PartialEq, Hash, EnumCount, EnumIter)]
pub enum StorageOperation {
    /// Store account trie branch
    StoreAccountBranch,
    /// Store storage trie branch
    StoreStorageBranch,
    /// Store hashed account
    StoreHashedAccount,
    /// Store hashed storage
    StoreHashedStorage,
    /// Trie cursor seek exact operation
    TrieCursorSeekExact,
    /// Trie cursor seek
    TrieCursorSeek,
    /// Trie cursor next
    TrieCursorNext,
    /// Trie cursor current
    TrieCursorCurrent,
    /// Hashed cursor seek
    HashedCursorSeek,
    /// Hashed cursor next
    HashedCursorNext,
}

impl StorageOperation {
    /// Returns the operation as a string for metrics labels.
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::StoreAccountBranch => "store_account_branch",
            Self::StoreStorageBranch => "store_storage_branch",
            Self::StoreHashedAccount => "store_hashed_account",
            Self::StoreHashedStorage => "store_hashed_storage",
            Self::TrieCursorSeekExact => "trie_cursor_seek_exact",
            Self::TrieCursorSeek => "trie_cursor_seek",
            Self::TrieCursorNext => "trie_cursor_next",
            Self::TrieCursorCurrent => "trie_cursor_current",
            Self::HashedCursorSeek => "hashed_cursor_seek",
            Self::HashedCursorNext => "hashed_cursor_next",
        }
    }
}

/// Metrics tracking the range of blocks available for proof generation.
#[derive(Metrics, Clone)]
#[metrics(scope = "optimism_trie.proof_window")]
pub struct ProofWindowMetrics {
    /// Earliest block number available in the proof window.
    pub earliest: Gauge,
    /// Latest block number available in the proof window.
    pub latest: Gauge,
}

/// Metrics for storage operations.
#[derive(Debug)]
pub struct StorageMetrics {
    /// Cache of operation metrics handles, keyed by (operation, context)
    operations: HashMap<StorageOperation, OperationMetrics>,
    /// Proof window metrics
    pub proof_window: ProofWindowMetrics,
}

impl StorageMetrics {
    /// Create a new metrics instance with pre-allocated handles.
    pub fn new() -> Self {
        Self {
            operations: Self::generate_operation_handles(),
            proof_window: ProofWindowMetrics::new_with_labels(&[] as &[(&str, &str)]),
        }
    }

    /// Generate metric handles for all operation and context combinations.
    fn generate_operation_handles() -> HashMap<StorageOperation, OperationMetrics> {
        let mut operations =
            HashMap::with_capacity_and_hasher(StorageOperation::COUNT, Default::default());
        for operation in StorageOperation::iter() {
            operations.insert(
                operation,
                OperationMetrics::new_with_labels(&[("operation", operation.as_str())]),
            );
        }
        operations
    }

    /// Record a storage operation with timing.
    pub fn record_operation<R>(&self, operation: StorageOperation, f: impl FnOnce() -> R) -> R {
        if let Some(metrics) = self.operations.get(&operation) { metrics.record(f) } else { f() }
    }

    /// Record a storage operation with timing (async version).
    pub async fn record_operation_async<F, R>(&self, operation: StorageOperation, f: F) -> R
    where
        F: Future<Output = R>,
    {
        let start = Instant::now();
        let result = f.await;
        let duration = start.elapsed();

        if let Some(metrics) = self.operations.get(&operation) {
            metrics.record_duration(duration);
        }

        result
    }

    /// Record a pre-measured duration for an operation.
    pub fn record_duration(&self, operation: StorageOperation, duration: Duration) {
        if let Some(metrics) = self.operations.get(&operation) {
            metrics.record_duration(duration);
        }
    }

    /// Record multiple items with the same duration.
    pub fn record_duration_per_item(
        &self,
        operation: StorageOperation,
        duration: Duration,
        count: usize,
    ) {
        if let Some(metrics) = self.operations.get(&operation) {
            metrics.record_duration_per_item(duration, count);
        }
    }
}

impl Default for StorageMetrics {
    /// Register the initial metrics for a newly opened store.
    fn default() -> Self {
        Self::new()
    }
}

/// Metrics for individual storage operations.
#[derive(Metrics, Clone)]
#[metrics(scope = "optimism_trie.storage.operation")]
struct OperationMetrics {
    /// Duration of storage operations in seconds
    duration_seconds: Histogram,
}

impl OperationMetrics {
    /// Record an operation with timing.
    fn record<R>(&self, f: impl FnOnce() -> R) -> R {
        let start = Instant::now();
        let result = f();
        self.duration_seconds.record(start.elapsed());
        result
    }

    /// Record a pre-measured duration.
    fn record_duration(&self, duration: Duration) {
        self.duration_seconds.record(duration);
    }

    /// Sample the amortized cost only when the operation processed items.
    fn record_duration_per_item(&self, duration: Duration, count_usize: usize) {
        if count_usize > 0 &&
            let Some(count) = u32::try_from(count_usize).ok()
        {
            self.duration_seconds.record_many(duration / count, count as usize);
        }
    }
}

/// Wrapper for [`TrieCursor`] that records metrics.
#[derive(Debug, Clone)]
pub struct OpProofsTrieCursorWithMetrics<C> {
    /// Cursor whose seeks and advances are timed.
    cursor: C,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<C> OpProofsTrieCursorWithMetrics<C> {
    /// Record operations on this handle in the shared store metrics.
    pub const fn new(cursor: C, metrics: Arc<StorageMetrics>) -> Self {
        Self { cursor, metrics }
    }
}

impl<C: TrieCursor> TrieCursor for OpProofsTrieCursorWithMetrics<C> {
    #[inline]
    /// Look up the exact trie path without returning its successor.
    fn seek_exact(
        &mut self,
        path: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::TrieCursorSeekExact, || {
            self.cursor.seek_exact(path)
        })
    }

    #[inline]
    /// Position at the first visible key at or above the lower bound.
    fn seek(
        &mut self,
        path: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::TrieCursorSeek, || self.cursor.seek(path))
    }

    #[inline]
    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::TrieCursorNext, || self.cursor.next())
    }

    #[inline]
    /// Return the path at the current cursor position without advancing.
    fn current(&mut self) -> Result<Option<Nibbles>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::TrieCursorCurrent, || self.cursor.current())
    }

    #[inline]
    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.cursor.reset()
    }
}

impl<C: TrieStorageCursor> TrieStorageCursor for OpProofsTrieCursorWithMetrics<C> {
    #[inline]
    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, _hashed_address: B256) {
        self.cursor.set_hashed_address(_hashed_address)
    }
}

/// Wrapper for [`HashedCursor`] type that records metrics.
#[derive(Debug, Clone)]
pub struct OpProofsHashedCursorWithMetrics<C> {
    /// Cursor whose seeks and advances are timed.
    cursor: C,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<C> OpProofsHashedCursorWithMetrics<C> {
    /// Record operations on this handle in the shared store metrics.
    pub const fn new(cursor: C, metrics: Arc<StorageMetrics>) -> Self {
        Self { cursor, metrics }
    }
}

impl<C: HashedCursor> HashedCursor for OpProofsHashedCursorWithMetrics<C> {
    /// Record yielded for the matching key.
    type Value = C::Value;

    #[inline]
    /// Position at the first visible key at or above the lower bound.
    fn seek(&mut self, key: B256) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::HashedCursorSeek, || self.cursor.seek(key))
    }

    #[inline]
    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.metrics.record_operation(StorageOperation::HashedCursorNext, || self.cursor.next())
    }

    #[inline]
    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.cursor.reset()
    }
}

impl<C: HashedStorageCursor> HashedStorageCursor for OpProofsHashedCursorWithMetrics<C> {
    #[inline]
    /// Check whether this account has any live slots at the selected height.
    fn is_storage_empty(&mut self) -> Result<bool, DatabaseError> {
        self.cursor.is_storage_empty()
    }

    #[inline]
    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, _hashed_address: B256) {
        self.cursor.set_hashed_address(_hashed_address)
    }
}

/// Wrapper around [`OpProofsStore`] type that records metrics for all operations.
#[derive(Debug, Clone)]
pub struct OpProofsStoreWithMetrics<S> {
    /// Store from which instrumented transactions are opened.
    storage: S,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<S> OpProofsStoreWithMetrics<S> {
    /// Initializes new [`StorageMetrics`] and wraps given storage instance.
    pub fn new(storage: S) -> Self {
        Self { storage, metrics: Arc::new(StorageMetrics::default()) }
    }

    /// Get the underlying storage.
    pub const fn inner(&self) -> &S {
        &self.storage
    }

    /// Get the metrics.
    pub const fn metrics(&self) -> &Arc<StorageMetrics> {
        &self.metrics
    }
}

impl<S> OpProofsStore for OpProofsStoreWithMetrics<S>
where
    S: OpProofsStore,
{
    /// Read transaction that fixes the view for a sequence of queries.
    type ProviderRO<'a>
        = OpProofsProviderROWithMetrics<S::ProviderRO<'a>>
    where
        Self: 'a;

    /// Write transaction that groups changes to state and history.
    type ProviderRw<'a>
        = OpProofsProviderRwWithMetrics<S::ProviderRw<'a>>
    where
        Self: 'a;

    /// Writer used to seed the first retained state.
    type Initializer<'a>
        = OpProofsInitProviderWithMetrics<S::Initializer<'a>>
    where
        Self: 'a;

    /// Open a consistent view of the proof window.
    fn provider_ro<'a>(&'a self) -> OpProofsStorageResult<Self::ProviderRO<'a>> {
        Ok(OpProofsProviderROWithMetrics::new(self.storage.provider_ro()?, self.metrics.clone()))
    }

    /// Open a writer for an atomic update to the proof window.
    fn provider_rw<'a>(&'a self) -> OpProofsStorageResult<Self::ProviderRw<'a>> {
        Ok(OpProofsProviderRwWithMetrics::new(self.storage.provider_rw()?, self.metrics.clone()))
    }

    /// Prefetch rows likely to be touched by the next write.
    fn warm_for_write(
        &self,
        diff: &BlockStateDiff,
        threads: usize,
    ) -> OpProofsStorageResult<usize> {
        self.storage.warm_for_write(diff, threads)
    }

    /// Prefetch changeset rows for the planned prune range.
    fn warm_for_prune(
        &self,
        blocks: RangeInclusive<u64>,
        threads: usize,
    ) -> OpProofsStorageResult<usize> {
        self.storage.warm_for_prune(blocks, threads)
    }

    /// Open a provider for the resumable initial state copy.
    fn initialization_provider<'a>(&'a self) -> OpProofsStorageResult<Self::Initializer<'a>> {
        Ok(OpProofsInitProviderWithMetrics::new(
            self.storage.initialization_provider()?,
            self.metrics.clone(),
        ))
    }
}

/// Wrapper for [`OpProofsProviderRO`] that records metrics.
#[derive(Debug, Clone)]
pub struct OpProofsProviderROWithMetrics<P> {
    /// Underlying transaction receiving the measured calls.
    provider: P,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<P> OpProofsProviderROWithMetrics<P> {
    /// Record operations on this handle in the shared store metrics.
    pub const fn new(provider: P, metrics: Arc<StorageMetrics>) -> Self {
        Self { provider, metrics }
    }
}

impl<P: OpProofsProviderRO> OpProofsProviderRO for OpProofsProviderROWithMetrics<P> {
    /// Ordered view of storage trie nodes at a retained block.
    type StorageTrieCursor<'tx>
        = OpProofsTrieCursorWithMetrics<P::StorageTrieCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of account trie nodes at a retained block.
    type AccountTrieCursor<'tx>
        = OpProofsTrieCursorWithMetrics<P::AccountTrieCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of hashed storage leaves at a retained block.
    type StorageCursor<'tx>
        = OpProofsHashedCursorWithMetrics<P::StorageCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of hashed account leaves at a retained block.
    type AccountHashedCursor<'tx>
        = OpProofsHashedCursorWithMetrics<P::AccountHashedCursor<'tx>>
    where
        Self: 'tx;

    #[inline]
    /// Return the oldest block for which proofs remain available.
    fn get_earliest_block(&self) -> OpProofsStorageResult<NumHash> {
        let result = self.provider.get_earliest_block()?;
        self.metrics.proof_window.earliest.set(result.number as f64);
        Ok(result)
    }

    #[inline]
    /// Return the tip whose updates are visible to this provider.
    fn get_latest_block(&self) -> OpProofsStorageResult<NumHash> {
        let result = self.provider.get_latest_block()?;
        self.metrics.proof_window.latest.set(result.number as f64);
        Ok(result)
    }

    #[inline]
    /// Read both inclusive block boundaries from the same view.
    fn get_proof_window(&self) -> OpProofsStorageResult<ProofWindowRange> {
        let result = self.provider.get_proof_window()?;
        self.metrics.proof_window.earliest.set(result.earliest.number as f64);
        self.metrics.proof_window.latest.set(result.latest.number as f64);
        Ok(result)
    }

    #[inline]
    /// Open a walk over storage trie nodes at the requested block.
    fn storage_trie_cursor<'tx>(
        &self,
        hashed_address: B256,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::StorageTrieCursor<'tx>> {
        let cursor = self.provider.storage_trie_cursor(hashed_address, max_block_number)?;
        Ok(OpProofsTrieCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over account trie nodes at the requested block.
    fn account_trie_cursor<'tx>(
        &self,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::AccountTrieCursor<'tx>> {
        let cursor = self.provider.account_trie_cursor(max_block_number)?;
        Ok(OpProofsTrieCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over hashed storage leaves at the requested block.
    fn storage_hashed_cursor<'tx>(
        &self,
        hashed_address: B256,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::StorageCursor<'tx>> {
        let cursor = self.provider.storage_hashed_cursor(hashed_address, max_block_number)?;
        Ok(OpProofsHashedCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over hashed account leaves at the requested block.
    fn account_hashed_cursor<'tx>(
        &self,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::AccountHashedCursor<'tx>> {
        let cursor = self.provider.account_hashed_cursor(max_block_number)?;
        Ok(OpProofsHashedCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Reconstruct the state and trie changes for one retained block.
    fn fetch_trie_updates(&self, block_number: u64) -> OpProofsStorageResult<BlockStateDiff> {
        self.provider.fetch_trie_updates(block_number)
    }
}

/// Wrapper for [`OpProofsProviderRw`] that records metrics.
#[derive(Debug, Clone)]
pub struct OpProofsProviderRwWithMetrics<P> {
    /// Underlying transaction receiving the measured calls.
    provider: P,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<P> OpProofsProviderRwWithMetrics<P> {
    /// Record operations on this handle in the shared store metrics.
    pub const fn new(provider: P, metrics: Arc<StorageMetrics>) -> Self {
        Self { provider, metrics }
    }
}

impl<P: OpProofsProviderRw> OpProofsProviderRO for OpProofsProviderRwWithMetrics<P> {
    /// Ordered view of storage trie nodes at a retained block.
    type StorageTrieCursor<'tx>
        = OpProofsTrieCursorWithMetrics<P::StorageTrieCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of account trie nodes at a retained block.
    type AccountTrieCursor<'tx>
        = OpProofsTrieCursorWithMetrics<P::AccountTrieCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of hashed storage leaves at a retained block.
    type StorageCursor<'tx>
        = OpProofsHashedCursorWithMetrics<P::StorageCursor<'tx>>
    where
        Self: 'tx;
    /// Ordered view of hashed account leaves at a retained block.
    type AccountHashedCursor<'tx>
        = OpProofsHashedCursorWithMetrics<P::AccountHashedCursor<'tx>>
    where
        Self: 'tx;

    #[inline]
    /// Return the oldest block for which proofs remain available.
    fn get_earliest_block(&self) -> OpProofsStorageResult<NumHash> {
        let result = self.provider.get_earliest_block()?;
        self.metrics.proof_window.earliest.set(result.number as f64);
        Ok(result)
    }

    #[inline]
    /// Return the tip whose updates are visible to this provider.
    fn get_latest_block(&self) -> OpProofsStorageResult<NumHash> {
        let result = self.provider.get_latest_block()?;
        self.metrics.proof_window.latest.set(result.number as f64);
        Ok(result)
    }

    #[inline]
    /// Read both inclusive block boundaries from the same view.
    fn get_proof_window(&self) -> OpProofsStorageResult<ProofWindowRange> {
        let result = self.provider.get_proof_window()?;
        self.metrics.proof_window.earliest.set(result.earliest.number as f64);
        self.metrics.proof_window.latest.set(result.latest.number as f64);
        Ok(result)
    }

    #[inline]
    /// Open a walk over storage trie nodes at the requested block.
    fn storage_trie_cursor<'tx>(
        &self,
        hashed_address: B256,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::StorageTrieCursor<'tx>> {
        let cursor = self.provider.storage_trie_cursor(hashed_address, max_block_number)?;
        Ok(OpProofsTrieCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over account trie nodes at the requested block.
    fn account_trie_cursor<'tx>(
        &self,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::AccountTrieCursor<'tx>> {
        let cursor = self.provider.account_trie_cursor(max_block_number)?;
        Ok(OpProofsTrieCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over hashed storage leaves at the requested block.
    fn storage_hashed_cursor<'tx>(
        &self,
        hashed_address: B256,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::StorageCursor<'tx>> {
        let cursor = self.provider.storage_hashed_cursor(hashed_address, max_block_number)?;
        Ok(OpProofsHashedCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Open a walk over hashed account leaves at the requested block.
    fn account_hashed_cursor<'tx>(
        &self,
        max_block_number: u64,
    ) -> OpProofsStorageResult<Self::AccountHashedCursor<'tx>> {
        let cursor = self.provider.account_hashed_cursor(max_block_number)?;
        Ok(OpProofsHashedCursorWithMetrics::new(cursor, self.metrics.clone()))
    }

    #[inline]
    /// Reconstruct the state and trie changes for one retained block.
    fn fetch_trie_updates(&self, block_number: u64) -> OpProofsStorageResult<BlockStateDiff> {
        self.provider.fetch_trie_updates(block_number)
    }
}

impl<P: OpProofsProviderRw> OpProofsProviderRw for OpProofsProviderRwWithMetrics<P> {
    #[inline]
    /// Append a child of the retained tip and index its changes.
    fn store_trie_updates(
        &self,
        block_ref: BlockWithParent,
        block_state_diff: BlockStateDiff,
    ) -> OpProofsStorageResult<WriteCounts> {
        let result = self.provider.store_trie_updates(block_ref, block_state_diff)?;
        self.metrics.proof_window.latest.set(block_ref.block.number as f64);
        Ok(result)
    }

    #[inline]
    /// Append a contiguous sequence of blocks and index all changes.
    fn store_trie_updates_batch(
        &self,
        updates: Vec<(BlockWithParent, BlockStateDiff)>,
    ) -> OpProofsStorageResult<WriteCounts> {
        let result = self.provider.store_trie_updates_batch(updates.clone())?;
        if let Some((latest_block_ref, _)) = updates.last() {
            self.metrics.proof_window.latest.set(latest_block_ref.block.number as f64);
        }
        Ok(result)
    }

    #[inline]
    /// Drop changes outside the retained proof window.
    fn prune_earliest_state(
        &self,
        new_earliest_block_ref: BlockWithParent,
    ) -> OpProofsStorageResult<WriteCounts> {
        self.metrics.proof_window.earliest.set(new_earliest_block_ref.block.number as f64);
        self.provider.prune_earliest_state(new_earliest_block_ref)
    }

    #[inline]
    /// Undo changes above the new tip so the next write can follow a different branch.
    fn unwind_history(&self, to: BlockWithParent) -> OpProofsStorageResult<()> {
        self.provider.unwind_history(to)
    }

    #[inline]
    /// Unwind to the common ancestor and apply the replacement branch.
    fn replace_updates(
        &self,
        latest_common_block: BlockNumHash,
        blocks_to_add: Vec<(BlockWithParent, BlockStateDiff)>,
    ) -> OpProofsStorageResult<()> {
        self.provider.replace_updates(latest_common_block, blocks_to_add)
    }

    #[inline]
    /// Finish the current transaction and report persistence failures.
    fn commit(self) -> OpProofsStorageResult<()> {
        self.provider.commit()
    }
}

/// Wrapper for [`OpProofsInitProvider`] that records metrics.
#[derive(Debug)]
pub struct OpProofsInitProviderWithMetrics<P> {
    /// Underlying transaction receiving the measured calls.
    provider: P,
    /// Counters and histograms shared with the parent store.
    metrics: Arc<StorageMetrics>,
}

impl<P> OpProofsInitProviderWithMetrics<P> {
    /// Record operations on this handle in the shared store metrics.
    pub const fn new(provider: P, metrics: Arc<StorageMetrics>) -> Self {
        Self { provider, metrics }
    }
}

impl<P: OpProofsInitProvider> OpProofsInitProvider for OpProofsInitProviderWithMetrics<P> {
    #[inline]
    /// Load the checkpoint for a partially copied initial state.
    fn initial_state_anchor(&self) -> OpProofsStorageResult<InitialStateAnchor> {
        self.provider.initial_state_anchor()
    }

    #[inline]
    /// Bind the initial copy to a canonical block identity.
    fn set_initial_state_anchor(&self, anchor: BlockNumHash) -> OpProofsStorageResult<()> {
        self.provider.set_initial_state_anchor(anchor)
    }

    #[inline]
    /// Copy ordered account branches into the initial trie.
    fn store_account_branches(
        &self,
        account_nodes: Vec<(Nibbles, Option<BranchNodeCompact>)>,
    ) -> OpProofsStorageResult<()> {
        let count = account_nodes.len();
        let start = Instant::now();
        let result = self.provider.store_account_branches(account_nodes);
        let duration = start.elapsed();

        // Record per-item duration
        if count > 0 {
            self.metrics.record_duration_per_item(
                StorageOperation::StoreAccountBranch,
                duration,
                count,
            );
        }

        result
    }

    #[inline]
    /// Copy ordered storage branches for one account.
    fn store_storage_branches(
        &self,
        hashed_address: B256,
        storage_nodes: Vec<(Nibbles, Option<BranchNodeCompact>)>,
    ) -> OpProofsStorageResult<()> {
        let count = storage_nodes.len();
        let start = Instant::now();
        let result = self.provider.store_storage_branches(hashed_address, storage_nodes);
        let duration = start.elapsed();

        // Record per-item duration
        if count > 0 {
            self.metrics.record_duration_per_item(
                StorageOperation::StoreStorageBranch,
                duration,
                count,
            );
        }

        result
    }

    #[inline]
    /// Seed account leaves ordered by hashed address.
    fn store_hashed_accounts(
        &self,
        accounts: Vec<(B256, Option<Account>)>,
    ) -> OpProofsStorageResult<()> {
        let count = accounts.len();
        let start = Instant::now();
        let result = self.provider.store_hashed_accounts(accounts);
        let duration = start.elapsed();

        // Record per-item duration
        if count > 0 {
            self.metrics.record_duration_per_item(
                StorageOperation::StoreHashedAccount,
                duration,
                count,
            );
        }

        result
    }

    #[inline]
    /// Seed an account’s storage leaves ordered by hashed slot.
    fn store_hashed_storages(
        &self,
        hashed_address: B256,
        storages: Vec<(B256, U256)>,
    ) -> OpProofsStorageResult<()> {
        let count = storages.len();
        let start = Instant::now();
        let result = self.provider.store_hashed_storages(hashed_address, storages);
        let duration = start.elapsed();

        // Record per-item duration
        if count > 0 {
            self.metrics.record_duration_per_item(
                StorageOperation::StoreHashedStorage,
                duration,
                count,
            );
        }

        result
    }

    #[inline]
    /// Publish the completed initial state as the first proof window.
    fn commit_initial_state(&self) -> OpProofsStorageResult<BlockNumHash> {
        let block = self.provider.commit_initial_state()?;
        self.metrics.proof_window.earliest.set(block.number as f64);
        Ok(block)
    }

    #[inline]
    /// Finish the current transaction and report persistence failures.
    fn commit(self) -> OpProofsStorageResult<()> {
        self.provider.commit()
    }
}

impl<S> From<S> for OpProofsStoreWithMetrics<S>
where
    S: OpProofsStore + Clone + 'static,
{
    /// Wrap the store with shared operation metrics.
    fn from(storage: S) -> Self {
        Self::new(storage)
    }
}
