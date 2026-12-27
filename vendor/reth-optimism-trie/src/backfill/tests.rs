//! Integration tests for [`BackfillJob`].

use super::{BackfillError, BackfillJob};
use crate::{
    BlockStateDiff, OpProofsStorageError, OpProofsStore,
    api::{OpProofsProviderRO, OpProofsProviderRw},
    proof::DatabaseStateRoot,
    test_utils::{
        build_chain_and_initialize_storage, build_chain_with_storage_writes_and_initialize_storage,
        build_transfer_block, chain_spec_with_address, commit_block_to_database, create_storage,
        deterministic_keypair, execute_block, initialize_storage_at, public_key_to_address,
    },
};
use alloy_consensus::BlockHeader;
use alloy_eips::{NumHash, eip1898::BlockWithParent};
use alloy_primitives::{Address, B256};
use reth_db_common::init::init_genesis;
use reth_provider::{
    DatabaseProviderFactory, HashedPostStateProvider, LatestStateProviderRef, StateRootProvider,
    test_utils::create_test_provider_factory_with_chain_spec,
};
use reth_trie::{HashedPostState, StateRoot};
#[test]
fn run_is_noop_when_target_at_or_above_earliest() {
    // Build a chain of 3 blocks; storage initialized at block 3 (earliest = 3).
    let (provider_factory, storage, latest_num, latest_hash) =
        build_chain_and_initialize_storage(3);

    // target == earliest: no-op.
    {
        let provider = provider_factory.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage.clone()).run(latest_num).unwrap();
        let ro = storage.provider_ro().unwrap();
        assert_eq!(ro.get_earliest_block().unwrap(), NumHash::new(latest_num, latest_hash));
    }

    // target > earliest: also no-op.
    {
        let provider = provider_factory.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage.clone()).run(latest_num + 100).unwrap();
        let ro = storage.provider_ro().unwrap();
        assert_eq!(ro.get_earliest_block().unwrap(), NumHash::new(latest_num, latest_hash));
    }
}

#[test]
fn run_errors_when_storage_uninitialized() {
    let key_pair = deterministic_keypair();
    let chain_spec = chain_spec_with_address(public_key_to_address(key_pair.public_key()));
    let provider_factory = create_test_provider_factory_with_chain_spec(chain_spec);
    init_genesis(&provider_factory).unwrap();

    // Storage created but never initialized — no earliest marker.
    let storage = create_storage();
    let provider = provider_factory.database_provider_ro().unwrap();
    let err = BackfillJob::new(provider, storage).run(0).unwrap_err();
    assert!(
        matches!(err, BackfillError::Storage(OpProofsStorageError::NoBlocksFound)),
        "expected NoBlocksFound, got {err:?}"
    );
}

#[test]
fn run_extends_window_backward_multi_block() {
    // 5-block chain: exercises descending iteration.
    let (provider_factory, storage, _, _) = build_chain_and_initialize_storage(5);

    {
        let provider = provider_factory.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage.clone()).run(0).unwrap();
    }

    let provider = provider_factory.database_provider_ro().unwrap();
    let genesis_hash = reth_provider::BlockHashReader::block_hash(&provider, 0).unwrap().unwrap();
    let ro = storage.provider_ro().unwrap();
    assert_eq!(ro.get_earliest_block().unwrap(), NumHash::new(0, genesis_hash));
}

#[test]
fn run_extends_window_backward_with_storage_writes() {
    // Every block calls `STORAGE_CONTRACT`, writing `block.number` to slot 0.
    // This exercises the backfill code paths that are silent in plain-transfer
    // tests:
    //   - `V2HashedStorageChangeSets` / `V2HashedStoragesHistory` writes during `prepend_block`
    //     (the slot value changes every block).
    //   - Storage-side reconstruction via `MdbxStorageCursor` at each historical block during the
    //     in-job `StateRoot::overlay_root` validation.
    let (provider_factory, storage, _, _) =
        build_chain_with_storage_writes_and_initialize_storage(5);

    {
        let provider = provider_factory.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage.clone()).run(0).unwrap();
    }

    let provider = provider_factory.database_provider_ro().unwrap();
    let genesis_hash = reth_provider::BlockHashReader::block_hash(&provider, 0).unwrap().unwrap();
    let ro = storage.provider_ro().unwrap();
    assert_eq!(ro.get_earliest_block().unwrap(), NumHash::new(0, genesis_hash));
}

