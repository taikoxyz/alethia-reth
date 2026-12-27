//! Tests for the MDBX proof storage.

use super::*;
use crate::{db::models, test_utils::setup_db};
use alloy_eips::NumHash;
use reth_db::{
    BlockNumberList, Database, DatabaseEnv,
    cursor::{DbCursorRW, DbDupCursorRO},
    mdbx::{self, DatabaseArguments, init_db_for},
    models::sharded_key::ShardedKey,
    transaction::{DbTx, DbTxMut},
};
use reth_trie::{
    HashedStorage,
    updates::{StorageTrieUpdates, TrieUpdates},
};
use tempfile::TempDir;

use crate::{
    BlockStateDiff, OpProofsStorageError,
    api::{OpProofsBackfillProvider, OpProofsInitProvider, OpProofsProviderRO, OpProofsProviderRw},
    db::{
        ProofWindowKey, V2ProofWindow,
        models::{
            BlockNumberHashedAddress, HashedAccountShardedKey, HashedStorageShardedKey,
            V2AccountTrieChangeSets, V2AccountsTrie, V2AccountsTrieHistory,
            V2HashedAccountChangeSets, V2HashedAccounts, V2HashedAccountsHistory,
            V2HashedStorageChangeSets, V2HashedStorages, V2HashedStoragesHistory,
            V2StorageTrieChangeSets, V2StoragesTrie, V2StoragesTrieHistory,
        },
    },
};
use alloy_eips::{BlockNumHash, eip1898::BlockWithParent};
use alloy_primitives::{B256, U256};
use reth_db::cursor::DbCursorRO;
use reth_primitives_traits::Account;
use reth_trie::{BranchNodeCompact, HashedPostState, Nibbles, StoredNibbles, StoredNibblesSubKey};

fn make_block_ref(number: u64, hash: B256, parent: B256) -> BlockWithParent {
    BlockWithParent::new(parent, NumHash::new(number, hash))
}

fn sample_account() -> Account {
    Account { nonce: 1, balance: U256::from(100u64), ..Default::default() }
}

fn sample_node() -> BranchNodeCompact {
    BranchNodeCompact::new(0b1, 0, 0, vec![], Some(B256::repeat_byte(0xAB)))
}

// Adapted from omerfirmak's reproduction in ethereum-optimism/optimism#22501:
// https://github.com/ethereum-optimism/optimism/issues/22501
// Keep historical-value checks independent of the shard's physical key. A finite key
// equal to the surviving maximum can also give correct reads; the sentinel-layout
// check below is a separate structural requirement, not another wrong-value report.
mod history_shard_unwind_regressions {
    use super::*;
    use reth_trie::hashed_cursor::HashedCursor;

    const ADDR: B256 = B256::repeat_byte(0xA1);
    const TIP: u64 = 2_100;
    const UNWIND_FROM: u64 = 1_801;

    fn block_hash(number: u64) -> B256 {
        let mut bytes = [0; 32];
        bytes[24..].copy_from_slice(&number.to_be_bytes());
        B256::new(bytes)
    }

    fn block_ref(number: u64) -> BlockWithParent {
        make_block_ref(number, block_hash(number), block_hash(number - 1))
    }

    fn nonce_diff(number: u64) -> BlockStateDiff {
        let mut post_state = HashedPostState::default();
        post_state.accounts.insert(ADDR, Some(Account { nonce: number, ..Default::default() }));
        BlockStateDiff {
            sorted_trie_updates: TrieUpdates::default().into_sorted(),
            sorted_post_state: post_state.into_sorted(),
        }
    }

    fn store_blocks(
        db: &DatabaseEnv,
        range: std::ops::RangeInclusive<u64>,
        diff: impl Fn(u64) -> BlockStateDiff,
    ) {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw tx"));
        let tip = *range.end();
        let mut collector = write::HistoryCollector::default();
        for number in range {
            provider
                .store_block_updates(number, diff(number), &mut collector)
                .expect("store block");
        }
        provider.flush_collected_history(collector).expect("flush history");
        provider.set_latest_block_number_inner(tip, block_hash(tip)).expect("set latest");
        OpProofsProviderRw::commit(provider).expect("commit blocks");
    }

    fn setup_empty_history() -> DatabaseEnv {
        let db = setup_db();
        {
            let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw tx"));
            provider
                .store_hashed_accounts(vec![(ADDR, Account::default())])
                .expect("initial account");
            provider.set_initial_state_anchor(BlockNumHash::new(0, block_hash(0))).expect("anchor");
            provider.commit_initial_state().expect("initial state");
            OpProofsInitProvider::commit(provider).expect("commit initial state");
        }
        db
    }

    fn setup_history(diff: impl Fn(u64) -> BlockStateDiff) -> DatabaseEnv {
        let db = setup_empty_history();
        store_blocks(&db, 1..=TIP, diff);
        db
    }

    fn unwind_from(db: &DatabaseEnv, number: u64) {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw tx"));
        provider.unwind_history(block_ref(number)).expect("unwind");
        OpProofsProviderRw::commit(provider).expect("commit unwind");
    }

    fn nonces_at(db: &DatabaseEnv, blocks: &[u64]) -> Vec<(u64, u64)> {
        let provider = MdbxProofsProvider::new(db.tx().expect("ro tx"));
        blocks
            .iter()
            .map(|&number| {
                let (address, account) = provider
                    .account_hashed_cursor(number)
                    .expect("account cursor")
                    .seek(ADDR)
                    .expect("seek account")
                    .expect("account exists");
                assert_eq!(address, ADDR);
                (number, account.nonce)
            })
            .collect()
    }

    fn account_shards(db: &DatabaseEnv) -> Vec<(u64, u64)> {
        let tx = db.tx().expect("ro tx");
        let mut cursor = tx.cursor_read::<V2HashedAccountsHistory>().expect("history cursor");
        let mut result = Vec::new();
        let mut entry = cursor.seek(HashedAccountShardedKey::new(ADDR, 0)).expect("seek history");
        while let Some((key, list)) = entry {
            if key.0.key != ADDR {
                break;
            }
            result.push((
                key.0.highest_block_number,
                list.iter().next_back().expect("nonempty shard"),
            ));
            entry = cursor.next().expect("next shard");
        }
        result
    }

    #[test]
    fn partial_unwind_then_refill_preserves_historical_nonces() {
        let db = setup_history(nonce_diff);
        let blocks = [1_500, 1_799, 1_800, 1_850, 1_900, 1_999, 2_000, TIP];
        let expected: Vec<_> = blocks.iter().map(|&number| (number, number)).collect();
        assert_eq!(nonces_at(&db, &blocks), expected, "baseline historical values");

        unwind_from(&db, UNWIND_FROM);
        store_blocks(&db, UNWIND_FROM..=TIP, nonce_diff);

        assert_eq!(account_shards(&db), vec![(2_000, 2_000), (u64::MAX, TIP)], "canonical shards");
        assert_eq!(nonces_at(&db, &blocks), expected, "historical values after unwind and refill");
    }

    #[test]
    fn lower_end_retention_preserves_historical_nonces() {
        let db = setup_history(nonce_diff);
        let blocks = [1_801, 1_850, 1_900, 1_999, 2_000, TIP];
        let expected: Vec<_> = blocks.iter().map(|&number| (number, number)).collect();
        assert_eq!(nonces_at(&db, &blocks), expected, "baseline historical values");
        {
            let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw tx"));
            provider.prune_earliest_state(block_ref(UNWIND_FROM).block).expect("prune low end");
            OpProofsProviderRw::commit(provider).expect("commit retention");
        }

        assert_eq!(nonces_at(&db, &blocks), expected, "retained historical values");
        assert_eq!(
            account_shards(&db),
            vec![(2_000, 2_000), (u64::MAX, TIP)],
            "removing low entries does not change a surviving shard's maximum"
        );
    }

