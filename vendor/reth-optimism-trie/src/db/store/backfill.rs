//! [`OpProofsBackfillProvider`] implementation for [`MdbxProofsProvider`].

use super::{MdbxProofsProvider, NUM_OF_INDICES_IN_SHARD};
use crate::{
    BlockStateDiff, OpProofsStorageError, OpProofsStorageResult,
    api::OpProofsBackfillProvider,
    db::models::{
        AccountTrieShardedKey, BlockNumberHashedAddress, HashedAccountBeforeTx,
        HashedAccountShardedKey, HashedStorageShardedKey, StorageTrieShardedKey,
        TrieChangeSetsEntry, V2AccountTrieChangeSets, V2AccountsTrieHistory,
        V2HashedAccountChangeSets, V2HashedAccountsHistory, V2HashedStorageChangeSets,
        V2HashedStoragesHistory, V2StorageTrieChangeSets, V2StoragesTrieHistory,
    },
};
use alloy_eips::eip1898::BlockWithParent;
use alloy_primitives::BlockNumber;
use reth_db::{
    BlockNumberList,
    cursor::{DbCursorRO, DbCursorRW},
    models::sharded_key::ShardedKey,
    table::Table,
    transaction::{DbTx, DbTxMut},
};
use reth_primitives_traits::StorageEntry;
use reth_trie::{
    HashedPostStateSorted, StoredNibbles, StoredNibblesSubKey, updates::TrieUpdatesSorted,
};
use std::{collections::BTreeMap, fmt::Debug};

/// Insert `block_number` at the front of the first history-bitmap shard for a logical key.
///
/// Backfill prepends blocks in descending order, so `block_number` is always strictly
/// less than every value already stored for this key. The existing
/// `append_history_indices_batched` (in `super::write`) only touches the last/sentinel
/// shard; this function instead seeks the **first** shard and prepends there.
///
/// When the first shard is already at [`NUM_OF_INDICES_IN_SHARD`] entries, a fresh
/// singleton shard is created at key `(_, block_number)`. Subsequent prepends fill that
/// singleton in place until it too reaches capacity, at which point the same branch
/// fires again. This amortises to ~1 upsert per prepend plus one shard-creation
/// every `NUM_OF_INDICES_IN_SHARD` prepends.
fn prepend_history_index_for_key<T>(
    cursor: &mut (impl DbCursorRO<T> + DbCursorRW<T>),
    block_number: BlockNumber,
    make_shard_key: impl Fn(BlockNumber) -> T::Key,
    same_logical_key: impl Fn(&T::Key) -> bool,
) -> OpProofsStorageResult<()>
where
    T: Table<Value = BlockNumberList>,
    T::Key: Clone,
{
    match cursor.seek(make_shard_key(0))? {
        Some((old_key, existing)) if same_logical_key(&old_key) => {
            let existing_len = existing.iter().count();
            if existing_len < NUM_OF_INDICES_IN_SHARD {
                // Fits — prepend in place. The shard's max (= its key) is
                // unchanged since `block_number` is smaller than all entries.
                let all_values: Vec<u64> =
                    std::iter::once(block_number).chain(existing.iter()).collect();
                let new_list = BlockNumberList::new_pre_sorted(all_values);
                cursor.upsert(old_key, &new_list)?;
            } else {
                debug_assert!(
                    existing_len <= NUM_OF_INDICES_IN_SHARD,
                    "history shard exceeded NUM_OF_INDICES_IN_SHARD: {existing_len}"
                );
                let new_list = BlockNumberList::new_pre_sorted([block_number]);
                cursor.upsert(make_shard_key(block_number), &new_list)?;
            }
        }
        _ => {
            // No existing shard for this key — create the sentinel shard.
            let new_list = BlockNumberList::new_pre_sorted([block_number]);
            cursor.upsert(make_shard_key(u64::MAX), &new_list)?;
        }
    }
    Ok(())
}

