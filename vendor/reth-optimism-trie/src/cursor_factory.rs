//! Implements [`TrieCursorFactory`] and [`HashedCursorFactory`] for [`crate::OpProofsStore`] types.

use crate::OpProofsProviderRO;
use alloy_primitives::B256;
use reth_db::DatabaseError;
use reth_trie::{hashed_cursor::HashedCursorFactory, trie_cursor::TrieCursorFactory};

/// Factory for creating trie cursors for [`OpProofsProviderRO`].
#[derive(Debug, Clone)]
pub struct OpProofsTrieCursorFactory<P> {
    /// Source of trie and hashed-state cursors for this snapshot.
    provider: P,
    /// Inclusive block height at which keys are resolved.
    block_number: u64,
}

impl<P: OpProofsProviderRO> OpProofsTrieCursorFactory<P> {
    /// Initializes new `OpProofsTrieCursorFactory`
    pub const fn new(provider: P, block_number: u64) -> Self {
        Self { provider, block_number }
    }
}

impl<P> TrieCursorFactory for OpProofsTrieCursorFactory<P>
where
    P: OpProofsProviderRO,
{
    /// Ordered view of account trie nodes at a retained block.
    type AccountTrieCursor<'a>
        = P::AccountTrieCursor<'a>
    where
        Self: 'a;
    /// Ordered view of storage trie nodes at a retained block.
    type StorageTrieCursor<'a>
        = P::StorageTrieCursor<'a>
    where
        Self: 'a;

    /// Open a walk over account trie nodes at the requested block.
    fn account_trie_cursor(&self) -> Result<Self::AccountTrieCursor<'_>, DatabaseError> {
        self.provider.account_trie_cursor(self.block_number).map_err(Into::into)
    }

    /// Open a walk over storage trie nodes at the requested block.
    fn storage_trie_cursor(
        &self,
        hashed_address: B256,
    ) -> Result<Self::StorageTrieCursor<'_>, DatabaseError> {
        self.provider.storage_trie_cursor(hashed_address, self.block_number).map_err(Into::into)
    }
}

/// Factory for creating hashed account cursors for [`OpProofsProviderRO`].
#[derive(Debug, Clone)]
pub struct OpProofsHashedAccountCursorFactory<P> {
    /// Source of trie and hashed-state cursors for this snapshot.
    provider: P,
    /// Inclusive block height at which keys are resolved.
    block_number: u64,
}

impl<P: OpProofsProviderRO> OpProofsHashedAccountCursorFactory<P> {
    /// Creates a new `OpProofsHashedAccountCursorFactory` instance.
    pub const fn new(provider: P, block_number: u64) -> Self {
        Self { provider, block_number }
    }
}

impl<P> HashedCursorFactory for OpProofsHashedAccountCursorFactory<P>
where
    P: OpProofsProviderRO,
{
    /// Cursor over account leaves ordered by address hash.
    type AccountCursor<'a>
        = P::AccountHashedCursor<'a>
    where
        Self: 'a;
    /// Ordered view of hashed storage leaves at a retained block.
    type StorageCursor<'a>
        = P::StorageCursor<'a>
    where
        Self: 'a;

    /// Walk account leaves ordered by address hash.
    fn hashed_account_cursor(&self) -> Result<Self::AccountCursor<'_>, DatabaseError> {
        self.provider.account_hashed_cursor(self.block_number).map_err(Into::into)
    }

    /// Walk storage leaves ordered by slot hash.
    fn hashed_storage_cursor(
        &self,
        hashed_address: B256,
    ) -> Result<Self::StorageCursor<'_>, DatabaseError> {
        self.provider.storage_hashed_cursor(hashed_address, self.block_number).map_err(Into::into)
    }
}