    #[test]
    fn partial_unwind_then_refill_preserves_composite_storage_keys() {
        let keys = [
            (ADDR, B256::repeat_byte(0x11), 10_000u64),
            (ADDR, B256::repeat_byte(0x22), 20_000u64),
            (B256::repeat_byte(0xB1), B256::repeat_byte(0x11), 30_000u64),
        ];
        let diff = |number| {
            let mut post_state = HashedPostState::default();
            for &(address, slot, offset) in &keys {
                post_state
                    .storages
                    .entry(address)
                    .or_default()
                    .storage
                    .insert(slot, U256::from(offset + number));
            }
            BlockStateDiff {
                sorted_trie_updates: TrieUpdates::default().into_sorted(),
                sorted_post_state: post_state.into_sorted(),
            }
        };
        let db = setup_history(diff);
        let blocks = [1_799, 1_800, 1_850, 1_999, 2_000, TIP];
        let expected: Vec<_> = blocks
            .iter()
            .flat_map(|&number| {
                keys.iter().map(move |&(address, slot, offset)| {
                    (number, address, slot, U256::from(offset + number))
                })
            })
            .collect();
        let read_values = || {
            let provider = MdbxProofsProvider::new(db.tx().expect("ro tx"));
            let mut values = Vec::new();
            for number in blocks {
                for &(address, slot, _) in &keys {
                    let (actual_slot, value) = provider
                        .storage_hashed_cursor(address, number)
                        .expect("storage cursor")
                        .seek(slot)
                        .expect("seek storage")
                        .expect("storage exists");
                    assert_eq!(actual_slot, slot);
                    values.push((number, address, slot, value));
                }
            }
            values
        };
        assert_eq!(read_values(), expected, "baseline values for distinct address/slot pairs");

        unwind_from(&db, UNWIND_FROM);
        store_blocks(&db, UNWIND_FROM..=TIP, diff);

        assert_eq!(read_values(), expected, "address/slot-specific values after unwind and refill");
    }

    fn decoded_rows<T: reth_db::table::Table>(db: &DatabaseEnv) -> Vec<(T::Key, T::Value)> {
        let tx = db.tx().expect("ro tx");
        let mut cursor = tx.cursor_read::<T>().expect("snapshot cursor");
        let mut rows = Vec::new();
        let mut entry = cursor.first().expect("first snapshot row");
        while let Some(row) = entry {
            rows.push(row);
            entry = cursor.next().expect("next snapshot row");
        }
        rows
    }

    fn history_rows<T>(db: &DatabaseEnv) -> Vec<(T::Key, Vec<u64>)>
    where
        T: reth_db::table::Table<Value = BlockNumberList>,
    {
        decoded_rows::<T>(db).into_iter().map(|(key, list)| (key, list.iter().collect())).collect()
    }

    // Compare decoded rows in the 13 tables changed by forward updates and unwind.
    // Backfill metadata is deliberately outside this fixture's contract.
    fn forward_state_snapshot(db: &DatabaseEnv) -> impl PartialEq + std::fmt::Debug {
        (
            (
                decoded_rows::<V2AccountsTrie>(db),
                decoded_rows::<V2StoragesTrie>(db),
                decoded_rows::<V2HashedAccounts>(db),
                decoded_rows::<V2HashedStorages>(db),
            ),
            (
                decoded_rows::<V2AccountTrieChangeSets>(db),
                decoded_rows::<V2StorageTrieChangeSets>(db),
                decoded_rows::<V2HashedAccountChangeSets>(db),
                decoded_rows::<V2HashedStorageChangeSets>(db),
            ),
            (
                history_rows::<V2AccountsTrieHistory>(db),
                history_rows::<V2StoragesTrieHistory>(db),
                history_rows::<V2HashedAccountsHistory>(db),
                history_rows::<V2HashedStoragesHistory>(db),
            ),
            decoded_rows::<V2ProofWindow>(db),
        )
    }

    fn all_history_tables_diff(number: u64, seed_length: u64) -> BlockStateDiff {
        let mut trie_updates = TrieUpdates::default();
        let mut post_state = HashedPostState::default();
        // A hot key, two unchanged neighbours (same address / same storage subkey),
        // and a key that exists only in the suffix being unwound. Distinct account
        // trie paths also put neighbours on either side of the hot path.
        let keys = [
            (ADDR, 0x22, 2, 2, true),
            (ADDR, 0x11, 1, 1, number == 1 && seed_length > 0),
            (B256::repeat_byte(0xB1), 0x22, 3, 2, number == 1 && seed_length > 0),
            (B256::repeat_byte(0xC1), 0x33, 4, 4, number > seed_length),
        ];
        for (address, slot_byte, account_nibble, storage_nibble, update) in keys {
            if !update {
                continue;
            }
            let node = BranchNodeCompact::new(0b1, 0, 0, vec![], Some(block_hash(number)));
            trie_updates
                .account_nodes
                .insert(Nibbles::from_nibbles_unchecked([account_nibble]), node.clone());
            trie_updates
                .storage_tries
                .entry(address)
                .or_default()
                .storage_nodes
                .insert(Nibbles::from_nibbles_unchecked([storage_nibble]), node);
            post_state
                .accounts
                .insert(address, Some(Account { nonce: number, ..Default::default() }));
            post_state
                .storages
                .entry(address)
                .or_default()
                .storage
                .insert(B256::repeat_byte(slot_byte), U256::from(number));
        }
        BlockStateDiff {
            sorted_trie_updates: trie_updates.into_sorted(),
            sorted_post_state: post_state.into_sorted(),
        }
    }

    #[test_case::test_case(0; "empty seed")]
    #[test_case::test_case(1; "one entry")]
    #[test_case::test_case(1_800; "partial shard")]
    #[test_case::test_case(1_999; "before boundary")]
    #[test_case::test_case(2_000; "at boundary")]
    #[test_case::test_case(2_001; "after boundary")]
    #[test_case::test_case(4_000; "two full shards")]
    fn all_history_tables_roundtrip(seed_length: u64) {
        let db = setup_empty_history();
        let diff = |number| all_history_tables_diff(number, seed_length);
        if seed_length > 0 {
            store_blocks(&db, 1..=seed_length, diff);
        }
        let expected = forward_state_snapshot(&db);
        // Only successful contiguous appends occur between snapshots: no pruning,
        // backfill, snapshot updates, or direct table writes. All storage values are
        // nonzero. This avoids assuming an inverse for arbitrary database layouts.
        let suffix_end = seed_length + 2 * NUM_OF_INDICES_IN_SHARD as u64 + 1;
        for round in 0..2 {
            store_blocks(&db, (seed_length + 1)..=suffix_end, diff);
            assert!(
                forward_state_snapshot(&db) != expected,
                "suffix must change the snapshot (seed={seed_length}, round={round})"
            );
            unwind_from(&db, seed_length + 1);
            assert!(
                forward_state_snapshot(&db) == expected,
                "unwind must restore all 13 forward-state tables (seed={seed_length}, round={round})"
            );
        }
    }

    // Histories written before this fix can lack a sentinel tail: the old forward
    // prune deleted the sentinel and left the boundary shard under a finite key.
    // Upgraded databases keep those layouts, so a later unwind must still remove
    // the key's suffix entries.
    fn move_account_sentinel_to(db: &DatabaseEnv, legacy_key: u64) {
        let tx = db.tx_mut().expect("rw tx");
        {
            let mut cursor = tx.cursor_write::<V2HashedAccountsHistory>().expect("history cursor");
            // Pre-fix code already leaves no sentinel here; only rewrite if one exists.
            if let Some((_, list)) = cursor
                .seek_exact(HashedAccountShardedKey::new(ADDR, u64::MAX))
                .expect("seek sentinel")
            {
                cursor.delete_current().expect("delete sentinel");
                cursor
                    .upsert(HashedAccountShardedKey::new(ADDR, legacy_key), &list)
                    .expect("write legacy key");
            }
        }
        tx.commit().expect("commit legacy layout");
    }

    fn nonce_at(db: &DatabaseEnv, number: u64) -> Option<u64> {
        let provider = MdbxProofsProvider::new(db.tx().expect("ro tx"));
        provider
            .account_hashed_cursor(number)
            .expect("account cursor")
            .seek(ADDR)
            .expect("seek account")
            .filter(|(address, _)| *address == ADDR)
            .map(|(_, account)| account.nonce)
    }

    fn assert_unwind_normalizes_legacy_tail(
        first_unwind: u64,
        legacy_key: u64,
        second_unwind: u64,
    ) {
        let db = setup_history(nonce_diff);
        unwind_from(&db, first_unwind);
        move_account_sentinel_to(&db, legacy_key);
        assert_eq!(account_shards(&db), vec![(legacy_key, first_unwind - 1)], "legacy layout");

        unwind_from(&db, second_unwind);
        assert_eq!(
            account_shards(&db),
            vec![(u64::MAX, second_unwind - 1)],
            "suffix removed and legacy tail normalized"
        );
    }

    #[test]
    fn unwind_normalizes_legacy_whole_tail_without_sentinel() {
        // Pre-fix result of `unwind_from(2_001)`: [(2_000, 2_000)], correct key, no sentinel.
        assert_unwind_normalizes_legacy_tail(2_001, 2_000, 1_995);
    }

    #[test]
    fn unwind_normalizes_legacy_stale_boundary_without_sentinel() {
        // Pre-fix result of `unwind_from(1_801)`: [(2_000, 1_800)], stale key, no sentinel.
        assert_unwind_normalizes_legacy_tail(1_801, 2_000, 1_500);
    }

