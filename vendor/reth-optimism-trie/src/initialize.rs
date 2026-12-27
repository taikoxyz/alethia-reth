//! Initialization job for proofs storage. Handles storing the existing state into the proofs
//! storage.

use crate::{
    OpProofsStorageError, OpProofsStorageResult, OpProofsStore,
    api::{InitialStateStatus, OpProofsInitProvider},
};
use alloy_eips::BlockNumHash;
use alloy_primitives::B256;
use reth_db::{cursor::DbCursorRO, table::Table, tables, transaction::DbTx};
use reth_primitives_traits::StorageEntry;
use reth_stages_types::StageId;
use reth_storage_api::{StorageSettings, metadata::keys::PIPELINE_UNWIND};
use reth_trie_common::{BranchNodeCompact, Nibbles, PackedStoredNibbles, StoredNibbles};
use std::time::Instant;
use tracing::info;

/// Number of rows copied per write transaction and per progress line.
const INITIALIZE_STORAGE_THRESHOLD: usize = 100000;

/// Controls which reth DB table codec is used when reading trie data during initialization.
///
/// Reth stores trie nibbles in two formats depending on when the node was first synced:
/// - [`RethTrieStorageLayout::Packed`]: v2 — nibbles packed 2-per-byte, 33-byte fixed-size keys.
/// - [`RethTrieStorageLayout::Legacy`]: v1 — nibbles stored 1-per-byte, variable-length keys.
///
/// The active layout is stored in reth's `Metadata` table under `storage_settings`.
/// Use [`reth_provider::StorageSettingsCache::cached_storage_settings`] to detect it at runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RethTrieStorageLayout {
    /// v2 packed layout: uses `PackedAccountsTrie` and `PackedStoragesTrie`.
    Packed,
    /// v1 legacy layout: uses `AccountsTrie` and `StoragesTrie`.
    Legacy,
}

impl From<StorageSettings> for RethTrieStorageLayout {
    /// Layout of a reth database with these settings.
    fn from(settings: StorageSettings) -> Self {
        if settings.is_v2() { Self::Packed } else { Self::Legacy }
    }
}

/// Initialization job for external storage.
#[derive(Debug)]
pub struct InitializationJob<Tx: DbTx, S: OpProofsStore + Send> {
    /// Destination for the initial copy.
    storage: S,
    /// Source snapshot held stable throughout the copy.
    tx: Tx,
    /// Encoding used for trie paths in the source tables.
    trie_layout: RethTrieStorageLayout,
}

impl<Tx: DbTx, S: OpProofsStore + Send> InitializationJob<Tx, S> {
    /// Bind the source snapshot and its key encoding to the destination store.
    pub const fn new(storage: S, tx: Tx, trie_layout: RethTrieStorageLayout) -> Self {
        Self { storage, tx, trie_layout }
    }
}

/// Trait to estimate the progress of a chunked job based on a key seen so far.
pub(crate) trait CompletionEstimatable {
    /// Progress estimate as a fraction in `[0.0, 1.0]`.
    fn estimate_progress(&self) -> f64;
}

impl CompletionEstimatable for B256 {
    /// Estimate the fraction of ordered keys already visited from this prefix.
    fn estimate_progress(&self) -> f64 {
        // use the first 3 bytes as a progress estimate
        u32::from_be_bytes([0, self[0], self[1], self[2]]) as f64 / (1u32 << 24) as f64
    }
}

impl CompletionEstimatable for PackedStoredNibbles {
    /// Estimate the fraction of ordered keys already visited from this prefix.
    fn estimate_progress(&self) -> f64 {
        StoredNibbles(self.0).estimate_progress()
    }
}

