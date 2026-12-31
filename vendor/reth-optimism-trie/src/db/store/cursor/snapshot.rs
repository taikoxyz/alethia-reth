//! Plain (non-history-aware) cursors over the snapshot tables.
//!
//! Unlike the history-aware cursors (see [`super::account_trie`] and
//! [`super::storage_trie`], [`super::account`], [`super::storage`]), these read directly from
//! snapshot tables without any merge walk: the snapshot tables already reflect trie state at the
//! snapshot's anchor block, so a single current-state read is authoritative.
//!
//! Used by the backfill job when a [`SnapshotStatus::Ready`] snapshot is
//! available — see `crate::backfill` for the rationale.
//!
//! [`SnapshotStatus::Ready`]: crate::db::models::SnapshotStatus::Ready

use alloy_primitives::{B256, U256};
use reth_db::{
    DatabaseError,
    cursor::{DbCursorRO, DbDupCursorRO},
};
use reth_primitives_traits::Account;
use reth_trie::{
    BranchNodeCompact, Nibbles, StoredNibbles, StoredNibblesSubKey,
    hashed_cursor::{HashedCursor, HashedStorageCursor},
    trie_cursor::{TrieCursor, TrieStorageCursor},
};

use crate::db::models::{
    V2AccountsTrieSnapshot, V2HashedAccountsSnapshot, V2HashedStoragesSnapshot,
    V2StoragesTrieSnapshot,
};

/// Plain account-trie cursor over [`V2AccountsTrieSnapshot`].
#[derive(Debug)]
pub struct MdbxAccountTrieSnapshotCursor<C> {
    /// Underlying snapshot cursor in database order.
    cursor: C,
    /// Path yielded by the last successful seek or advance.
    last_key: Option<StoredNibbles>,
    /// Whether `seek*` has positioned the underlying cursor at least once
    /// since construction / `reset`. Guards `next` against undefined mdbx
    /// behavior when called on an unpositioned cursor.
    seeked: bool,
}

impl<C> MdbxAccountTrieSnapshotCursor<C> {
    /// Create a new snapshot cursor wrapping `cursor`.
    pub const fn new(cursor: C) -> Self {
        Self { cursor, last_key: None, seeked: false }
    }
}

impl<C> TrieCursor for MdbxAccountTrieSnapshotCursor<C>
where
    C: DbCursorRO<V2AccountsTrieSnapshot> + Send,
{
    /// Look up the exact trie path without returning its successor.
    fn seek_exact(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.seeked = true;
        let entry = self.cursor.seek_exact(StoredNibbles(key))?;
        if let Some((ref k, _)) = entry {
            self.last_key = Some(k.clone());
        }
        Ok(entry.map(|(k, v)| (k.0, v)))
    }

    /// Position at the first visible key at or above the lower bound.
    fn seek(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.seeked = true;
        let entry = self.cursor.seek(StoredNibbles(key))?;
        if let Some((ref k, _)) = entry {
            self.last_key = Some(k.clone());
        }
        Ok(entry.map(|(k, v)| (k.0, v)))
    }

    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        if !self.seeked {
            return self.seek(Nibbles::default());
        }
        let entry = self.cursor.next()?;
        if let Some((ref k, _)) = entry {
            self.last_key = Some(k.clone());
        }
        Ok(entry.map(|(k, v)| (k.0, v)))
    }

    /// Return the path at the current cursor position without advancing.
    fn current(&mut self) -> Result<Option<Nibbles>, DatabaseError> {
        Ok(self.last_key.as_ref().map(|k| k.0))
    }

    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.last_key = None;
        self.seeked = false;
    }
}

/// Plain storage-trie cursor over [`V2StoragesTrieSnapshot`] (a `DupSort` table).
#[derive(Debug)]
pub struct MdbxStorageTrieSnapshotCursor<C> {
    /// Underlying snapshot cursor in database order.
    cursor: C,
    /// Storage owner that bounds this walk.
    hashed_address: B256,
    /// Path yielded by the last successful seek or advance.
    last_key: Option<StoredNibbles>,
    /// Whether `seek*` has positioned the underlying cursor at least once
    /// for the current `hashed_address`. Guards `next` against undefined
    /// mdbx behavior when called on an unpositioned cursor.
    seeked: bool,
}

impl<C> MdbxStorageTrieSnapshotCursor<C> {
    /// Create a new snapshot cursor wrapping `cursor`, scoped to `hashed_address`.
    pub const fn new(cursor: C, hashed_address: B256) -> Self {
        Self { cursor, hashed_address, last_key: None, seeked: false }
    }
}