    // The account changes in every block up to 1_990, in 1_995..=2_004, and at 2_050 and
    // 2_100. The first 2_000 entries therefore end at 2_004: one full shard keyed 2_004,
    // and a sentinel holding 2_050 and 2_100.
    fn sparse_nonce_diff(number: u64) -> BlockStateDiff {
        let touched = number <= 1_990 ||
            (1_995..=2_004).contains(&number) ||
            number == 2_050 ||
            number == TIP;
        let mut post_state = HashedPostState::default();
        if touched {
            post_state.accounts.insert(ADDR, Some(Account { nonce: number, ..Default::default() }));
        }
        BlockStateDiff {
            sorted_trie_updates: TrieUpdates::default().into_sorted(),
            sorted_post_state: post_state.into_sorted(),
        }
    }

    #[test]
    fn unwind_over_legacy_tail_keeps_sparse_history_correct() {
        let db = setup_history(sparse_nonce_diff);
        assert_eq!(account_shards(&db), vec![(2_004, 2_004), (u64::MAX, TIP)]);

        // Unwinding from 2_005 deletes the whole sentinel. Pre-fix code leaves the full
        // shard under its finite key with no sentinel; reproduce that if this code did not.
        unwind_from(&db, 2_005);
        move_account_sentinel_to(&db, 2_004);
        assert_eq!(account_shards(&db), vec![(2_004, 2_004)], "legacy layout");

        // Unwind into that shard. Blocks 1_991..=1_994 leave the account unchanged, so
        // below the new tip its value is the one written at 1_990.
        unwind_from(&db, 1_995);
        assert_eq!(nonce_at(&db, 1_992), Some(1_990), "value in the gap below the new tip");
        assert_eq!(nonce_at(&db, 1_994), Some(1_990), "value at the new tip");
    }

    fn storage_history_key(slot: B256, highest_block_number: u64) -> HashedStorageShardedKey {
        HashedStorageShardedKey {
            hashed_address: ADDR,
            sharded_key: ShardedKey::new(slot, highest_block_number),
        }
    }

    // These cursor-boundary fixtures seed history rows directly. A synthetic
    // changeset selects exactly one storage key through the existing internal
    // entry point; they are not block-execution or public-RPC regressions.
    fn unwind_seeded_storage_history(db: &DatabaseEnv, slot: B256, first_removed_block: u64) {
        let tx = db.tx_mut().expect("rw tx");
        tx.put::<V2HashedStorageChangeSets>(
            BlockNumberHashedAddress((first_removed_block, ADDR)),
            reth_primitives_traits::StorageEntry { key: slot, value: U256::ZERO },
        )
        .expect("seed affected storage key");
        let provider = MdbxProofsProvider::new(tx);
        // The entry point requires the range to end at the proof window's latest block.
        provider.set_earliest_block_number_inner(0, B256::ZERO).expect("seed window start");
        provider.set_latest_block_number_inner(10, B256::ZERO).expect("seed window end");
        provider
            .unwind_changesets_and_history(&(first_removed_block..=10))
            .expect("unwind seeded storage history");
        OpProofsProviderRw::commit(provider).expect("commit seeded unwind");
    }

    #[test]
    fn legacy_storage_tail_unwind_preserves_adjacent_slots() {
        let db = setup_db();
        let lower = B256::repeat_byte(0x11);
        let target = B256::repeat_byte(0x22);
        let upper = B256::repeat_byte(0x33);
        let neighbours = vec![
            (storage_history_key(lower, u64::MAX), vec![2, 8]),
            (storage_history_key(upper, u64::MAX), vec![3, 9]),
        ];
        {
            let tx = db.tx_mut().expect("rw tx");
            for (key, blocks) in &neighbours {
                tx.put::<V2HashedStoragesHistory>(
                    key.clone(),
                    BlockNumberList::new_pre_sorted(blocks.clone()),
                )
                .expect("seed neighbour");
            }
            tx.put::<V2HashedStoragesHistory>(
                storage_history_key(target, 10),
                BlockNumberList::new_pre_sorted(vec![1, 4, 7, 10]),
            )
            .expect("seed finite tail");
            tx.commit().expect("commit history fixture");
        }
        {
            let tx = db.tx().expect("ro tx");
            let mut cursor = tx.cursor_read::<V2HashedStoragesHistory>().expect("history cursor");
            let (key, _) = cursor
                .seek(storage_history_key(target, u64::MAX))
                .expect("seek missing sentinel")
                .expect("successor exists");
            assert_eq!(key, neighbours[1].0, "lookup starts on the upper slot, not at table end");
        }

        unwind_seeded_storage_history(&db, target, 6);
        assert_eq!(
            history_rows::<V2HashedStoragesHistory>(&db),
            vec![
                neighbours[0].clone(),
                (storage_history_key(target, u64::MAX), vec![1, 4]),
                neighbours[1].clone(),
            ],
            "partial removal normalizes only the target slot"
        );

        unwind_seeded_storage_history(&db, target, 1);
        assert_eq!(
            history_rows::<V2HashedStoragesHistory>(&db),
            neighbours,
            "complete removal must stop before the lower slot"
        );
    }

    #[test]
    fn missing_storage_history_unwind_preserves_other_keys() {
        let db = setup_db();
        unwind_seeded_storage_history(&db, B256::repeat_byte(0x30), 1);
        assert!(history_rows::<V2HashedStoragesHistory>(&db).is_empty(), "empty table stays empty");

        let expected = vec![
            (storage_history_key(B256::repeat_byte(0x20), u64::MAX), vec![1, 2]),
            (storage_history_key(B256::repeat_byte(0x40), u64::MAX), vec![1, 3]),
        ];
        {
            let tx = db.tx_mut().expect("rw tx");
            for (key, blocks) in &expected {
                tx.put::<V2HashedStoragesHistory>(
                    key.clone(),
                    BlockNumberList::new_pre_sorted(blocks.clone()),
                )
                .expect("seed neighbouring keys");
            }
            tx.commit().expect("commit neighbouring keys");
        }

        // Absent targets before, between, and after existing logical keys exercise
        // the cursor edges without granting permission to edit a neighbouring slot.
        for slot_byte in [0x10, 0x30, 0x50] {
            unwind_seeded_storage_history(&db, B256::repeat_byte(slot_byte), 1);
            assert_eq!(
                history_rows::<V2HashedStoragesHistory>(&db),
                expected,
                "missing slot {slot_byte:#x} must not change another key"
            );
        }
    }
}

#[test]
fn store_creates_history_bitmap() {
    let db = setup_db();

    let addr = B256::from([0xBB; 32]);

    init_state(&db, vec![(addr, Account::default())]);
    for n in 1..=3u8 {
        let block_ref = make_block_ref(n.into(), B256::repeat_byte(n), B256::repeat_byte(n - 1));
        store_block(&db, block_ref, make_nonce_diff(addr, n.into()));
    }

    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccountsHistory>().expect("cursor");
        let shard_key = HashedAccountShardedKey::new(addr, u64::MAX);
        let (_, bitmap) = cur.seek_exact(shard_key).expect("seek").expect("exists");
        let blocks: Vec<u64> = bitmap.iter().collect();
        assert_eq!(blocks, vec![1, 2, 3]);
    }
}

#[test]
fn prune_removes_changesets() {
    let db = setup_db();

    let addr = B256::from([0xCC; 32]);

    let path = Nibbles::from_nibbles_unchecked([0x01]);
    init_state(&db, vec![(addr, Account::default())]);
    for n in 1..=3u8 {
        let mut trie_updates = TrieUpdates::default();
        trie_updates.account_nodes.insert(path, sample_node());
        let diff = BlockStateDiff {
            sorted_trie_updates: trie_updates.into_sorted(),
            ..make_nonce_diff(addr, n.into())
        };
        let block_ref = make_block_ref(n.into(), B256::repeat_byte(n), B256::repeat_byte(n - 1));
        store_block(&db, block_ref, diff);
    }

    // Prune blocks 1-2
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let counts = provider
            .prune_earliest_state(BlockNumHash::new(2, B256::repeat_byte(0x02)))
            .expect("prune");
        assert_eq!(counts.hashed_accounts_written_total, 2);
        OpProofsProviderRw::commit(provider).expect("commit");
    }

    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccountChangeSets>().expect("cursor");
        assert!(
            cur.seek_exact(1u64).expect("seek").is_none(),
            "block 1 changeset should be pruned"
        );
        assert!(
            cur.seek_exact(2u64).expect("seek").is_none(),
            "block 2 changeset should be pruned"
        );
        assert!(cur.seek_exact(3u64).expect("seek").is_some(), "block 3 changeset should remain");
        let mut cur = tx.cursor_read::<V2AccountTrieChangeSets>().expect("cursor");
        let (block, _) = cur.first().expect("first").expect("exists");
        assert_eq!(block, 3, "trie changesets of blocks 1 and 2 should be pruned");
    }

    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
        let (_, acc) = cur.seek_exact(addr).expect("seek").expect("exists");
        assert_eq!(acc.nonce, 3, "current state should be at block 3");
    }
}