#[test]
fn backfill_then_forward_write_preserves_state_roots() {
    // End-to-end check that backfill and forward writes can share a proofs DB
    // without corrupting historical reads.
    let key_pair = deterministic_keypair();
    let sender = public_key_to_address(key_pair.public_key());
    let chain_spec = chain_spec_with_address(sender);
    let provider_factory = create_test_provider_factory_with_chain_spec(chain_spec.clone());
    init_genesis(&provider_factory).unwrap();

    let recipient = Address::repeat_byte(0x42);
    let mut last_hash = chain_spec.genesis_hash();

    // 1. Build blocks 1..=5 in reth.
    for n in 1..=5u64 {
        let mut block = build_transfer_block(n, last_hash, &chain_spec, key_pair, n - 1, recipient);
        let exec = execute_block(&mut block, &provider_factory, &chain_spec);
        commit_block_to_database(&block, &exec, &provider_factory);
        last_hash = block.hash();
    }

    // 2. Initialize proofs storage at block 5.
    let storage = initialize_storage_at(&provider_factory, 5, last_hash);

    // 3. Backfill earliest from 5 down to 2.
    {
        let provider = provider_factory.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage.clone()).run(2).unwrap();
    }
    {
        let window = storage.provider_ro().unwrap().get_proof_window().unwrap();
        assert_eq!(window.earliest.number, 2);
        assert_eq!(window.latest.number, 5);
    }

    // 4. Build + forward-write blocks 6 and 7.
    for n in 6..=7u64 {
        let mut block = build_transfer_block(n, last_hash, &chain_spec, key_pair, n - 1, recipient);

        let exec = execute_block(&mut block, &provider_factory, &chain_spec);
        let (hashed_state, trie_updates) = {
            let provider = provider_factory.provider().unwrap();
            let state = LatestStateProviderRef::new(&provider);
            let hashed_state = state.hashed_post_state(&exec.state).unwrap();
            let (_, trie_updates) = state.state_root_with_updates(hashed_state.clone()).unwrap();
            (hashed_state, trie_updates)
        };

        // Advance reth's chain to block n.
        commit_block_to_database(&block, &exec, &provider_factory);

        // Forward-write block n into the proofs storage.
        let rw = storage.provider_rw().unwrap();
        rw.store_trie_updates(
            BlockWithParent { block: NumHash::new(n, block.hash()), parent: last_hash },
            BlockStateDiff {
                sorted_trie_updates: trie_updates.into_sorted(),
                sorted_post_state: hashed_state.into_sorted(),
            },
        )
        .unwrap();
        OpProofsProviderRw::commit(rw).unwrap();

        last_hash = block.hash();
    }

    // Window should now span [2, 7].
    {
        let window = storage.provider_ro().unwrap().get_proof_window().unwrap();
        assert_eq!(window.earliest.number, 2);
        assert_eq!(window.latest.number, 7);
    }

    // 5. Validate state roots at every block in [2, 7] against reth's headers.
    let reth_provider = provider_factory.database_provider_ro().unwrap();
    for n in 2..=7u64 {
        let expected = reth_provider::HeaderProvider::header_by_number(&reth_provider, n)
            .unwrap()
            .unwrap()
            .state_root();
        let computed =
            StateRoot::overlay_root(storage.provider_ro().unwrap(), n, HashedPostState::default())
                .unwrap();
        assert_eq!(computed, expected, "state root mismatch at block {n}");
    }
}