impl<C> TrieCursor for MdbxStorageTrieSnapshotCursor<C>
where
    C: DbCursorRO<V2StoragesTrieSnapshot> + DbDupCursorRO<V2StoragesTrieSnapshot> + Send,
{
    /// Look up the exact trie path without returning its successor.
    fn seek_exact(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.seeked = true;
        let subkey = StoredNibblesSubKey(key);
        let entry = self
            .cursor
            .seek_by_key_subkey(self.hashed_address, subkey.clone())?
            .filter(|e| e.nibbles == subkey);
        if entry.is_some() {
            self.last_key = Some(StoredNibbles(key));
        }
        Ok(entry.map(|e| (key, e.node)))
    }

    /// Position at the first visible key at or above the lower bound.
    fn seek(
        &mut self,
        key: Nibbles,
    ) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        self.seeked = true;
        let entry =
            self.cursor.seek_by_key_subkey(self.hashed_address, StoredNibblesSubKey(key))?;
        if let Some(ref e) = entry {
            self.last_key = Some(StoredNibbles(e.nibbles.0));
        }
        Ok(entry.map(|e| (e.nibbles.0, e.node)))
    }

    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(Nibbles, BranchNodeCompact)>, DatabaseError> {
        if !self.seeked {
            return self.seek(Nibbles::default());
        }
        let entry = self.cursor.next_dup()?.map(|(_, v)| v);
        if let Some(ref e) = entry {
            self.last_key = Some(StoredNibbles(e.nibbles.0));
        }
        Ok(entry.map(|e| (e.nibbles.0, e.node)))
    }

    /// Return the path at the current cursor position without advancing.
    fn current(&mut self) -> Result<Option<Nibbles>, DatabaseError> {
        Ok(self.last_key.as_ref().map(|k| k.0))
    }

    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.last_key = None;
        self.seeked = false;
    }
}

impl<C> TrieStorageCursor for MdbxStorageTrieSnapshotCursor<C>
where
    C: DbCursorRO<V2StoragesTrieSnapshot> + DbDupCursorRO<V2StoragesTrieSnapshot> + Send,
{
    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, hashed_address: B256) {
        self.hashed_address = hashed_address;
        self.last_key = None;
        self.seeked = false;
    }
}

/// Plain hashed-account leaf cursor over [`V2HashedAccountsSnapshot`].
#[derive(Debug)]
pub struct MdbxHashedAccountSnapshotCursor<C> {
    /// Underlying snapshot cursor in database order.
    cursor: C,
    /// Whether `seek*` has positioned the underlying cursor at least once.
    /// Guards `next` against undefined mdbx behavior on an unpositioned cursor.
    seeked: bool,
}

impl<C> MdbxHashedAccountSnapshotCursor<C> {
    /// Create a new hashed-account snapshot cursor wrapping `cursor`.
    pub const fn new(cursor: C) -> Self {
        Self { cursor, seeked: false }
    }
}

impl<C> HashedCursor for MdbxHashedAccountSnapshotCursor<C>
where
    C: DbCursorRO<V2HashedAccountsSnapshot> + Send,
{
    /// Record yielded for the matching key.
    type Value = Account;

    /// Position at the first visible key at or above the lower bound.
    fn seek(&mut self, key: B256) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.seeked = true;
        self.cursor.seek(key)
    }

    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        if !self.seeked {
            return self.seek(B256::ZERO);
        }
        self.cursor.next()
    }

    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.seeked = false;
    }
}

/// Plain hashed-storage leaf cursor over [`V2HashedStoragesSnapshot`] (a
/// `DupSort` table). Yields `(storage_key, U256)` pairs, skipping any
/// zero-valued entries defensively (the snapshot writer never inserts zeros,
/// but the cursor mirrors the live [`super::storage::MdbxStorageCursor`]
/// invariant).
#[derive(Debug)]
pub struct MdbxHashedStorageSnapshotCursor<C> {
    /// Underlying snapshot cursor in database order.
    cursor: C,
    /// Storage owner that bounds this walk.
    hashed_address: B256,
    /// Whether iteration has been positioned within the current owner.
    seeked: bool,
}

impl<C> MdbxHashedStorageSnapshotCursor<C> {
    /// Create a new hashed-storage snapshot cursor scoped to `hashed_address`.
    pub const fn new(cursor: C, hashed_address: B256) -> Self {
        Self { cursor, hashed_address, seeked: false }
    }
}

impl<C> HashedCursor for MdbxHashedStorageSnapshotCursor<C>
where
    C: DbCursorRO<V2HashedStoragesSnapshot> + DbDupCursorRO<V2HashedStoragesSnapshot> + Send,
{
    /// Record yielded for the matching key.
    type Value = U256;

    /// Position at the first visible key at or above the lower bound.
    fn seek(&mut self, subkey: B256) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        self.seeked = true;
        let mut entry = self.cursor.seek_by_key_subkey(self.hashed_address, subkey)?;
        while let Some(ref e) = entry {
            if !e.value.is_zero() {
                return Ok(Some((e.key, e.value)));
            }
            entry = self.cursor.next_dup_val()?;
        }
        Ok(None)
    }

    /// Advance in key order, propagating cursor errors and stopping at exhaustion.
    fn next(&mut self) -> Result<Option<(B256, Self::Value)>, DatabaseError> {
        if !self.seeked {
            return self.seek(B256::ZERO);
        }
        while let Some(e) = self.cursor.next_dup_val()? {
            if !e.value.is_zero() {
                return Ok(Some((e.key, e.value)));
            }
        }
        Ok(None)
    }

    /// Clear the current position before reusing the cursor.
    fn reset(&mut self) {
        self.seeked = false;
    }
}

impl<C> HashedStorageCursor for MdbxHashedStorageSnapshotCursor<C>
where
    C: DbCursorRO<V2HashedStoragesSnapshot> + DbDupCursorRO<V2HashedStoragesSnapshot> + Send,
{
    /// Check whether this account has any live slots at the selected height.
    fn is_storage_empty(&mut self) -> Result<bool, DatabaseError> {
        Ok(self.seek(B256::ZERO)?.is_none())
    }

    /// Restrict further storage reads to the selected account.
    fn set_hashed_address(&mut self, hashed_address: B256) {
        self.hashed_address = hashed_address;
        self.seeked = false;
    }
}