/// Initialize database with accounts and set anchor at block 0.
fn init_state(db: &DatabaseEnv, accounts: Vec<(B256, Account)>) {
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    provider.store_hashed_accounts(accounts).expect("init accounts");
    provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
    provider.commit_initial_state().expect("commit init");
    OpProofsInitProvider::commit(provider).expect("commit");
}

/// Store a block diff.
fn store_block(db: &DatabaseEnv, block_ref: BlockWithParent, diff: BlockStateDiff) {
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    provider.store_trie_updates(block_ref, diff).expect("store");
    OpProofsProviderRw::commit(provider).expect("commit");
}

/// Create a diff with one account change.
fn make_nonce_diff(addr: B256, nonce: u64) -> BlockStateDiff {
    let mut post_state = HashedPostState::default();
    post_state.accounts.insert(addr, Some(Account { nonce, ..Default::default() }));
    BlockStateDiff {
        sorted_trie_updates: TrieUpdates::default().into_sorted(),
        sorted_post_state: post_state.into_sorted(),
    }
}

/// Create a diff that sets storage slots of one account.
fn make_storage_diff(addr: B256, slots: &[(B256, u64)]) -> BlockStateDiff {
    let storage =
        HashedStorage::from_iter(slots.iter().map(|&(slot, value)| (slot, U256::from(value))));
    let post_state = HashedPostState::default().with_storages([(addr, storage)]);
    BlockStateDiff { sorted_post_state: post_state.into_sorted(), ..Default::default() }
}

/// Create a diff that touches one account *and* one storage slot — used by
/// shard-overflow tests where both history bitmaps must grow per block.
fn make_account_and_storage_diff(addr: B256, slot: B256, n: u64) -> BlockStateDiff {
    let mut post_state = HashedPostState::default();
    post_state.accounts.insert(addr, Some(Account { nonce: n, ..Default::default() }));
    let mut storage = HashedStorage::default();
    storage.storage.insert(slot, U256::from(n));
    post_state.storages.insert(addr, storage);
    BlockStateDiff {
        sorted_trie_updates: TrieUpdates::default().into_sorted(),
        sorted_post_state: post_state.into_sorted(),
    }
}
#[test]
fn store_trie_updates_out_of_order_rejects() {
    let db = setup_db();
    init_state(&db, vec![]);

    // Store block 1
    let b1 = make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO);
    store_block(&db, b1, BlockStateDiff::default());

    // Try to store block 2 with wrong parent
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let bad_block = make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0xFF));
    let res = provider.store_trie_updates(bad_block, BlockStateDiff::default());
    assert!(matches!(res, Err(OpProofsStorageError::OutOfOrder { .. })));
}

#[test]
fn store_trie_updates_comprehensive() {
    let db = setup_db();

    let addr1 = B256::from([0x11; 32]);
    let addr2 = B256::from([0x22; 32]);
    let slot1 = B256::from([0xA1; 32]);
    let path1 = Nibbles::from_nibbles_unchecked(vec![0, 1, 2, 3]);
    let path2 = Nibbles::from_nibbles_unchecked(vec![4, 5, 6, 7]);
    let removed_path = Nibbles::from_nibbles_unchecked(vec![7, 8, 9]);
    let storage_path1 = Nibbles::from_nibbles_unchecked(vec![1, 2, 3, 4]);

    let acc1_old = Account { nonce: 0, balance: U256::from(50), ..Default::default() };
    let acc1_new = Account { nonce: 1, balance: U256::from(100), ..Default::default() };
    let node1_old = BranchNodeCompact::new(0b1, 0, 0, vec![], Some(B256::repeat_byte(0x01)));
    let node1_new = BranchNodeCompact::default();
    let node2_new = BranchNodeCompact::default();
    let removed_node_old = BranchNodeCompact::new(0b1, 0, 0, vec![], Some(B256::repeat_byte(0x02)));
    let snode1_old = BranchNodeCompact::new(0b1, 0, 0, vec![], Some(B256::repeat_byte(0x03)));
    let snode1_new = BranchNodeCompact::default();
    let val1_old = U256::from(111u64);
    let val1_new = U256::from(1234u64);

    // Initialize state
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_hashed_accounts(vec![(addr1, acc1_old)]).expect("init accounts");
        provider.store_hashed_storages(addr1, vec![(slot1, val1_old)]).expect("init storage");
        provider
            .store_account_branches(vec![
                (path1, node1_old.clone()),
                (removed_path, removed_node_old.clone()),
            ])
            .expect("init account trie");
        provider
            .store_storage_branches(addr1, vec![(storage_path1, snode1_old)])
            .expect("init storage trie");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Build diff
    let mut trie_updates = TrieUpdates::default();
    trie_updates.account_nodes.insert(path1, node1_new.clone());
    trie_updates.account_nodes.insert(path2, node2_new.clone());
    trie_updates.removed_nodes.insert(removed_path);
    let mut stu1 = StorageTrieUpdates::default();
    stu1.storage_nodes.insert(storage_path1, snode1_new.clone());
    trie_updates.storage_tries.insert(addr1, stu1);

    let mut post_state = HashedPostState::default();
    post_state.accounts.insert(addr1, Some(acc1_new));
    post_state.accounts.insert(addr2, None); // deletion of non-existing
    let mut storage1 = HashedStorage::default();
    storage1.storage.insert(slot1, val1_new);
    post_state.storages.insert(addr1, storage1);

    let diff = BlockStateDiff {
        sorted_trie_updates: trie_updates.into_sorted(),
        sorted_post_state: post_state.into_sorted(),
    };

    let block = make_block_ref(42, B256::repeat_byte(0x42), B256::ZERO);
    store_block(&db, block, diff);

    // Verify current state
    let tx = db.tx().expect("ro");

    // Account: addr1 should have new account
    let mut acc_cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
    let (_, acc) = acc_cur.seek_exact(addr1).expect("seek").expect("exists");
    assert_eq!(acc.nonce, acc1_new.nonce);
    assert!(acc_cur.seek_exact(addr2).expect("seek").is_none(), "addr2 was never created");

    // Storage: addr1/slot1 should have new value
    let mut stor_cur = tx.cursor_dup_read::<V2HashedStorages>().expect("cursor");
    let entry = stor_cur.seek_by_key_subkey(addr1, slot1).expect("seek").expect("exists");
    assert_eq!(entry.value, val1_new);

    // Account trie: path1 new, path2 new, removed_path gone
    let mut trie_cur = tx.cursor_read::<V2AccountsTrie>().expect("cursor");
    let (_, n) = trie_cur.seek_exact(StoredNibbles(path1)).expect("seek").expect("exists");
    assert_eq!(n, node1_new);
    let (_, n2) = trie_cur.seek_exact(StoredNibbles(path2)).expect("seek").expect("exists");
    assert_eq!(n2, node2_new);
    assert!(
        trie_cur.seek_exact(StoredNibbles(removed_path)).expect("seek").is_none(),
        "removed path should be gone"
    );

    // Storage trie: addr1/storage_path1 should have new node
    let mut strie_cur = tx.cursor_dup_read::<V2StoragesTrie>().expect("cursor");
    let e = strie_cur
        .seek_by_key_subkey(addr1, StoredNibblesSubKey(storage_path1))
        .expect("seek")
        .expect("exists");
    assert_eq!(e.node, snode1_new);

    // Verify account changeset has old values
    let mut cs_cur = tx.cursor_read::<V2HashedAccountChangeSets>().expect("cursor");
    let mut entries = Vec::new();
    let mut walker = cs_cur.walk(Some(42u64)).expect("walk");
    while let Some(Ok((bn, entry))) = walker.next() {
        if bn != 42 {
            break;
        }
        entries.push(entry);
    }
    assert!(entries.iter().any(|e| e.hashed_address == addr1 && e.info == Some(acc1_old)));

    // Verify account trie changeset has old values
    let mut tcs_cur = tx.cursor_read::<V2AccountTrieChangeSets>().expect("cursor");
    let mut tentries = Vec::new();
    let mut walker = tcs_cur.walk(Some(42u64)).expect("walk");
    while let Some(Ok((bn, entry))) = walker.next() {
        if bn != 42 {
            break;
        }
        tentries.push(entry);
    }
    assert!(tentries.iter().any(|e| e.nibbles.0 == path1 && e.node == Some(node1_old.clone())));
    assert!(
        tentries
            .iter()
            .any(|e| e.nibbles.0 == removed_path && e.node == Some(removed_node_old.clone()))
    );
    assert!(tentries.iter().any(|e| e.nibbles.0 == path2 && e.node.is_none()));

    // Verify V2ProofWindow latest
    let mut pw_cur = tx.cursor_read::<V2ProofWindow>().expect("cursor");
    let (_, val) = pw_cur.seek_exact(ProofWindowKey::LatestBlock).expect("seek").expect("exists");
    assert_eq!(val.number(), 42);
}

