//! [`OpProofsInitProvider`] implementation for [`MdbxProofsProvider`].

use super::MdbxProofsProvider;
use crate::{
    OpProofsStorageError, OpProofsStorageResult,
    api::{InitialStateAnchor, InitialStateStatus, OpProofsInitProvider},
    db::{
        ProofWindowKey, V2ProofWindow,
        models::{V2AccountsTrie, V2HashedAccounts, V2HashedStorages, V2StoragesTrie},
    },
};
use alloy_eips::BlockNumHash;
use alloy_primitives::{B256, U256};
use reth_db::{
    cursor::{DbCursorRW, DbDupCursorRW},
    transaction::{DbTx, DbTxMut},
};
use reth_primitives_traits::{Account, StorageEntry};
use reth_trie::{BranchNodeCompact, Nibbles, StorageTrieEntry, StoredNibbles, StoredNibblesSubKey};
use std::fmt::Debug;

impl<TX: DbTxMut + DbTx + Send + Sync + Debug + 'static> OpProofsInitProvider
    for MdbxProofsProvider<TX>
{
    /// Report the anchor block and how far the initial copy got.
    fn initial_state_anchor(&self) -> OpProofsStorageResult<InitialStateAnchor> {
        let Some(block) = self.get_initial_state_anchor_inner()? else {
            return Ok(InitialStateAnchor::default());
        };

        let status = match self.get_block_number_hash_inner(ProofWindowKey::EarliestBlock) {
            Ok(_) => InitialStateStatus::Completed,
            Err(OpProofsStorageError::NoBlocksFound) => InitialStateStatus::InProgress,
            Err(err) => return Err(err),
        };

        Ok(InitialStateAnchor { block: Some(block), status })
    }

    /// Bind the initial copy to a canonical block identity.
    fn set_initial_state_anchor(&self, anchor: BlockNumHash) -> OpProofsStorageResult<()> {
        let mut cur = self.tx.cursor_write::<V2ProofWindow>()?;
        cur.insert(ProofWindowKey::InitialStateAnchor, &anchor.into())?;
        Ok(())
    }

    /// Copy ordered account branches into the initial trie.
    fn store_account_branches(
        &self,
        account_nodes: Vec<(Nibbles, BranchNodeCompact)>,
    ) -> OpProofsStorageResult<()> {
        let mut cursor = self.tx.cursor_write::<V2AccountsTrie>()?;
        for (nibbles, node) in account_nodes {
            cursor.upsert(StoredNibbles(nibbles), &node)?;
        }
        Ok(())
    }

    /// Copy ordered storage branches for one account.
    fn store_storage_branches(
        &self,
        hashed_address: B256,
        storage_nodes: Vec<(Nibbles, BranchNodeCompact)>,
    ) -> OpProofsStorageResult<()> {
        let mut cursor = self.tx.cursor_dup_write::<V2StoragesTrie>()?;
        for (nibbles, node) in storage_nodes {
            cursor.append_dup(
                hashed_address,
                StorageTrieEntry { nibbles: StoredNibblesSubKey(nibbles), node },
            )?;
        }
        Ok(())
    }

    /// Seed account leaves ordered by hashed address.
    fn store_hashed_accounts(&self, accounts: Vec<(B256, Account)>) -> OpProofsStorageResult<()> {
        let mut cursor = self.tx.cursor_write::<V2HashedAccounts>()?;
        for (hashed_address, account) in accounts {
            cursor.append(hashed_address, &account)?;
        }
        Ok(())
    }

    /// Seed an account’s storage leaves ordered by hashed slot.
    fn store_hashed_storages(
        &self,
        hashed_address: B256,
        storages: Vec<(B256, U256)>,
    ) -> OpProofsStorageResult<()> {
        let mut cursor = self.tx.cursor_dup_write::<V2HashedStorages>()?;
        for (storage_key, value) in storages {
            cursor.append_dup(hashed_address, StorageEntry { key: storage_key, value })?;
        }
        Ok(())
    }

    /// Publish the completed initial state as the first proof window.
    fn commit_initial_state(&self) -> OpProofsStorageResult<BlockNumHash> {
        let anchor =
            self.get_initial_state_anchor_inner()?.ok_or(OpProofsStorageError::NoBlocksFound)?;
        self.set_earliest_block_number_inner(anchor.number, anchor.hash)?;
        self.set_latest_block_number_inner(anchor.number, anchor.hash)?;
        Ok(anchor)
    }

    /// Finish the current transaction and report persistence failures.
    fn commit(self) -> OpProofsStorageResult<()> {
        self.tx.commit()?;
        Ok(())
    }
}