impl<TX: DbTxMut + DbTx + Send + Sync + Debug + 'static> MdbxProofsProvider<TX> {
    /// Persist previous account trie values so a backward walk can restore them.
    fn prepend_account_trie(
        &self,
        block_number: BlockNumber,
        updates: &TrieUpdatesSorted,
    ) -> OpProofsStorageResult<()> {
        let mut cs = self.tx.cursor_dup_write::<V2AccountTrieChangeSets>()?;
        let mut history = self.tx.cursor_write::<V2AccountsTrieHistory>()?;
        for (nibbles, maybe_node) in updates.account_nodes_ref() {
            cs.upsert(
                block_number,
                &TrieChangeSetsEntry {
                    nibbles: StoredNibblesSubKey(*nibbles),
                    node: maybe_node.clone(),
                },
            )?;
            prepend_history_index_for_key(
                &mut history,
                block_number,
                |highest| AccountTrieShardedKey::new(StoredNibbles(*nibbles), highest),
                |key| key.key.0 == *nibbles,
            )?;
        }
        Ok(())
    }

    /// Persist previous storage trie values so a backward walk can restore them.
    fn prepend_storage_trie(
        &self,
        block_number: BlockNumber,
        updates: &TrieUpdatesSorted,
    ) -> OpProofsStorageResult<()> {
        let mut cs = self.tx.cursor_dup_write::<V2StorageTrieChangeSets>()?;
        let mut history = self.tx.cursor_write::<V2StoragesTrieHistory>()?;
        // Sorted addresses keep the cursor seeks sequential.
        for (address, nodes) in BTreeMap::from_iter(updates.storage_tries_ref()) {
            for (nibbles, maybe_node) in nodes.storage_nodes_ref() {
                cs.upsert(
                    BlockNumberHashedAddress((block_number, *address)),
                    &TrieChangeSetsEntry {
                        nibbles: StoredNibblesSubKey(*nibbles),
                        node: maybe_node.clone(),
                    },
                )?;
                prepend_history_index_for_key(
                    &mut history,
                    block_number,
                    |highest| {
                        StorageTrieShardedKey::new(*address, StoredNibbles(*nibbles), highest)
                    },
                    |key| key.hashed_address == *address && key.key.0 == *nibbles,
                )?;
            }
        }
        Ok(())
    }

    /// Persist previous hashed account values so a backward walk can restore them.
    fn prepend_hashed_accounts(
        &self,
        block_number: BlockNumber,
        post_state: &HashedPostStateSorted,
    ) -> OpProofsStorageResult<()> {
        let mut cs = self.tx.cursor_dup_write::<V2HashedAccountChangeSets>()?;
        let mut history = self.tx.cursor_write::<V2HashedAccountsHistory>()?;
        for &(address, maybe_account) in &post_state.accounts {
            cs.upsert(block_number, &HashedAccountBeforeTx::new(address, maybe_account))?;
            prepend_history_index_for_key(
                &mut history,
                block_number,
                |highest| HashedAccountShardedKey::new(address, highest),
                |key| key.0.key == address,
            )?;
        }
        Ok(())
    }

    /// Persist previous hashed storage values so a backward walk can restore them.
    fn prepend_hashed_storages(
        &self,
        block_number: BlockNumber,
        post_state: &HashedPostStateSorted,
    ) -> OpProofsStorageResult<()> {
        let mut cs = self.tx.cursor_dup_write::<V2HashedStorageChangeSets>()?;
        let mut history = self.tx.cursor_write::<V2HashedStoragesHistory>()?;
        // Sorted addresses keep the cursor seeks sequential.
        for (address, storage) in BTreeMap::from_iter(&post_state.storages) {
            for &(slot, value) in &storage.storage_slots {
                cs.upsert(
                    BlockNumberHashedAddress((block_number, *address)),
                    &StorageEntry { key: slot, value },
                )?;
                prepend_history_index_for_key(
                    &mut history,
                    block_number,
                    |highest| HashedStorageShardedKey {
                        hashed_address: *address,
                        sharded_key: ShardedKey::new(slot, highest),
                    },
                    |key| key.hashed_address == *address && key.sharded_key.key == slot,
                )?;
            }
        }
        Ok(())
    }
}

impl<TX: DbTxMut + DbTx + Send + Sync + Debug + 'static> OpProofsBackfillProvider
    for MdbxProofsProvider<TX>
{
    /// Extend history by one parent block using reverse changes.
    fn prepend_block(
        &self,
        block_ref: BlockWithParent,
        diff: BlockStateDiff,
    ) -> OpProofsStorageResult<()> {
        let block_number = block_ref.block.number;
        let proof_window = self.get_proof_window_inner()?;
        if block_ref.block.hash != proof_window.earliest.hash {
            return Err(OpProofsStorageError::PrependOutOfOrder {
                block_number,
                block_hash: block_ref.block.hash,
                earliest_block_number: proof_window.earliest.number,
                earliest_block_hash: proof_window.earliest.hash,
            });
        }

        let BlockStateDiff { sorted_trie_updates, sorted_post_state } = diff;
        self.prepend_account_trie(block_number, &sorted_trie_updates)?;
        self.prepend_storage_trie(block_number, &sorted_trie_updates)?;
        self.prepend_hashed_accounts(block_number, &sorted_post_state)?;
        self.prepend_hashed_storages(block_number, &sorted_post_state)?;
        self.set_earliest_block_number_inner(block_number - 1, block_ref.parent)
    }

    /// Finish the current transaction and report persistence failures.
    fn commit(self) -> OpProofsStorageResult<()> {
        self.tx.commit()?;
        Ok(())
    }
}