#[test]
fn store_trie_updates_multiple_blocks() {
    let db = setup_db();
    let addr = B256::from([0x21; 32]);
    init_state(&db, vec![(addr, Account::default())]);

    let b1 = make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO);
    store_block(&db, b1, make_nonce_diff(addr, 10));

    let b2 = make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01));
    store_block(&db, b2, make_nonce_diff(addr, 20));

    // Current state should have latest nonce
    let tx = db.tx().expect("ro");
    let mut cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
    let (_, acc) = cur.seek_exact(addr).expect("seek").expect("exists");
    assert_eq!(acc.nonce, 20);

    // Changeset at block 1 should have old nonce (0)
    let mut cs = tx.cursor_read::<V2HashedAccountChangeSets>().expect("cursor");
    let (_, entry) = cs.seek_exact(1u64).expect("seek").expect("exists");
    assert_eq!(entry.info.unwrap().nonce, 0);

    // Changeset at block 2 should have old nonce (10)
    let (_, entry2) = cs.seek_exact(2u64).expect("seek").expect("exists");
    assert_eq!(entry2.info.unwrap().nonce, 10);
}

#[test]
fn store_trie_updates_deleted_storage_trie() {
    let db = setup_db();

    let addr = B256::from([0xAB; 32]);
    let st_path = Nibbles::from_nibbles_unchecked([0x01, 0x02, 0x03]);
    let node = sample_node();

    // Initialize with a storage trie node
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_storage_branches(addr, vec![(st_path, node.clone())]).expect("init");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Store block that removes the storage trie node
    let mut trie_updates = TrieUpdates::default();
    let mut st_updates = StorageTrieUpdates::default();
    st_updates.removed_nodes.insert(st_path);
    trie_updates.storage_tries.insert(addr, st_updates);
    let diff =
        BlockStateDiff { sorted_trie_updates: trie_updates.into_sorted(), ..Default::default() };
    let block = make_block_ref(8, B256::repeat_byte(0x08), B256::ZERO);
    store_block(&db, block, diff);

    let tx = db.tx().expect("ro");
    let mut cur = tx.cursor_dup_read::<V2StoragesTrie>().expect("cursor");
    let result = cur
        .seek_by_key_subkey(addr, StoredNibblesSubKey(st_path))
        .expect("seek")
        .filter(|e| e.nibbles.0 == st_path);
    assert!(result.is_none(), "node should be removed from current state");

    let mut cs = tx.cursor_read::<V2StorageTrieChangeSets>().expect("cursor");
    let start = BlockNumberHashedAddress((8, B256::ZERO));
    let (_, entry) = cs.seek(start).expect("seek").expect("exists");
    assert_eq!(entry.node, Some(node), "changeset should have old node");
}

#[test]
fn store_trie_updates_deleted_storage() {
    let db = setup_db();

    let addr = B256::from([0x55; 32]);
    let s1 = B256::from([0x01; 32]);
    let s2 = B256::from([0x02; 32]);
    let v1 = U256::from(111u64);
    let v2 = U256::from(222u64);

    // Seed prior storage
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_hashed_storages(addr, vec![(s1, v1), (s2, v2)]).expect("seed");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Delete both storage slots.
    let diff = make_storage_diff(addr, &[(s1, 0), (s2, 0)]);
    let block = make_block_ref(42, B256::repeat_byte(0x42), B256::ZERO);
    store_block(&db, block, diff);

    let tx = db.tx().expect("ro");
    let mut cur = tx.cursor_dup_read::<V2HashedStorages>().expect("cursor");
    assert!(
        cur.seek_exact(addr).expect("seek").is_none(),
        "wiped storage should have no entries in current state"
    );

    let mut cs = tx.cursor_read::<V2HashedStorageChangeSets>().expect("cursor");
    let start = BlockNumberHashedAddress((42, addr));
    let mut old_values = Vec::new();
    let mut walker = cs.walk(Some(start)).expect("walk");
    while let Some(Ok((key, entry))) = walker.next() {
        if key.0.0 != 42 || key.0.1 != addr {
            break;
        }
        old_values.push((entry.key, entry.value));
    }
    assert!(old_values.iter().any(|(k, v)| *k == s1 && *v == v1));
    assert!(old_values.iter().any(|(k, v)| *k == s2 && *v == v2));
}
#[test]
fn test_proof_window() {
    let db = setup_db();

    // Empty store: both endpoints are None.
    {
        let provider = MdbxProofsProvider::new(db.tx().expect("ro"));
        assert!(matches!(provider.get_earliest_block(), Err(OpProofsStorageError::NoBlocksFound)));
        assert!(matches!(provider.get_latest_block(), Err(OpProofsStorageError::NoBlocksFound)));
    }

    // Bootstrap via the init flow: commit_initial_state sets both earliest and latest.
    let anchor_hash = B256::repeat_byte(0x42);
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider
            .set_initial_state_anchor(BlockNumHash { number: 42, hash: anchor_hash })
            .expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    {
        let provider = MdbxProofsProvider::new(db.tx().expect("ro"));
        assert_eq!(provider.get_earliest_block().expect("get"), NumHash::new(42, anchor_hash));
        assert_eq!(provider.get_latest_block().expect("get"), NumHash::new(42, anchor_hash));
    }
}

#[test]
fn test_prune_earliest_state_no_op() {
    let db = setup_db();
    init_state(&db, vec![]);

    // Attempt to prune with a block that is not newer than earliest
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let result = provider.prune_earliest_state(BlockNumHash::new(0, B256::ZERO));
    assert!(
        matches!(result, Err(OpProofsStorageError::PruneBeyondEarliest { .. })),
        "expected PruneBeyondEarliest, got {result:?}"
    );
}

#[test]
fn test_prune_earliest_state_uninitialized_guard() {
    let db = setup_db();
    // Don't initialize — pruning uninitialized store returns NoBlocksFound.

    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let result = provider.prune_earliest_state(BlockNumHash::new(5, B256::repeat_byte(0x05)));
    assert!(
        matches!(result, Err(OpProofsStorageError::NoBlocksFound)),
        "expected NoBlocksFound, got {result:?}"
    );
}

#[test]
fn prune_removes_every_trie_node_a_block_changed() {
    let db = setup_db();
    init_state(&db, vec![]);
    let addr = B256::repeat_byte(0xEE);
    let paths = [1, 2].map(|nibble| Nibbles::from_nibbles_unchecked([nibble]));

    for number in 1..=2u8 {
        let mut trie_updates = TrieUpdates::default();
        let storage = trie_updates.storage_tries.entry(addr).or_default();
        for path in paths {
            trie_updates.account_nodes.insert(path, sample_node());
            storage.storage_nodes.insert(path, sample_node());
        }
        let parent = if number == 1 { B256::ZERO } else { B256::repeat_byte(number - 1) };
        let diff = BlockStateDiff {
            sorted_trie_updates: trie_updates.into_sorted(),
            ..Default::default()
        };
        store_block(&db, make_block_ref(number.into(), B256::repeat_byte(number), parent), diff);
    }

    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let counts = provider
        .prune_earliest_state(BlockNumHash::new(1, B256::repeat_byte(1)))
        .expect("prune block 1");
    OpProofsProviderRw::commit(provider).expect("commit");
    assert_eq!(counts.account_trie_updates_written_total, 2);
    assert_eq!(counts.storage_trie_updates_written_total, 2);

    // Only block 2 is left in the history of every node.
    let tx = db.tx().expect("ro");
    let mut accounts = tx.cursor_read::<V2AccountsTrieHistory>().expect("cursor");
    let mut storages = tx.cursor_read::<V2StoragesTrieHistory>().expect("cursor");
    let accounts = accounts.walk(None).expect("walk").map(|row| row.expect("row").1);
    let storages = storages.walk(None).expect("walk").map(|row| row.expect("row").1);
    let blocks: Vec<Vec<u64>> =
        accounts.chain(storages).map(|list| list.iter().collect()).collect();
    assert_eq!(blocks, vec![vec![2]; 4]);
}