/// Batched (K > 1) and per-block (K = 1) backfill must be observationally equivalent: both
/// runs land the same proof window and reconstruct the same state root at every block in it.
#[test]
fn run_batched_matches_unbatched_state_roots() {
    // Storage-writing chain exercises both account and storage history paths.
    const N: u64 = 20;
    const TARGET: u64 = 3;

    // Run 1: K=1 (per-block commits).
    let (pf_a, storage_a, _, _) = build_chain_with_storage_writes_and_initialize_storage(N);
    {
        let provider = pf_a.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage_a.clone()).with_batch_size(1).run(TARGET).unwrap();
    }

    // Run 2: K=10 (batched commits).
    let (pf_b, storage_b, _, _) = build_chain_with_storage_writes_and_initialize_storage(N);
    {
        let provider = pf_b.database_provider_ro().unwrap();
        BackfillJob::new(provider, storage_b.clone()).with_batch_size(10).run(TARGET).unwrap();
    }

    // Both runs should leave `earliest` at the same place.
    {
        let win_a = storage_a.provider_ro().unwrap().get_proof_window().unwrap();
        let win_b = storage_b.provider_ro().unwrap().get_proof_window().unwrap();
        assert_eq!(win_a.earliest, win_b.earliest);
        assert_eq!(win_a.latest, win_b.latest);
        assert_eq!(win_a.earliest.number, TARGET);
    }

    // Reconstruct state root at every block in [TARGET, N] from BOTH storages and confirm they
    // agree with each other and with reth's header. If batching corrupted any per-block history,
    // the overlay-root computation here would diverge.
    let reth_provider_a = pf_a.database_provider_ro().unwrap();
    for n in TARGET..=N {
        let expected = reth_provider::HeaderProvider::header_by_number(&reth_provider_a, n)
            .unwrap()
            .unwrap()
            .state_root();
        let computed_a = StateRoot::overlay_root(
            storage_a.provider_ro().unwrap(),
            n,
            HashedPostState::default(),
        )
        .unwrap();
        let computed_b = StateRoot::overlay_root(
            storage_b.provider_ro().unwrap(),
            n,
            HashedPostState::default(),
        )
        .unwrap();
        assert_eq!(computed_a, expected, "K=1 path: state root mismatch at block {n}",);
        assert_eq!(computed_b, expected, "K=10 path: state root mismatch at block {n}",);
    }
}

/// Job-loop atomicity: a validation failure mid-batch drops the open RW tx, rolling back
/// the in-flight writes for every prior block in the same batch.
#[test]
fn run_rolls_back_in_flight_batch_writes_on_validation_failure() {
    let key_pair = deterministic_keypair();
    let sender = public_key_to_address(key_pair.public_key());
    let chain_spec = chain_spec_with_address(sender);
    let provider_factory = create_test_provider_factory_with_chain_spec(chain_spec.clone());
    init_genesis(&provider_factory).unwrap();

    let recipient = Address::repeat_byte(0x42);
    const NUM_BLOCKS: u64 = 5;
    // Corrupt `header[2].state_root` — `validate_state_root` for block 3 will check it,
    // *after* blocks 5 and 4 have prepended successfully within the same open tx.
    const CORRUPTED_BLOCK: u64 = 2;
    const FAILING_VALIDATE_BLOCK: u64 = CORRUPTED_BLOCK + 1;
    const BOGUS_ROOT: B256 = B256::repeat_byte(0xAB);

    let mut last_hash = chain_spec.genesis_hash();
    for n in 1..=NUM_BLOCKS {
        let mut block = build_transfer_block(n, last_hash, &chain_spec, key_pair, n - 1, recipient);
        let exec = execute_block(&mut block, &provider_factory, &chain_spec);
        if n == CORRUPTED_BLOCK {
            block.set_state_root(BOGUS_ROOT);
        }
        commit_block_to_database(&block, &exec, &provider_factory);
        last_hash = block.hash();
    }

    // Init proofs at the chain tip.
    let storage = initialize_storage_at(&provider_factory, NUM_BLOCKS, last_hash);
    let earliest_before = storage.provider_ro().unwrap().get_earliest_block().unwrap();
    assert_eq!(earliest_before, NumHash::new(NUM_BLOCKS, last_hash));

    // K=10 means the whole 5-block range fits in one batch — no commit before the failure.
    let provider = provider_factory.database_provider_ro().unwrap();
    let err = BackfillJob::new(provider, storage.clone()).with_batch_size(10).run(0).unwrap_err();

    match err {
        BackfillError::StateRootMismatch { block_number, expected, .. } => {
            assert_eq!(
                block_number, FAILING_VALIDATE_BLOCK,
                "validation must fire at block {FAILING_VALIDATE_BLOCK} (parent header is bogus)",
            );
            assert_eq!(expected, BOGUS_ROOT, "expected root comes from the tampered header");
        }
        other => panic!("expected StateRootMismatch, got {other:?}"),
    }

    // Atomicity check: blocks 5 and 4 had successfully prepended (and validated) within the open
    // tx before iteration 3 failed. The tx dropped on `Err`, so none of those writes — nor block
    // 3's prepend — persisted. `earliest` must still be at the pre-backfill value.
    let earliest_after = storage.provider_ro().unwrap().get_earliest_block().unwrap();
    assert_eq!(
        earliest_after, earliest_before,
        "in-flight batch writes (blocks 5, 4, 3) must roll back when the batch fails",
    );
}

