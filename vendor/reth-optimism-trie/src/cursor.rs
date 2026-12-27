//! Implementation of [`HashedCursor`] and [`TrieCursor`] for
//! [`OpProofsStorage`](crate::OpProofsStorage).

use alloy_primitives::{B256, U256};
use derive_more::Constructor;
use reth_db::DatabaseError;
use reth_primitives_traits::Account;
use reth_trie::{
    hashed_cursor::{HashedCursor, HashedStorageCursor},
    trie_cursor::{TrieCursor, TrieStorageCursor},
};
use reth_trie_common::{BranchNodeCompact, Nibbles};

/// Manages reading storage or account trie nodes from [`TrieCursor`].
#[derive(Debug, Clone, Constructor)]
pub struct OpProofsTrieCursor<C>(pub C);

impl<C> TrieCursor for OpProofsTrieCursor<C>
where
    C: TrieCursor,
{
    #[inline]
    /// Look up the exact trie path without returning its successor.
    fn seek_exact(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.0.seek_exact(key)
    }

    #[inline]
    /// Position at the first visible key at or above the lower bound.
    fn seek(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.0.seek(key)
    }

    #[inline]
    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.0.next()
    }

    #[inline]
    /// Return the path at the current cursor position without advancing.
    fn current(&mut self) -> Result<Option<Nibbles>, DatabaseError> {
        self.0.current()
    }

    #[inline]
    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.0.reset()
    }
}

impl<C> TrieStorageCursor for OpProofsTrieCursor<C>
where
    C: TrieStorageCursor,
{
    #[inline]
    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, hashed_address: B256) {
        self.0.set_hashed_address(hashed_address)
    }
}

/// Manages reading hashed account nodes from external storage.
#[derive(Debug, Clone, Constructor)]
pub struct OpProofsHashedAccountCursor<C>(pub C);

impl<C> HashedCursor for OpProofsHashedAccountCursor<C>
where
    C: HashedCursor<Value = Account> + Send,
{
    /// Record yielded for the matching key.
    type Value = Account;

    #[inline]
    /// Position at the first visible key at or above the lower bound.
    fn seek(&mut self, key: B256) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.0.seek(key)
    }

    #[inline]
    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.0.next()
    }

    #[inline]
    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.0.reset()
    }
}

/// Manages reading hashed storage nodes from external storage.
#[derive(Debug, Clone, Constructor)]
pub struct OpProofsHashedStorageCursor<C>(pub C);

impl<C> HashedCursor for OpProofsHashedStorageCursor<C>
where
    C: HashedCursor<Value = U256> + Send,
{
    /// Record yielded for the matching key.
    type Value = U256;

    #[inline]
    /// Position at the first visible key at or above the lower bound.
    fn seek(&mut self, key: B256) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.0.seek(key)
    }

    #[inline]
    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.0.next()
    }

    #[inline]
    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.0.reset()
    }
}

impl<C> HashedStorageCursor for OpProofsHashedStorageCursor<C>
where
    C: HashedStorageCursor<Value = U256> + Send,
{
    #[inline]
    /// Check whether this account has any live slots at the selected height.
    fn is_storage_empty(&mut self) -> Result<bool, DatabaseError> {
        self.0.is_storage_empty()
    }

    #[inline]
    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, hashed_address: B256) {
        self.0.set_hashed_address(hashed_address)
    }
}