#[test]
fn replace_updates_prunes_and_adds_new_chain() {
    let db = setup_db();
    let addr = B256::from([0xAB; 32]);
    init_state(&db, vec![(addr, Account::default())]);

    // Build initial chain: 1 -> 2 -> 3
    let b1 = make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO);
    let b2 = make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01));
    let b3 = make_block_ref(3, B256::repeat_byte(0x03), B256::repeat_byte(0x02));

    store_block(&db, b1, make_nonce_diff(addr, 10));
    store_block(&db, b2, make_nonce_diff(addr, 20));
    store_block(&db, b3, make_nonce_diff(addr, 30));

    // Sanity: current state has nonce 30
    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
        let (_, acc) = cur.seek_exact(addr).expect("seek").expect("exists");
        assert_eq!(acc.nonce, 30);
    }

    // Reorg at block 2: 3' reuses block number 3, so its old history entry must be unwound first.
    let b3p = make_block_ref(3, B256::repeat_byte(0xA3), B256::repeat_byte(0x02));
    let b4p = make_block_ref(4, B256::repeat_byte(0xA4), B256::repeat_byte(0xA3));

    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider
            .replace_updates(
                BlockNumHash::new(2, B256::repeat_byte(0x02)),
                vec![(b3p, make_nonce_diff(addr, 300)), (b4p, make_nonce_diff(addr, 400))],
            )
            .expect("replace");
        OpProofsProviderRw::commit(provider).expect("commit");
    }

    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
        let (_, acc) = cur.seek_exact(addr).expect("seek").expect("exists");
        assert_eq!(acc.nonce, 400);
    }

    {
        let tx = db.tx().expect("ro");
        let mut cs = tx.cursor_read::<V2HashedAccountChangeSets>().expect("cursor");
        assert!(cs.seek_exact(1u64).expect("seek").is_some(), "block 1 changeset");
        assert!(cs.seek_exact(2u64).expect("seek").is_some(), "block 2 changeset");
        assert!(cs.seek_exact(3u64).expect("seek").is_some(), "block 3' changeset");
        assert!(cs.seek_exact(4u64).expect("seek").is_some(), "block 4' changeset");
    }
}

/// `replace_updates` accepts only a common block above `earliest` and at most `latest`.
#[test]
fn replace_updates_rejects_base_outside_window() {
    let db = setup_db();
    init_state(&db, vec![]);
    for n in 1..=3u8 {
        let block_ref = make_block_ref(n.into(), B256::repeat_byte(n), B256::repeat_byte(n - 1));
        store_block(&db, block_ref, BlockStateDiff::default());
    }

    // The window is [2, 3]: below, at and above it.
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    provider
        .prune_earliest_state(BlockNumHash::new(2, B256::repeat_byte(0x02)))
        .expect("prune to block 2");
    for number in [1u8, 2, 5] {
        let base = BlockNumHash::new(number.into(), B256::repeat_byte(number));
        let res = provider.replace_updates(base, vec![]);
        assert!(
            matches!(res, Err(OpProofsStorageError::ReorgBaseOutOfWindow { .. })),
            "expected ReorgBaseOutOfWindow at block {number}, got {res:?}"
        );
    }
}
#[test]
fn test_unwind_history_to_earliest() {
    let db = setup_db();
    let addr = B256::from([0xBB; 32]);

    // Initialize and set earliest at block 1
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_hashed_accounts(vec![(addr, Account::default())]).expect("init");
        provider
            .set_initial_state_anchor(BlockNumHash::new(1, B256::repeat_byte(0x01)))
            .expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Store blocks 2, 3
    let b2 = make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01));
    let b3 = make_block_ref(3, B256::repeat_byte(0x03), B256::repeat_byte(0x02));
    store_block(&db, b2, make_nonce_diff(addr, 2));
    store_block(&db, b3, make_nonce_diff(addr, 3));

    // Try to unwind to block 1 (= earliest) — should error
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let unwind_to =
        BlockWithParent::new(B256::repeat_byte(0x01), NumHash::new(1, B256::repeat_byte(0x01)));
    let res = provider.unwind_history(unwind_to);
    assert!(
        matches!(res, Err(OpProofsStorageError::UnwindBeyondEarliest { .. })),
        "should error when unwinding to earliest"
    );
}

#[test]
fn test_unwind_history_empty_chain() {
    let db = setup_db();

    // No blocks stored — uninitialized proof window returns NoBlocksFound.
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let unwind_to = BlockWithParent::new(B256::ZERO, NumHash::new(0, B256::ZERO));
    let result = provider.unwind_history(unwind_to);
    assert!(
        matches!(result, Err(OpProofsStorageError::NoBlocksFound)),
        "expected NoBlocksFound, got {result:?}"
    );
}

#[test]
fn test_unwind_history_beyond_latest() {
    let db = setup_db();
    let addr = B256::from([0xEE; 32]);
    init_state(&db, vec![(addr, Account::default())]);

    // Store blocks 1, 2, 3
    let b1 = make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO);
    let b2 = make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01));
    let b3 = make_block_ref(3, B256::repeat_byte(0x03), B256::repeat_byte(0x02));
    store_block(&db, b1, make_nonce_diff(addr, 10));
    store_block(&db, b2, make_nonce_diff(addr, 20));
    store_block(&db, b3, make_nonce_diff(addr, 30));

    // Unwind to block 5 (beyond latest) — should be no-op
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let b5 = make_block_ref(5, B256::repeat_byte(0x05), B256::repeat_byte(0x04));
        provider.unwind_history(b5).expect("unwind");
        OpProofsProviderRw::commit(provider).expect("commit");
    }

    // All blocks should remain
    let tx = db.tx().expect("ro");
    let mut cur = tx.cursor_read::<V2HashedAccounts>().expect("cursor");
    let (_, acc) = cur.seek_exact(addr).expect("seek").expect("exists");
    assert_eq!(acc.nonce, 30, "state should be unchanged");

    let mut pw_cur = tx.cursor_read::<V2ProofWindow>().expect("cursor");
    let (_, val) = pw_cur.seek_exact(ProofWindowKey::LatestBlock).expect("seek").expect("exists");
    assert_eq!(val.number(), 3, "latest should be unchanged");
}

/// Helper: collect all (slot, value) pairs for an address from `V2HashedStorages`.
fn collect_hashed_storage_slots(db: &DatabaseEnv, addr: B256) -> Vec<(B256, U256)> {
    let tx = db.tx().expect("ro");
    let mut cur = tx.cursor_dup_read::<V2HashedStorages>().expect("cursor");
    let mut entries = Vec::new();
    if let Some(entry) = cur.seek_by_key_subkey(addr, B256::ZERO).expect("seek") {
        entries.push((entry.key, entry.value));
        while let Some(entry) = cur.next_dup_val().expect("next") {
            entries.push((entry.key, entry.value));
        }
    }
    entries
}

/// Regression: multiple slots for the same address should each appear exactly
/// once after updates across blocks.
#[test]
fn hashed_storages_no_duplicates_multiple_slots() {
    let db = setup_db();

    let addr = B256::from([0xCC; 32]);
    let slot_a = B256::from([0x01; 32]);
    let slot_b = B256::from([0x02; 32]);
    let slot_c = B256::from([0x03; 32]);

    // Initialize with 2 slots
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider
            .store_hashed_storages(
                addr,
                vec![(slot_a, U256::from(10u64)), (slot_b, U256::from(20u64))],
            )
            .expect("seed");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    assert_eq!(collect_hashed_storage_slots(&db, addr).len(), 2, "initial: 2 entries");

    // Block 1: update slot_a, add slot_c
    let diff = make_storage_diff(addr, &[(slot_a, 11), (slot_c, 30)]);
    store_block(&db, make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO), diff);

    // Should be 3 entries: slot_a (updated), slot_b (untouched), slot_c (new)
    assert_eq!(collect_hashed_storage_slots(&db, addr).len(), 3, "block 1: exactly 3 entries");

    // Block 2: update all 3 slots
    let diff = make_storage_diff(addr, &[(slot_a, 12), (slot_b, 22), (slot_c, 32)]);
    store_block(&db, make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01)), diff);

    assert_eq!(collect_hashed_storage_slots(&db, addr).len(), 3, "block 2: exactly 3, no dupes");

    // Block 3: delete slot_b (set to zero)
    let diff = make_storage_diff(addr, &[(slot_b, 0)]);
    store_block(&db, make_block_ref(3, B256::repeat_byte(0x03), B256::repeat_byte(0x02)), diff);

    // 2 entries: slot_a and slot_c remain, slot_b deleted
    let slots = collect_hashed_storage_slots(&db, addr);
    assert_eq!(slots.len(), 2, "block 3: slot_b deleted, 2 remain");
    assert!(slots.iter().all(|(k, _)| *k != slot_b), "slot_b should be gone");
}