impl CompletionEstimatable for StoredNibbles {
    /// Estimate the fraction of ordered keys already visited from this prefix.
    fn estimate_progress(&self) -> f64 {
        // use the first 6 nibbles as a progress estimate
        let progress_nibbles = self.0.slice(..self.0.len().min(6));
        let mut val: u64 = 0;
        for nibble in progress_nibbles.iter() {
            val = (val << 4) | nibble as u64;
        }
        val as f64 / (16u64.pow(progress_nibbles.len() as u32)) as f64
    }
}

/// Store hashed storage rows sorted by `(address, slot)`, with one call per address.
///
/// Keeping the source order lets the MDBX implementation use `append_dup` (O(1) per entry, no
/// B-tree traversal). This keeps page-cache pressure constant regardless of table size, which is
/// critical on 16 GB machines.
fn store_hashed_storages(
    provider: &impl OpProofsInitProvider,
    rows: Vec<(B256, StorageEntry)>,
) -> OpProofsStorageResult<()> {
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let slots = group.iter().map(|(_, entry)| (entry.key, entry.value)).collect();
        provider.store_hashed_storages(group[0].0, slots)?;
    }
    Ok(())
}

/// Store storage trie nodes sorted by `(address, path)`, with one call per address.
///
/// Keeps the source order for `append_dup`, like [`store_hashed_storages`].
fn store_storage_branches(
    provider: &impl OpProofsInitProvider,
    rows: Vec<(B256, Nibbles, BranchNodeCompact)>,
) -> OpProofsStorageResult<()> {
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let nodes = group.iter().map(|(_, path, node)| (*path, node.clone())).collect();
        provider.store_storage_branches(group[0].0, nodes)?;
    }
    Ok(())
}