/// Negative test for the changeset-pruned detection in
/// [`compute_block_backfill_diff`](super::changesets::compute_block_backfill_diff).
#[test]
fn run_aborts_with_block_body_pruned_when_changesets_deleted() {
    use reth_db::{
        Database,
        cursor::{DbCursorRO, DbDupCursorRW},
        tables,
        transaction::{DbTx, DbTxMut},
    };
    use reth_db_api::models::StorageSettings;
    use reth_db_common::init::init_genesis_with_settings;

    // Custom chain build: force v1 so changesets land in MDBX (deletable via cursor).
    let key_pair = deterministic_keypair();
    let sender = public_key_to_address(key_pair.public_key());
    let chain_spec = chain_spec_with_address(sender);
    let provider_factory = create_test_provider_factory_with_chain_spec(chain_spec.clone());
    init_genesis_with_settings(&provider_factory, StorageSettings::v1()).unwrap();

    let recipient = Address::repeat_byte(0x42);
    const NUM_BLOCKS: u64 = 3;
    const PRUNED_BLOCK: u64 = 2;

    let mut last_hash = chain_spec.genesis_hash();
    for n in 1..=NUM_BLOCKS {
        let mut block = build_transfer_block(n, last_hash, &chain_spec, key_pair, n - 1, recipient);
        let exec = execute_block(&mut block, &provider_factory, &chain_spec);
        commit_block_to_database(&block, &exec, &provider_factory);
        last_hash = block.hash();
    }

    // Simulate reth pruning: delete every AccountChangeSets entry at PRUNED_BLOCK.
    // Transfer-only txs produce account changesets but no storage changesets, so the
    // account table is enough to break the per-block revert at that height.
    {
        let tx = provider_factory.db_ref().tx_mut().unwrap();
        let mut cursor = tx.cursor_dup_write::<tables::AccountChangeSets>().unwrap();
        let found = cursor.seek_exact(PRUNED_BLOCK).unwrap();
        assert!(found.is_some(), "block {PRUNED_BLOCK} must have changeset entries pre-deletion");
        cursor.delete_current_duplicates().unwrap();
        assert!(cursor.seek_exact(PRUNED_BLOCK).unwrap().is_none(), "deletion left residue");
        drop(cursor);
        tx.commit().unwrap();
    }

    // Initialize proofs storage at the chain tip.
    let storage = initialize_storage_at(&provider_factory, NUM_BLOCKS, last_hash);

    // Backfill descends from NUM_BLOCKS down. Block NUM_BLOCKS prepends successfully; the
    // detection fires when the job moves on to PRUNED_BLOCK.
    let provider = provider_factory.database_provider_ro().unwrap();
    let err = BackfillJob::new(provider, storage).run(0).unwrap_err();
    match err {
        BackfillError::BlockBodyPruned(block_number) => {
            assert_eq!(
                block_number, PRUNED_BLOCK,
                "detection must fire at the block whose changesets are missing",
            );
        }
        other => panic!("expected BlockBodyPruned, got {other:?}"),
    }
}