/// Regression: deleting one slot while adding another must not leave duplicate entries.
#[test]
fn hashed_storages_delete_then_add_no_duplicates() {
    let db = setup_db();

    let addr = B256::from([0xEE; 32]);
    let old_slot = B256::from([0x01; 32]);
    let new_slot = B256::from([0x02; 32]);

    // Initialize with old_slot
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_hashed_storages(addr, vec![(old_slot, U256::from(999u64))]).expect("seed");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    assert_eq!(collect_hashed_storage_slots(&db, addr).len(), 1);

    // Block 1: delete old_slot and write new_slot.
    let diff = make_storage_diff(addr, &[(old_slot, 0), (new_slot, 42)]);
    store_block(&db, make_block_ref(1, B256::repeat_byte(0x01), B256::ZERO), diff);

    let slots = collect_hashed_storage_slots(&db, addr);
    assert_eq!(slots.len(), 1, "after delete+add: exactly 1 entry");
    assert_eq!(slots[0], (new_slot, U256::from(42u64)));

    // Block 2: update new_slot.
    let diff = make_storage_diff(addr, &[(new_slot, 84)]);
    store_block(&db, make_block_ref(2, B256::repeat_byte(0x02), B256::repeat_byte(0x01)), diff);

    let slots = collect_hashed_storage_slots(&db, addr);
    assert_eq!(slots.len(), 1, "after update: exactly 1 entry");
    assert_eq!(slots[0], (new_slot, U256::from(84u64)));
}

/// Replacement blocks that change the same slot share one collector and must leave one entry.
#[test]
fn replace_updates_leaves_one_entry_per_slot() {
    let db = setup_db();

    let addr = B256::from([0xBB; 32]);
    let slot = B256::from([0xAA; 32]);

    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.store_hashed_storages(addr, vec![(slot, U256::from(1u64))]).expect("seed");
        provider.set_initial_state_anchor(BlockNumHash::new(0, B256::ZERO)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    let block = |n: u8| {
        let block_ref = make_block_ref(n.into(), B256::repeat_byte(n), B256::repeat_byte(n - 1));
        (block_ref, make_storage_diff(addr, &[(slot, u64::from(n) * 100)]))
    };

    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let (block_ref, diff) = block(1);
        provider.store_trie_updates(block_ref, diff).expect("store block 1");
        provider.replace_updates(block_ref.block, vec![block(2), block(3)]).expect("replace");
        OpProofsProviderRw::commit(provider).expect("commit");
    }

    let slots = collect_hashed_storage_slots(&db, addr);
    assert_eq!(slots, vec![(slot, U256::from(300u64))]);
}
#[test]
fn prepend_block_basic_advances_earliest_and_writes_changeset() {
    let db = setup_db();

    let addr = B256::from([0xDD; 32]);
    let block5_hash = B256::repeat_byte(0x05);
    let block4_hash = B256::repeat_byte(0x04);
    let before_account = Account { nonce: 10, ..Default::default() };

    // Init the proof window at (5, block5_hash) — earliest == latest == 5.
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.set_initial_state_anchor(BlockNumHash::new(5, block5_hash)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Prepend block 5 with addr's before-account = state at end of block 4.
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let mut post_state = HashedPostState::default();
        post_state.accounts.insert(addr, Some(before_account));
        let diff = BlockStateDiff {
            sorted_trie_updates: TrieUpdates::default().into_sorted(),
            sorted_post_state: post_state.into_sorted(),
        };
        let block_ref = make_block_ref(5, block5_hash, block4_hash);
        provider.prepend_block(block_ref, diff).expect("prepend");
        OpProofsBackfillProvider::commit(provider).expect("commit");
    }

    // earliest advanced to (4, block4_hash).
    {
        let provider = MdbxProofsProvider::new(db.tx().expect("ro"));
        assert_eq!(provider.get_earliest_block().expect("get"), NumHash::new(4, block4_hash));
    }

    // Changeset entry for block 5 carries the supplied before-value.
    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_dup_read::<V2HashedAccountChangeSets>().expect("cursor");
        let entry = cur.seek_by_key_subkey(5u64, addr).expect("seek").expect("exists");
        assert_eq!(entry.hashed_address, addr);
        assert_eq!(entry.info.unwrap().nonce, 10);
    }

    // History bitmap created with sentinel shard holding [5].
    {
        let tx = db.tx().expect("ro");
        let mut cur = tx.cursor_read::<V2HashedAccountsHistory>().expect("cursor");
        let shard_key = HashedAccountShardedKey::new(addr, u64::MAX);
        let (_, bitmap) = cur.seek_exact(shard_key).expect("seek").expect("exists");
        assert_eq!(bitmap.iter().collect::<Vec<_>>(), vec![5]);
    }
}

#[test]
fn prepend_block_hash_mismatch_rejects() {
    let db = setup_db();

    let block5_hash = B256::repeat_byte(0x05);
    let wrong_hash = B256::repeat_byte(0xFF);

    // Init the proof window at (5, block5_hash).
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider.set_initial_state_anchor(BlockNumHash::new(5, block5_hash)).expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Attempt to prepend with a non-matching hash → PrependOutOfOrder.
    let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
    let block_ref = make_block_ref(5, wrong_hash, B256::repeat_byte(0x04));
    let res = provider.prepend_block(block_ref, BlockStateDiff::default());
    assert!(
        matches!(res, Err(OpProofsStorageError::PrependOutOfOrder { .. })),
        "expected PrependOutOfOrder, got {res:?}"
    );
}

/// End-to-end backfill of `NUM_OF_INDICES_IN_SHARD + 1` blocks through the
/// real `prepend_block` machinery, verifying the history-shard overflow path.
///
/// The first 2000 prepends fill the sentinel shard exactly to capacity; the
/// 2001st must spawn a fresh singleton at the new block's key and leave the
/// full sentinel untouched. Each block's diff touches both an account and a
/// storage slot so both history bitmaps grow together.
#[test]
fn prepend_block_overflows_history_shard_after_filling_sentinel() {
    let db = setup_db();
    let addr = B256::from([0xCD; 32]);
    let slot = B256::from([0x55; 32]);

    // Deterministic block hashes: encode block number as a 32-byte big-endian value.
    let hash = |n: u64| B256::from(U256::from(n));

    const ANCHOR_BLOCK: u64 = 4000;
    // 2000 prepends move earliest from 4000 down to 2000 (prepending 4000..=2001).
    let last_filled_block = ANCHOR_BLOCK + 1 - NUM_OF_INDICES_IN_SHARD as u64; // 2001
    let overflow_block = last_filled_block - 1; // 2000

    // Init proof window at (4000, hash(4000)). `prepend_block` doesn't read
    // current-state tables, so seeding `addr`/`slot` there isn't necessary.
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        provider
            .set_initial_state_anchor(BlockNumHash::new(ANCHOR_BLOCK, hash(ANCHOR_BLOCK)))
            .expect("anchor");
        provider.commit_initial_state().expect("commit init");
        OpProofsInitProvider::commit(provider).expect("commit");
    }

    // Backfill descending: each block writes a diff touching `addr` and
    // `(addr, slot)`, growing both history bitmaps in lock-step.
    for block_num in (last_filled_block..=ANCHOR_BLOCK).rev() {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let block_ref = make_block_ref(block_num, hash(block_num), hash(block_num - 1));
        let diff = make_account_and_storage_diff(addr, slot, block_num);
        provider.prepend_block(block_ref, diff).expect("prepend");
        OpProofsBackfillProvider::commit(provider).expect("commit");
    }

    // After NUM_OF_INDICES_IN_SHARD prepends both history sentinels hold the
    // full range in a single row each — no overflow yet.
    let expected_filled: Vec<u64> = (last_filled_block..=ANCHOR_BLOCK).collect();
    {
        let tx = db.tx().expect("ro");
        let mut acc_cur = tx.cursor_read::<V2HashedAccountsHistory>().expect("acc cur");
        let (key, list) = acc_cur
            .seek(HashedAccountShardedKey::new(addr, 0))
            .expect("seek acc")
            .expect("acc sentinel exists");
        assert_eq!(key, HashedAccountShardedKey::new(addr, u64::MAX));
        assert_eq!(list.iter().collect::<Vec<_>>(), expected_filled);
        assert!(acc_cur.next().expect("next").is_none(), "single acc shard before overflow");

        let mut stor_cur = tx.cursor_read::<V2HashedStoragesHistory>().expect("stor cur");
        let stor_seek =
            HashedStorageShardedKey { hashed_address: addr, sharded_key: ShardedKey::new(slot, 0) };
        let (key, list) = stor_cur.seek(stor_seek).expect("seek stor").expect("stor sentinel");
        assert_eq!(
            key,
            HashedStorageShardedKey {
                hashed_address: addr,
                sharded_key: ShardedKey::new(slot, u64::MAX),
            }
        );
        assert_eq!(list.iter().collect::<Vec<_>>(), expected_filled);
        assert!(stor_cur.next().expect("next").is_none(), "single stor shard before overflow");
    }

    // One more prepend pushes past `NUM_OF_INDICES_IN_SHARD` — the sentinel is
    // full, so this must spawn a fresh singleton rather than rewrite it.
    {
        let provider = MdbxProofsProvider::new(db.tx_mut().expect("rw"));
        let block_ref =
            make_block_ref(overflow_block, hash(overflow_block), hash(overflow_block - 1));
        let diff = make_account_and_storage_diff(addr, slot, overflow_block);
        provider.prepend_block(block_ref, diff).expect("prepend overflow");
        OpProofsBackfillProvider::commit(provider).expect("commit");
    }

    // Two shards in each history table now: singleton at the new block, plus
    // the untouched sentinel still holding `NUM_OF_INDICES_IN_SHARD` entries.
    {
        let tx = db.tx().expect("ro");
        let mut acc_cur = tx.cursor_read::<V2HashedAccountsHistory>().expect("acc cur");
        let (singleton_key, singleton) = acc_cur
            .seek(HashedAccountShardedKey::new(addr, 0))
            .expect("seek acc lo")
            .expect("acc singleton exists");
        assert_eq!(singleton_key, HashedAccountShardedKey::new(addr, overflow_block));
        assert_eq!(singleton.iter().collect::<Vec<_>>(), vec![overflow_block]);

        let (sentinel_key, sentinel) =
            acc_cur.next().expect("acc next").expect("acc sentinel exists");
        assert_eq!(sentinel_key, HashedAccountShardedKey::new(addr, u64::MAX));
        assert_eq!(sentinel.iter().collect::<Vec<_>>(), expected_filled);

        assert!(acc_cur.next().expect("acc next2").is_none(), "exactly two acc shards");

        let mut stor_cur = tx.cursor_read::<V2HashedStoragesHistory>().expect("stor cur");
        let stor_seek =
            HashedStorageShardedKey { hashed_address: addr, sharded_key: ShardedKey::new(slot, 0) };
        let (singleton_key, singleton) =
            stor_cur.seek(stor_seek).expect("seek stor lo").expect("stor singleton exists");
        assert_eq!(
            singleton_key,
            HashedStorageShardedKey {
                hashed_address: addr,
                sharded_key: ShardedKey::new(slot, overflow_block),
            }
        );
        assert_eq!(singleton.iter().collect::<Vec<_>>(), vec![overflow_block]);

        let (sentinel_key, sentinel) =
            stor_cur.next().expect("stor next").expect("stor sentinel exists");
        assert_eq!(
            sentinel_key,
            HashedStorageShardedKey {
                hashed_address: addr,
                sharded_key: ShardedKey::new(slot, u64::MAX),
            }
        );
        assert_eq!(sentinel.iter().collect::<Vec<_>>(), expected_filled);

        assert!(stor_cur.next().expect("stor next2").is_none(), "exactly two stor shards");
    }
}