impl<Tx: DbTx + Sync, S: OpProofsStore + Send> InitializationJob<Tx, S> {
    /// Copy table `T` in key order. Handles batching and logging.
    ///
    /// `store` writes one batch, which commits in its own transaction.
    fn initialize<T>(
        &self,
        name: &str,
        store: impl Fn(&S::Initializer<'_>, Vec<(T::Key, T::Value)>) -> OpProofsStorageResult<()>,
    ) -> Result<(), OpProofsStorageError>
    where
        T: Table,
        T::Key: CompletionEstimatable,
    {
        info!(target: "trie::initialize", "Starting {} initialization", name);
        let start_time = Instant::now();

        let store_batch = |batch| -> OpProofsStorageResult<()> {
            let provider = self.storage.initialization_provider()?;
            store(&provider, batch)?;
            provider.commit()
        };

        let mut batch = Vec::new();
        let mut total_entries: usize = 0;

        let mut cursor = self.tx.cursor_read::<T>()?;
        for entry in cursor.walk(None)? {
            batch.push(entry?);
            total_entries += 1;

            if batch.len() >= INITIALIZE_STORAGE_THRESHOLD {
                let progress = batch.last().expect("non-empty batch").0.estimate_progress();
                let progress_per_second = progress / start_time.elapsed().as_secs_f64();
                let estimated_total_time = if progress_per_second.is_normal() {
                    (1.0 - progress) / progress_per_second
                } else {
                    0.0
                };
                let progress_pct = progress * 100.0;
                info!(
                    target: "trie::initialize",
                    "Processed {} {}, progress: {progress_pct:.2}%, ETA: {}s",
                    name, total_entries, estimated_total_time,
                );
                store_batch(std::mem::take(&mut batch))?;
            }
        }

        if !batch.is_empty() {
            info!(target: "trie::initialize", "Storing final {} entries", name);
            store_batch(batch)?;
        }

        info!(
            target: "trie::initialize",
            "{} initialization complete: {} entries", name, total_entries,
        );
        Ok(())
    }

    /// Run complete initialization of all preimage data
    fn initialize_trie(&self) -> Result<(), OpProofsStorageError> {
        self.initialize::<tables::HashedAccounts>("hashed accounts", |provider, rows| {
            provider.store_hashed_accounts(rows)
        })?;
        self.initialize::<tables::HashedStorages>("hashed storage", |provider, rows| {
            store_hashed_storages(provider, rows)
        })?;
        match self.trie_layout {
            RethTrieStorageLayout::Packed => {
                self.initialize::<tables::PackedStoragesTrie>("storage trie", |provider, rows| {
                    let rows = rows.into_iter().map(|(addr, e)| (addr, e.nibbles.0, e.node));
                    store_storage_branches(provider, rows.collect())
                })?;
                self.initialize::<tables::PackedAccountsTrie>("accounts trie", |provider, rows| {
                    let nodes = rows.into_iter().map(|(path, node)| (path.0, node));
                    provider.store_account_branches(nodes.collect())
                })
            }
            RethTrieStorageLayout::Legacy => {
                self.initialize::<tables::StoragesTrie>("storage trie", |provider, rows| {
                    let rows = rows.into_iter().map(|(addr, e)| (addr, e.nibbles.0, e.node));
                    store_storage_branches(provider, rows.collect())
                })?;
                self.initialize::<tables::AccountsTrie>("accounts trie", |provider, rows| {
                    let nodes = rows.into_iter().map(|(path, node)| (path.0, node));
                    provider.store_account_branches(nodes.collect())
                })
            }
        }
    }

    /// Refuses a source database whose hashed-state/trie frontier lags its Finish checkpoint.
    ///
    /// With state masking, reth persists block data through the Finish checkpoint while the
    /// hashed-state and trie tables hold a merge that omits updates later overwritten by the
    /// in-memory masking suffix, so copying them would seed a state that matches no block. An
    /// interrupted pipeline unwind leaves the stage checkpoints at different blocks; reth records
    /// that with a metadata marker until the unwind completes.
    fn ensure_source_state_trie_durable(&self) -> Result<(), OpProofsStorageError> {
        if self.tx.get::<tables::Metadata>(PIPELINE_UNWIND.to_string())?.is_some() {
            return Err(OpProofsStorageError::InitializeSourcePipelineUnwindPending);
        }
        let Some(finish) = self.tx.get::<tables::StageCheckpoints>(StageId::Finish.to_string())?
        else {
            return Ok(());
        };
        match finish.finish_stage_checkpoint().and_then(|finish| finish.partial_state_trie()) {
            Some(partial_state_trie) if partial_state_trie < finish.block_number => {
                Err(OpProofsStorageError::InitializeSourceStateTrieLagging {
                    db_tip: finish.block_number,
                    partial_state_trie,
                })
            }
            _ => Ok(()),
        }
    }

    /// Run the initialization job.
    pub fn run(&self, best_number: u64, best_hash: B256) -> Result<(), OpProofsStorageError> {
        let provider = self.storage.initialization_provider()?;
        let anchor = provider.initial_state_anchor()?;

        match anchor.status {
            InitialStateStatus::Completed => return Ok(()),
            InitialStateStatus::NotStarted => {
                self.ensure_source_state_trie_durable()?;
                provider.set_initial_state_anchor(BlockNumHash::new(best_number, best_hash))?;
                provider.commit()?;
            }
            // The tables already hold part of a copy, which would mix two states.
            InitialStateStatus::InProgress => {
                return Err(OpProofsStorageError::InitializeStorageInconsistentState);
            }
        }

        self.initialize_trie()?;

        let provider = self.storage.initialization_provider()?;
        provider.commit_initial_state()?;
        provider.commit()?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MdbxProofsStorage, OpProofsProviderRO, api::InitialStateAnchor};
    use alloy_eips::NumHash;
    use alloy_primitives::{Address, U256, keccak256};
    use reth_db::{
        Database, cursor::DbCursorRW, test_utils::create_test_rw_db, transaction::DbTxMut,
    };
    use reth_primitives_traits::Account;
    use reth_trie::{
        StorageTrieEntry, StoredNibblesSubKey, TrieMask, hashed_cursor::HashedCursor,
        trie_cursor::TrieCursor,
    };
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    /// Helper function to create a key
    fn k(b: u8) -> B256 {
        let mut bytes = [0u8; 32];
        bytes[0] = b;
        B256::from(bytes)
    }

    fn create_test_branch_node() -> BranchNodeCompact {
        let mut state_mask = TrieMask::default();
        state_mask.set_bit(0);
        state_mask.set_bit(1);

        BranchNodeCompact {
            state_mask,
            tree_mask: TrieMask::default(),
            hash_mask: TrieMask::default(),
            hashes: Arc::new(vec![]),
            root_hash: None,
        }
    }

    #[test]
    fn test_initialize_hashed_accounts() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let tx = db.tx_mut().unwrap();
        let mut cursor = tx.cursor_write::<tables::HashedAccounts>().unwrap();

        let mut accounts = vec![
            (
                keccak256(Address::repeat_byte(0x01)),
                Account { nonce: 1, balance: U256::from(100), bytecode_hash: None },
            ),
            (
                keccak256(Address::repeat_byte(0x02)),
                Account { nonce: 2, balance: U256::from(200), bytecode_hash: None },
            ),
            (
                keccak256(Address::repeat_byte(0x03)),
                Account { nonce: 3, balance: U256::from(300), bytecode_hash: None },
            ),
        ];

        // Sort accounts by address for cursor.append (which requires sorted order)
        accounts.sort_by_key(|(addr, _)| *addr);

        for (addr, account) in &accounts {
            cursor.append(*addr, account).unwrap();
        }
        drop(cursor);
        tx.commit().unwrap();

        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Packed);
        job.initialize_trie().unwrap();

        // Verify data was stored (will be in sorted order)
        let mut account_cursor = storage.provider_ro().unwrap().account_hashed_cursor(100).unwrap();
        let mut count = 0;
        while let Some((key, account)) = account_cursor.next().unwrap() {
            let expected = accounts.iter().find(|(addr, _)| *addr == key).unwrap();
            assert_eq!((key, account), *expected);
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn test_initialize_hashed_storage() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let tx = db.tx_mut().unwrap();
        let mut cursor = tx.cursor_dup_write::<tables::HashedStorages>().unwrap();

        let addr1 = keccak256(Address::repeat_byte(0x01));
        let addr2 = keccak256(Address::repeat_byte(0x02));

        let storage_entries = vec![
            (
                addr1,
                StorageEntry { key: keccak256(B256::repeat_byte(0x10)), value: U256::from(100) },
            ),
            (
                addr1,
                StorageEntry { key: keccak256(B256::repeat_byte(0x20)), value: U256::from(200) },
            ),
            (
                addr2,
                StorageEntry { key: keccak256(B256::repeat_byte(0x30)), value: U256::from(300) },
            ),
        ];

        for (addr, entry) in &storage_entries {
            cursor.upsert(*addr, entry).unwrap();
        }
        drop(cursor);
        tx.commit().unwrap();

        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Packed);
        job.initialize_trie().unwrap();