/// Creates every [`LEGACY_V1_TABLES`] entry in the proofs database at `path` with the flags
/// older releases used, inserting one entry into `populated` if given.
fn create_legacy_tables(path: &Path, populated: Option<&str>) {
    const DUP_SORT_TABLES: &[&str] = &[
        "AccountTrieHistory",
        "StorageTrieHistory",
        "HashedAccountHistory",
        "HashedStorageHistory",
    ];

    let env = init_db_for::<_, models::Tables>(path, DatabaseArguments::default()).unwrap();
    let tx = env.begin_rw_txn().unwrap();
    for &table in LEGACY_V1_TABLES {
        let flags = if DUP_SORT_TABLES.contains(&table) {
            mdbx::DatabaseFlags::DUP_SORT
        } else {
            mdbx::DatabaseFlags::default()
        };
        let db = tx.create_db(Some(table), flags).unwrap();
        if populated == Some(table) {
            tx.put(db.dbi(), [0u8], [1u8], Default::default()).unwrap();
        }
    }
    tx.commit().unwrap();
}

fn table_exists(storage: &MdbxProofsStorage, table: &str) -> bool {
    storage.env.begin_ro_txn().unwrap().open_db(Some(table)).is_ok()
}

#[test]
fn test_new_preserves_empty_legacy_v1_tables() {
    let dir = TempDir::new().unwrap();
    create_legacy_tables(dir.path(), None);

    let storage = MdbxProofsStorage::new(dir.path()).unwrap();

    for table in LEGACY_V1_TABLES {
        assert!(table_exists(&storage, table), "{table} was dropped");
    }
    assert_eq!(LegacyV1Usage::read(&storage.env).unwrap(), LegacyV1Usage::default());
    assert!(!storage.holds_only_legacy_v1_data().unwrap());
}

#[test]
fn test_legacy_v1_usage_without_legacy_tables() {
    let dir = TempDir::new().unwrap();
    let storage = MdbxProofsStorage::new(dir.path()).unwrap();

    assert_eq!(LegacyV1Usage::read(&storage.env).unwrap(), LegacyV1Usage::default());
}

#[test]
fn test_new_preserves_populated_legacy_v1_tables_without_v2_data() {
    for &populated in LEGACY_V1_TABLES {
        let dir = TempDir::new().unwrap();
        create_legacy_tables(dir.path(), Some(populated));

        for _ in 0..2 {
            let storage = MdbxProofsStorage::new(dir.path()).unwrap();
            let tx = storage.env.begin_ro_txn().unwrap();
            for &name in LEGACY_V1_TABLES {
                let table = tx.open_db(Some(name)).unwrap();
                assert_eq!(
                    tx.db_stat(table.dbi()).unwrap().entries(),
                    usize::from(name == populated)
                );
            }
            drop(tx);
            let usage = LegacyV1Usage::read(&storage.env).unwrap();
            assert_eq!(usage.entries, 1);
            assert!(usage.size_bytes > 0, "{populated} reported no pages");
            assert!(!usage.has_v2_data);
            assert!(storage.holds_only_legacy_v1_data().unwrap());
            let provider = storage.provider_ro().unwrap();
            assert_eq!(provider.tx.entries::<V2ProofWindow>().unwrap(), 0);
            assert!(matches!(
                provider.get_earliest_block(),
                Err(OpProofsStorageError::NoBlocksFound)
            ));
        }
    }
}

#[test_case::test_case(false; "initialization in progress")]
#[test_case::test_case(true; "initialization completed")]
fn test_new_preserves_populated_legacy_v1_tables_with_v2_data(completed: bool) {
    for &populated in LEGACY_V1_TABLES {
        let dir = TempDir::new().unwrap();
        create_legacy_tables(dir.path(), Some(populated));
        let anchor = BlockNumHash::new(42, B256::repeat_byte(0x42));
        let address = B256::repeat_byte(0xAA);
        let account = sample_account();
        {
            // Initialize v2 alongside stale v1 data.
            let storage = MdbxProofsStorage::new(dir.path()).unwrap();
            let provider = storage.initialization_provider().unwrap();
            provider.set_initial_state_anchor(anchor).unwrap();
            provider.store_hashed_accounts(vec![(address, account)]).unwrap();
            if completed {
                provider.commit_initial_state().unwrap();
            }
            OpProofsInitProvider::commit(provider).unwrap();
        }

        // Repeated opens must keep both the v2 state and the unused v1 data.
        for _ in 0..2 {
            let storage = MdbxProofsStorage::new(dir.path()).unwrap();
            let usage = LegacyV1Usage::read(&storage.env).unwrap();
            assert_eq!(usage.entries, 1);
            assert!(usage.size_bytes > 0, "{populated} reported no pages");
            assert!(usage.has_v2_data);
            assert!(!storage.holds_only_legacy_v1_data().unwrap());
            for &table in LEGACY_V1_TABLES {
                assert!(table_exists(&storage, table), "{table} was dropped");
            }

            let provider = storage.provider_ro().unwrap();
            assert_eq!(
                provider.get_block_number_hash_inner(ProofWindowKey::InitialStateAnchor).unwrap(),
                anchor
            );
            assert_eq!(provider.tx.get::<V2HashedAccounts>(address).unwrap(), Some(account));
            if completed {
                assert_eq!(provider.get_earliest_block().unwrap(), anchor);
                assert_eq!(provider.get_latest_block().unwrap(), anchor);
            } else {
                assert!(matches!(
                    provider.get_earliest_block(),
                    Err(OpProofsStorageError::NoBlocksFound)
                ));
            }
        }
    }
}