        let mut storage_cursor =
            storage.provider_ro().unwrap().storage_hashed_cursor(addr1, 100).unwrap();
        let mut found = vec![];
        while let Some((key, value)) = storage_cursor.next().unwrap() {
            found.push((key, value));
        }
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], (storage_entries[0].1.key, storage_entries[0].1.value));
        assert_eq!(found[1], (storage_entries[1].1.key, storage_entries[1].1.value));

        let mut storage_cursor =
            storage.provider_ro().unwrap().storage_hashed_cursor(addr2, 100).unwrap();
        let mut found = vec![];
        while let Some((key, value)) = storage_cursor.next().unwrap() {
            found.push((key, value));
        }
        assert_eq!(found.len(), 1);
        assert_eq!(found[0], (storage_entries[2].1.key, storage_entries[2].1.value));
    }

    #[test]
    fn test_initialize_accounts_trie() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let tx = db.tx_mut().unwrap();
        let mut cursor = tx.cursor_write::<tables::PackedAccountsTrie>().unwrap();

        let branch = create_test_branch_node();
        let nodes = vec![
            (PackedStoredNibbles(Nibbles::from_nibbles_unchecked(vec![1])), branch.clone()),
            (PackedStoredNibbles(Nibbles::from_nibbles_unchecked(vec![2])), branch.clone()),
            (PackedStoredNibbles(Nibbles::from_nibbles_unchecked(vec![3])), branch),
        ];

        for (path, node) in &nodes {
            cursor.append(path.clone(), node).unwrap();
        }
        drop(cursor);
        tx.commit().unwrap();

        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Packed);
        job.initialize_trie().unwrap();

        let mut trie_cursor = storage.provider_ro().unwrap().account_trie_cursor(100).unwrap();
        let mut count = 0;
        while let Some((path, _node)) = trie_cursor.next().unwrap() {
            assert_eq!(path, nodes[count].0.0);
            count += 1;
        }
        assert_eq!(count, 3);
    }

    #[test]
    fn test_initialize_storages_trie() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let tx = db.tx_mut().unwrap();
        let mut cursor = tx.cursor_dup_write::<tables::StoragesTrie>().unwrap();

        let branch = create_test_branch_node();
        let addr1 = keccak256(Address::repeat_byte(0x01));
        let addr2 = keccak256(Address::repeat_byte(0x02));

        let nodes = vec![
            (
                addr1,
                StorageTrieEntry {
                    nibbles: StoredNibblesSubKey(Nibbles::from_nibbles_unchecked(vec![1])),
                    node: branch.clone(),
                },
            ),
            (
                addr1,
                StorageTrieEntry {
                    nibbles: StoredNibblesSubKey(Nibbles::from_nibbles_unchecked(vec![2])),
                    node: branch.clone(),
                },
            ),
            (
                addr2,
                StorageTrieEntry {
                    nibbles: StoredNibblesSubKey(Nibbles::from_nibbles_unchecked(vec![3])),
                    node: branch,
                },
            ),
        ];

        for (addr, entry) in &nodes {
            cursor.upsert(*addr, entry).unwrap();
        }
        drop(cursor);
        tx.commit().unwrap();

        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Legacy);
        job.initialize_trie().unwrap();

        let mut trie_cursor =
            storage.provider_ro().unwrap().storage_trie_cursor(addr1, 100).unwrap();
        let mut found = vec![];
        while let Some((path, _node)) = trie_cursor.next().unwrap() {
            found.push(path);
        }
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], nodes[0].1.nibbles.0);
        assert_eq!(found[1], nodes[1].1.nibbles.0);

        let mut trie_cursor =
            storage.provider_ro().unwrap().storage_trie_cursor(addr2, 100).unwrap();
        let mut found = vec![];
        while let Some((path, _node)) = trie_cursor.next().unwrap() {
            found.push(path);
        }
        assert_eq!(found.len(), 1);
        assert_eq!(found[0], nodes[2].1.nibbles.0);
    }

    #[test]
    fn test_full_initialize_run() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let tx = db.tx_mut().unwrap();

        let mut cursor = tx.cursor_write::<tables::HashedAccounts>().unwrap();
        let addr = keccak256(Address::repeat_byte(0x01));
        cursor
            .append(addr, &Account { nonce: 1, balance: U256::from(100), bytecode_hash: None })
            .unwrap();
        drop(cursor);

        let mut cursor = tx.cursor_dup_write::<tables::HashedStorages>().unwrap();
        cursor
            .upsert(
                addr,
                &StorageEntry { key: keccak256(B256::repeat_byte(0x10)), value: U256::from(100) },
            )
            .unwrap();
        drop(cursor);

        // Add account trie (v1 / legacy format)
        let mut cursor = tx.cursor_write::<tables::AccountsTrie>().unwrap();
        cursor
            .append(
                StoredNibbles(Nibbles::from_nibbles_unchecked(vec![1])),
                &create_test_branch_node(),
            )
            .unwrap();
        drop(cursor);

        let mut cursor = tx.cursor_dup_write::<tables::StoragesTrie>().unwrap();
        cursor
            .upsert(
                addr,
                &StorageTrieEntry {
                    nibbles: StoredNibblesSubKey(Nibbles::from_nibbles_unchecked(vec![1])),
                    node: create_test_branch_node(),
                },
            )
            .unwrap();
        drop(cursor);

        tx.commit().unwrap();

        // Run full initialization (v1 / legacy storage layout)
        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Legacy);
        let best_number = 100;
        let best_hash = B256::repeat_byte(0x42);

        assert_eq!(
            storage.initialization_provider().unwrap().initial_state_anchor().unwrap().block,
            None
        );
        assert!(matches!(
            storage.provider_ro().unwrap().get_earliest_block(),
            Err(OpProofsStorageError::NoBlocksFound)
        ));

        job.run(best_number, best_hash).unwrap();

        assert_eq!(
            storage.provider_ro().unwrap().get_earliest_block().unwrap(),
            NumHash::new(best_number, best_hash)
        );

        let mut account_cursor = storage.provider_ro().unwrap().account_hashed_cursor(100).unwrap();
        assert!(account_cursor.next().unwrap().is_some());

        let mut storage_cursor =
            storage.provider_ro().unwrap().storage_hashed_cursor(addr, 100).unwrap();
        assert!(storage_cursor.next().unwrap().is_some());

        let mut trie_cursor = storage.provider_ro().unwrap().account_trie_cursor(100).unwrap();
        assert!(trie_cursor.next().unwrap().is_some());

        let mut storage_trie_cursor =
            storage.provider_ro().unwrap().storage_trie_cursor(addr, 100).unwrap();
        assert!(storage_trie_cursor.next().unwrap().is_some());
    }

    #[test]
    fn test_initialize_run_skips_if_already_done() {
        let db = create_test_rw_db();
        let dir = TempDir::new().unwrap();
        let storage = Arc::new(MdbxProofsStorage::new(dir.path()).expect("env"));

        let init_provider = storage.initialization_provider().unwrap();
        init_provider
            .set_initial_state_anchor(BlockNumHash::new(50, B256::repeat_byte(0x01)))
            .expect("set anchor");
        init_provider.commit_initial_state().expect("commit anchor");
        init_provider.commit().expect("commit");

        let tx = db.tx().unwrap();
        let job = InitializationJob::new(storage.clone(), tx, RethTrieStorageLayout::Packed);

        job.run(100, B256::repeat_byte(0x42)).unwrap();

        // Should still have the old anchor
        let anchor_block = storage
            .initialization_provider()
            .unwrap()
            .initial_state_anchor()
            .expect("get anchor")
            .block
            .expect("block");
        assert_eq!(
            Some((anchor_block.number, anchor_block.hash)),
            Some((50, B256::repeat_byte(0x01)))
        );

        // Should still have the old earliest block
        assert_eq!(
            storage.provider_ro().unwrap().get_earliest_block().unwrap(),
            NumHash::new(50, B256::repeat_byte(0x01))
        );
    }

    /// Records the hashed address of every storage write, in call order.
    #[derive(Debug, Default)]
    struct RecordingInitProvider(Mutex<Vec<B256>>);

    impl OpProofsInitProvider for RecordingInitProvider {
        fn initial_state_anchor(&self) -> OpProofsStorageResult<InitialStateAnchor> {
            unimplemented!()
        }

        fn set_initial_state_anchor(&self, _anchor: BlockNumHash) -> OpProofsStorageResult<()> {
            unimplemented!()
        }

        fn store_account_branches(
            &self,
            _account_nodes: Vec<(Nibbles, BranchNodeCompact)>,
        ) -> OpProofsStorageResult<()> {
            unimplemented!()
        }

        fn store_storage_branches(
            &self,
            hashed_address: B256,
            _storage_nodes: Vec<(Nibbles, BranchNodeCompact)>,
        ) -> OpProofsStorageResult<()> {
            self.0.lock().unwrap().push(hashed_address);
            Ok(())
        }

        fn store_hashed_accounts(
            &self,
            _accounts: Vec<(B256, Account)>,
        ) -> OpProofsStorageResult<()> {
            unimplemented!()
        }

        fn store_hashed_storages(
            &self,
            hashed_address: B256,
            _storages: Vec<(B256, U256)>,
        ) -> OpProofsStorageResult<()> {
            self.0.lock().unwrap().push(hashed_address);
            Ok(())
        }

        fn commit_initial_state(&self) -> OpProofsStorageResult<BlockNumHash> {
            unimplemented!()
        }

        fn commit(self) -> OpProofsStorageResult<()> {
            unimplemented!()
        }
    }

    // The two tests below guard against grouping rows with a HashMap (or any other
    // order-randomizing collection).

    #[test]
    fn test_store_hashed_storages_preserves_sorted_address_order() {
        let provider = RecordingInitProvider::default();

        // Three addresses in ascending order
        let a = k(0x11);
        let b = k(0x22);
        let c = k(0x33);

        // Entries sorted by (address, slot) – the order the source cursor provides
        let entries = vec![
            (a, StorageEntry { key: k(0x01), value: U256::from(1) }),
            (a, StorageEntry { key: k(0x02), value: U256::from(2) }),
            (b, StorageEntry { key: k(0x03), value: U256::from(3) }),
            (c, StorageEntry { key: k(0x04), value: U256::from(4) }),
            (c, StorageEntry { key: k(0x05), value: U256::from(5) }),
        ];

        store_hashed_storages(&provider, entries).unwrap();

        let addresses = provider.0.lock().unwrap();
        assert_eq!(*addresses, vec![a, b, c], "addresses must be flushed in sorted (cursor) order");
    }

    #[test]
    fn test_store_storage_branches_preserves_sorted_address_order() {
        let provider = RecordingInitProvider::default();

        let a = k(0x11);
        let b = k(0x22);
        let c = k(0x33);

        let entry =
            |address, n| (address, Nibbles::from_nibbles_unchecked([n]), create_test_branch_node());
        let entries = vec![entry(a, 1), entry(b, 2), entry(b, 3), entry(c, 4)];

        store_storage_branches(&provider, entries).unwrap();

        let addresses = provider.0.lock().unwrap();
        assert_eq!(*addresses, vec![a, b, c], "addresses must be flushed in sorted (cursor) order");
    }

    // ── Source DB with a lagging hashed-state/trie frontier ─────────────

    mod partial_state_trie {
        use super::*;
        use crate::{
            OpProofsHashedAccountCursorFactory, OpProofsTrieCursorFactory,
            test_utils::{
                build_chain_with_partial_state_trie, create_storage, storage_contract_slot0,
            },
        };
        use reth_primitives_traits::AlloyBlockHeader;
        use reth_provider::{HeaderProvider, StorageSettingsCache};
        use reth_trie::StateRoot;

        /// Returns the proofs storage's slot-0 value and state root at `block`, and the header's
        /// state root.
        fn seeded_state(
            factory: &reth_provider::ProviderFactory<
                reth_provider::test_utils::MockNodeTypesWithDB,
            >,
            storage: &Arc<crate::MdbxProofsStorage>,
            block: u64,
        ) -> (Option<U256>, B256, B256) {
            let (hashed_address, hashed_slot) = storage_contract_slot0();
            let ro = storage.provider_ro().unwrap();
            let mut cursor = ro.storage_hashed_cursor(hashed_address, block).unwrap();
            let slot0 = cursor.seek(hashed_slot).unwrap().filter(|(k, _)| *k == hashed_slot);
            let root = StateRoot::new(
                OpProofsTrieCursorFactory::new(&ro, block),
                OpProofsHashedAccountCursorFactory::new(&ro, block),
            )
            .root()
            .unwrap();
            let header_root =
                factory.header_by_number(block).unwrap().expect("header").state_root();
            (slot0.map(|(_, v)| v), root, header_root)
        }

        fn layout(
            factory: &reth_provider::ProviderFactory<
                reth_provider::test_utils::MockNodeTypesWithDB,
            >,
        ) -> RethTrieStorageLayout {
            factory.cached_storage_settings().into()
        }

        /// Control: a fully flushed source seeds exactly the tip's state.
        #[test]
        fn run_seeds_tip_state_when_state_trie_is_durable() {
            let (factory, tip, tip_hash) = build_chain_with_partial_state_trie(6, 6);
            let storage = create_storage();
            let tx = factory.db_ref().tx().unwrap();
            InitializationJob::new(storage.clone(), tx, layout(&factory))
                .run(tip, tip_hash)
                .unwrap();

            let (slot0, root, header_root) = seeded_state(&factory, &storage, tip);
            assert_eq!(slot0, Some(U256::from(tip)));
            assert_eq!(root, header_root);
        }

        /// State masking leaves the hashed-state/trie tables behind the Finish checkpoint until
        /// `op-reth node` repairs them on launch. Initialization must refuse such a source
        /// instead of anchoring a state that matches no block at the tip.
        #[test]
        fn run_refuses_lagging_state_trie() {
            let (factory, tip, tip_hash) = build_chain_with_partial_state_trie(6, 3);
            let storage = create_storage();
            let tx = factory.db_ref().tx().unwrap();
            let result =
                InitializationJob::new(storage.clone(), tx, layout(&factory)).run(tip, tip_hash);

            match result {
                Err(OpProofsStorageError::InitializeSourceStateTrieLagging {
                    db_tip: 6,
                    partial_state_trie: 3,
                }) => {}
                Ok(()) => {
                    let (slot0, root, header_root) = seeded_state(&factory, &storage, tip);
                    panic!(
                        "initialization anchored at #{tip} from a lagging state trie: \
                         seeded slot0 = {slot0:?} (tip value {tip}), \
                         seeded state root {root} vs header #{tip} state root {header_root}"
                    );
                }
                Err(err) => panic!("unexpected error: {err:?}"),
            }
            assert!(matches!(
                storage.provider_ro().unwrap().get_earliest_block(),
                Err(OpProofsStorageError::NoBlocksFound)
            ));
        }

        /// An interrupted pipeline unwind leaves the stage checkpoints at different blocks under
        /// a plain Finish checkpoint. Only the pipeline's unwind marker reveals it.
        #[test]
        fn run_refuses_interrupted_pipeline_unwind() {
            let (factory, _, _) = build_chain_with_partial_state_trie(6, 3);
            let tx = factory.db_ref().tx_mut().unwrap();
            tx.put::<tables::StageCheckpoints>(
                StageId::Finish.to_string(),
                reth_stages_types::StageCheckpoint::new(3),
            )
            .unwrap();
            tx.put::<tables::Metadata>(PIPELINE_UNWIND.to_string(), vec![]).unwrap();
            tx.commit().unwrap();

            let hash = reth_provider::BlockHashReader::block_hash(&factory, 3).unwrap().unwrap();
            let storage = create_storage();
            let tx = factory.db_ref().tx().unwrap();
            let result = InitializationJob::new(storage.clone(), tx, layout(&factory)).run(3, hash);

            assert!(
                matches!(result, Err(OpProofsStorageError::InitializeSourcePipelineUnwindPending)),
                "unexpected result: {result:?}"
            );
            assert!(matches!(
                storage.provider_ro().unwrap().get_earliest_block(),
                Err(OpProofsStorageError::NoBlocksFound)
            ));
        }
    }
}
