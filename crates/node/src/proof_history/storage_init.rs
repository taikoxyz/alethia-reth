//! Proof-history storage bootstrap, window backfill, and window-start state machine.

use alloy_eips::BlockNumHash;
use eyre::{WrapErr, eyre};
use reth::providers::{
    BlockHashReader, BlockNumReader, DBProvider, DatabaseProviderFactory, HeaderProvider,
    StageCheckpointReader,
};
use reth_optimism_trie::{
    BackfillError, BackfillJob, InitializationJob, OpProofsBackfillStore, OpProofsStore,
    RethTrieStorageLayout,
    api::{InitialStateStatus, OpProofsInitProvider, OpProofsProviderRO, ProofWindowRange},
    db::MdbxProofsStorage,
};
use reth_storage_api::{ChangeSetReader, StorageChangeSetReader, StorageSettingsCache};
use std::{fs, io, path::Path, sync::Arc};
use tracing::{info, warn};

/// Opens the proof-history MDBX store at `path`, deleting the store's files and reopening it when
/// the existing store cannot be used.
///
/// The store is rebuilt in three cases:
/// - A previous start asked for it with [`request_proof_history_rebuild`].
/// - It holds only removed v1 proof-history data: [`MdbxProofsStorage`] now reads and writes the v2
///   tables, so a v1 directory would otherwise open as an empty store and keep the dead v1 tables
///   forever.
/// - It holds an incomplete current-state initialization (an initial-state anchor but no committed
///   proof window): upstream resumes such a copy only while the anchor still equals the best block,
///   which a live node's moving tip breaks, so a restart would fail on every attempt. Nothing is
///   served before initialization completes, so discarding the copy is safe.
///
/// The wipe deletes only [`PROOF_HISTORY_STORE_FILES`] inside `path` and keeps `path` itself and
/// every other entry, so a mount point or symlink survives and a path shared with other data (such
/// as the reth datadir) loses nothing else. A failed deletion aborts the start and may leave files
/// behind; the next start then rebuilds again or opens an empty store.
///
/// Must run before any other handle to the store exists.
pub(super) fn open_proof_history_storage(path: &Path) -> eyre::Result<Arc<MdbxProofsStorage>> {
    let storage = open_mdbx(path)?;
    let Some(reason) = rebuild_reason(path, &storage)
        .wrap_err_with(|| format!("failed to inspect proof-history storage at {path:?}"))?
    else {
        return Ok(storage);
    };

    warn!(
        target: "reth::taiko::proof_history",
        ?path,
        reason,
        "discarding proof-history storage and rebuilding it from scratch"
    );
    drop(storage);
    remove_proof_history_store_files(path).wrap_err_with(|| {
        format!(
            "failed to delete proof-history storage files at {path:?}; delete {} there by hand and restart",
            PROOF_HISTORY_STORE_FILES.join(", ")
        )
    })?;
    open_mdbx(path)
}

/// Returns why `storage`, opened at `path`, must be discarded and rebuilt, or `None` when it is
/// usable.
fn rebuild_reason(path: &Path, storage: &MdbxProofsStorage) -> eyre::Result<Option<&'static str>> {
    if path.join(PROOF_HISTORY_REBUILD_MARKER_FILE).try_exists()? {
        return Ok(Some("a previous start found its earliest block no longer canonical"));
    }
    if storage.holds_only_legacy_v1_data()? {
        return Ok(Some("it holds only legacy v1 proof-history data"));
    }
    if matches!(
        storage.initialization_provider()?.initial_state_anchor()?.status,
        InitialStateStatus::InProgress
    ) {
        return Ok(Some("it holds an incomplete current-state initialization"));
    }
    Ok(None)
}

/// File whose presence asks the next start to rebuild the proof-history store.
const PROOF_HISTORY_REBUILD_MARKER_FILE: &str = "taiko-proof-history-rebuild";

/// Files the proof-history store and alethia create inside the storage directory: the MDBX data
/// and lock files, reth's database version file, the removed historical-init marker, and the
/// rebuild marker. The rebuild marker goes last, so a failed deletion leaves the request in place.
const PROOF_HISTORY_STORE_FILES: [&str; 5] = [
    "mdbx.dat",
    "mdbx.lck",
    "database.version",
    "taiko-historical-init-target",
    PROOF_HISTORY_REBUILD_MARKER_FILE,
];

/// Asks the next start to rebuild the proof-history store at `path` from scratch.
///
/// For a store whose earliest block stopped being canonical, e.g. a reorg replaced the
/// current-state initialization anchor before the backfill moved the window past it: such a store
/// can be neither unwound nor extended, and the handles shared with the RPC layer rule out
/// rebuilding it while the node runs.
pub(super) fn request_proof_history_rebuild(path: &Path) -> eyre::Result<()> {
    fs::write(path.join(PROOF_HISTORY_REBUILD_MARKER_FILE), b"")
        .wrap_err_with(|| format!("failed to mark proof-history storage at {path:?} for rebuild"))
}

/// Deletes [`PROOF_HISTORY_STORE_FILES`] inside `path`, skipping missing ones and leaving the
/// directory and every other entry in place.
fn remove_proof_history_store_files(path: &Path) -> io::Result<()> {
    for name in PROOF_HISTORY_STORE_FILES {
        match fs::remove_file(path.join(name)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// Opens the proof-history MDBX store at `path`, creating it when missing.
fn open_mdbx(path: &Path) -> eyre::Result<Arc<MdbxProofsStorage>> {
    MdbxProofsStorage::new(path)
        .map(Arc::new)
        .wrap_err_with(|| format!("failed to create proof-history MDBX at {path:?}"))
}

/// Returns the next block proof-history should backfill toward, or `None` when caught up.
/// `executed_head` must be the on-disk head, so that re-execution never reads an unpersisted block.
pub(super) fn proof_history_sync_target(latest_stored: u64, executed_head: u64) -> Option<u64> {
    (executed_head > latest_stored).then_some(executed_head)
}

/// Returns the first block of the finalized window, once local execution has reached it.
pub(super) fn finalized_window_start(
    finalized_block: Option<u64>,
    executed_head: u64,
    window: u64,
) -> Option<u64> {
    finalized_block
        .map(|finalized| finalized.saturating_sub(window))
        .filter(|start| *start <= executed_head)
}

/// Returns the persisted DB block used to label current-state proof-history initialization.
fn proof_history_current_state_anchor<Provider>(provider: &Provider) -> eyre::Result<BlockNumHash>
where
    Provider: BlockNumReader + HeaderProvider,
{
    let best_number = provider.best_block_number()?;
    let best_header = provider
        .sealed_header(best_number)?
        .ok_or_else(|| eyre!("missing proof-history current-state anchor header {best_number}"))?;
    Ok(BlockNumHash::new(best_number, best_header.hash()))
}

/// Initializes empty proof-history storage from the node's current canonical state.
///
/// Runs upstream [`InitializationJob`] at the on-disk best block, read from the same reth read
/// transaction the job copies from, so the anchor and the copied tables describe the same block.
pub(super) fn initialize_proof_history_storage<Provider, Storage>(
    provider: &Provider,
    storage: Storage,
) -> eyre::Result<()>
where
    Provider: DatabaseProviderFactory,
    Provider::Provider: BlockNumReader + HeaderProvider + StorageSettingsCache,
    Storage: OpProofsStore + Send,
{
    let db_provider = provider.database_provider_ro()?.disable_long_read_transaction_safety();
    let anchor = proof_history_current_state_anchor(&db_provider)?;
    info!(
        target: "reth::taiko::proof_history",
        best_number = anchor.number,
        best_hash = ?anchor.hash,
        "initializing proof-history storage from current canonical state"
    );

    let layout = if db_provider.cached_storage_settings().is_v2() {
        RethTrieStorageLayout::Packed
    } else {
        RethTrieStorageLayout::Legacy
    };
    InitializationJob::new(storage, db_provider.into_tx(), layout)
        .run(anchor.number, anchor.hash)?;

    info!(
        target: "reth::taiko::proof_history",
        best_number = anchor.number,
        best_hash = ?anchor.hash,
        "proof-history storage initialized"
    );

    Ok(())
}

/// Maximum number of blocks one reth read transaction serves while backfilling proof history.
///
/// Each chunk opens a fresh reth provider so a long backfill does not pin one MDBX reader (and the
/// pages it keeps alive) for the whole window. A pinned reader makes reth's unwind of a reorg below
/// the persisted boundary wait for it, so chunks stay small enough to release it within seconds.
pub(super) const PROOF_HISTORY_BACKFILL_CHUNK_BLOCKS: u64 = 2_000;

/// Outcome of [`backfill_proof_history_window`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProofHistoryBackfill {
    /// Storage retains the full window.
    Complete,
    /// Reth's persisted best block is below the stored earliest block, so the block the backfill
    /// continues from is not on disk. A reorg below the persisted boundary does this: reth unwinds
    /// its database and keeps the replacement blocks in memory until the next persistence.
    WaitForPersistedEarliest {
        /// Stored earliest block the backfill continues from.
        earliest: u64,
        /// Reth's persisted best block.
        on_disk_best: u64,
    },
}

/// Extends proof-history storage backward from reth changesets until it retains the window the
/// pruner keeps.
///
/// The target is `max(latest_stored, on_disk_best) - window` (saturating), where `on_disk_best` is
/// reth's persisted best block. The pruner keeps `latest_stored - window` and the sync loop later
/// raises `latest_stored` to reth's head, so the higher of the two stops the backfill from filling
/// blocks the pruner will drop, e.g. after `UnwindToEarliest`.
///
/// Upstream [`BackfillJob`] prepends one block at a time, checks its state root against the reth
/// header and commits in small batches. The stored earliest block is the progress marker, so a
/// node killed during the backfill loses at most the open batch. Each chunk of `chunk_blocks`
/// blocks reads from a fresh reth provider.
///
/// Returns [`ProofHistoryBackfill::WaitForPersistedEarliest`] without touching storage while
/// reth's persisted best block is below the stored earliest block.
pub(super) fn backfill_proof_history_window<Provider, Storage>(
    provider: &Provider,
    storage: Storage,
    window: u64,
    chunk_blocks: u64,
) -> eyre::Result<ProofHistoryBackfill>
where
    Provider: DatabaseProviderFactory,
    Provider::Provider: BlockHashReader
        + BlockNumReader
        + ChangeSetReader
        + HeaderProvider
        + StageCheckpointReader
        + StorageChangeSetReader
        + StorageSettingsCache
        + Send,
    Storage: OpProofsBackfillStore + Clone + Send,
{
    loop {
        let ProofWindowRange { earliest, latest } = storage.provider_ro()?.get_proof_window()?;
        let db_provider = provider.database_provider_ro()?.disable_long_read_transaction_safety();
        let on_disk_best = db_provider.best_block_number()?;
        let target = latest.number.max(on_disk_best).saturating_sub(window);
        if earliest.number <= target {
            return Ok(ProofHistoryBackfill::Complete);
        }
        if on_disk_best < earliest.number {
            return Ok(ProofHistoryBackfill::WaitForPersistedEarliest {
                earliest: earliest.number,
                on_disk_best,
            });
        }

        let chunk_target = target.max(earliest.number.saturating_sub(chunk_blocks.max(1)));
        info!(
            target: "reth::taiko::proof_history",
            earliest = earliest.number,
            latest = latest.number,
            on_disk_best,
            target,
            chunk_target,
            remaining = earliest.number - target,
            "backfilling proof-history window from reth changesets"
        );
        BackfillJob::new(db_provider, storage.clone()).run(chunk_target).map_err(backfill_error)?;
    }
}

/// Converts a backfill failure into an error that tells the operator how to recover.
fn backfill_error(error: BackfillError) -> eyre::Report {
    let hint = match &error {
        BackfillError::StateRootMismatch { .. } => {
            "; if reth pruned changesets inside the window, lower --proofs-history.window; otherwise delete the proof-history store files (mdbx.dat, mdbx.lck, database.version) and restart to rebuild it"
        }
        BackfillError::BlockBodyPruned(_) => {
            "; the backfill window is set by --proofs-history.window"
        }
        _ => "",
    };
    eyre!("proof-history backfill failed: {error}{hint}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_eips::eip1898::BlockWithParent;
    use alloy_primitives::B256;
    use reth_db::mdbx::{DatabaseArguments, DatabaseFlags, init_db_for};
    use reth_optimism_trie::{OpProofsStorageError, db::Tables, proof::DatabaseStateRoot};
    use reth_primitives_traits::SealedHeader;
    use reth_provider::{
        BlockWriter, ExecutionOutcome, ProviderFactory, StageCheckpointWriter, StateRootProvider,
        TrieWriter,
        test_utils::{
            MockNodeTypesWithDB, blocks::BlockchainTestData, create_test_provider_factory,
        },
    };
    use reth_trie::{HashedPostState, KeccakKeyHasher, StateRoot};

    #[test]
    fn finalized_window_start_waits_for_finalized_head_and_execution() {
        for (finalized, executed_head, expected) in [
            (None, 900_000, None),
            (Some(1_000_000), 649_999, None),
            (Some(1_000_000), 650_000, Some(650_000)),
            (Some(1_000_000), 650_001, Some(650_000)),
            (Some(100), 0, Some(0)),
        ] {
            assert_eq!(finalized_window_start(finalized, executed_head, 350_000), expected);
        }
    }

    #[test]
    fn sync_target_is_the_executed_head_above_the_stored_head() {
        assert_eq!(proof_history_sync_target(100, 150), Some(150));
        assert_eq!(proof_history_sync_target(150, 150), None);
        // Live indexing normally keeps the stored head above the on-disk head.
        assert_eq!(proof_history_sync_target(200, 150), None);
    }

    /// Creates the removed v1 `ProofWindow` table with one row in the proofs database at `path`,
    /// mirroring what older releases left on disk (OP `create_legacy_tables`).
    fn write_legacy_v1_table(path: &Path) {
        let env = init_db_for::<_, Tables>(path, DatabaseArguments::default())
            .expect("raw proofs database opens");
        let tx = env.begin_rw_txn().expect("write transaction opens");
        let table = tx
            .create_db(Some("ProofWindow"), DatabaseFlags::default())
            .expect("legacy table is created");
        tx.put(table.dbi(), [0u8], [1u8], Default::default()).expect("legacy row writes");
        tx.commit().expect("legacy table commits");
    }

    /// Opens `path`, records an initial-state anchor at block 5, and commits the initial state only
    /// when `complete` is set, leaving an interrupted copy otherwise.
    fn open_and_initialize(path: &Path, complete: bool) {
        let storage = open_proof_history_storage(path).unwrap();
        let initializer = storage.initialization_provider().unwrap();
        initializer
            .set_initial_state_anchor(BlockNumHash::new(5, B256::with_last_byte(5)))
            .unwrap();
        if complete {
            initializer.commit_initial_state().unwrap();
        }
        initializer.commit().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn open_wipes_in_place_keeping_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        let link = dir.path().join("link");
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write_legacy_v1_table(&link);
        let marker = real.join("taiko-historical-init-target");
        fs::write(&marker, "version=1\n").unwrap();
        fs::create_dir(real.join("stale-dir")).unwrap();
        fs::write(real.join("stale-dir").join("stale-file"), "x").unwrap();
        fs::write(real.join("jwt.hex"), "x").unwrap();

        let storage = open_proof_history_storage(&link).unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert!(!storage.holds_only_legacy_v1_data().unwrap());
        assert!(
            real.join("mdbx.dat").exists(),
            "the rebuilt store lives in the original directory"
        );
        assert!(!marker.exists());
        assert!(real.join("stale-dir").join("stale-file").exists());
        assert!(real.join("jwt.hex").exists());
    }

    #[test]
    fn open_wipes_incomplete_initialization() {
        let dir = tempfile::tempdir().unwrap();
        open_and_initialize(dir.path(), false);

        let storage = open_proof_history_storage(dir.path()).unwrap();

        let anchor = storage.initialization_provider().unwrap().initial_state_anchor().unwrap();
        assert!(matches!(anchor.status, InitialStateStatus::NotStarted));
        assert!(anchor.block.is_none());
    }

    #[test]
    fn open_keeps_initialized_store() {
        let dir = tempfile::tempdir().unwrap();
        open_and_initialize(dir.path(), true);

        let storage = open_proof_history_storage(dir.path()).unwrap();

        assert_eq!(storage.provider_ro().unwrap().get_earliest_block().unwrap().number, 5);
    }

    #[test]
    fn open_rebuilds_when_a_rebuild_was_requested() {
        let dir = tempfile::tempdir().unwrap();
        open_and_initialize(dir.path(), true);
        request_proof_history_rebuild(dir.path()).unwrap();

        let storage = open_proof_history_storage(dir.path()).unwrap();

        let window = storage.provider_ro().unwrap().get_proof_window();
        assert!(matches!(window, Err(OpProofsStorageError::NoBlocksFound)));
        assert!(!dir.path().join(PROOF_HISTORY_REBUILD_MARKER_FILE).exists());
    }

    /// Reth database holding blocks 1-4 of reth's test chain (with real changesets) on top of its
    /// genesis, with the Finish checkpoint at block 4. `headers[n]` is block `n`.
    ///
    /// Block 3 only creates accounts and storage; block 4 destroys half of them. The fixture's
    /// block 5 is left out: its reverts do not record the accounts it recreates, so block 4's
    /// state cannot be rebuilt from its changesets.
    fn chain_fixture() -> (ProviderFactory<MockNodeTypesWithDB>, Vec<SealedHeader>) {
        let mut data = BlockchainTestData::default();
        data.blocks.truncate(4);
        let factory = create_test_provider_factory();
        let provider_rw = factory.provider_rw().unwrap();
        // Genesis carries an empty receipt list so the receipts static file starts at block 0.
        provider_rw
            .append_blocks_with_state(
                vec![data.genesis.clone().try_recover().unwrap()],
                &ExecutionOutcome { first_block: 0, receipts: vec![vec![]], ..Default::default() },
                Default::default(),
            )
            .unwrap();
        for (block, outcome) in &data.blocks {
            provider_rw
                .append_blocks_with_state(
                    vec![block.clone()],
                    outcome,
                    outcome.hash_state_slow::<KeccakKeyHasher>().into_sorted(),
                )
                .unwrap();
        }
        provider_rw.update_pipeline_stages(4, false).unwrap();
        provider_rw.commit().unwrap();

        let headers: Vec<SealedHeader> = std::iter::once(data.genesis.clone_sealed_header())
            .chain(data.blocks.iter().map(|(block, _)| block.clone_sealed_header()))
            .collect();

        // Store the tip's trie nodes, in the factory's layout, as a synced node holds them: the
        // initialization copies them and the backfill rewinds them. Only the storage tries have
        // any: reth stores no root node and no branch whose children are all leaves, and the
        // tip's 12 accounts form nothing else.
        let (root, trie_updates) =
            factory.latest().unwrap().state_root_with_updates(HashedPostState::default()).unwrap();
        assert_eq!(root, headers[4].state_root);
        assert!(
            trie_updates
                .storage_tries_ref()
                .values()
                .any(|trie| !trie.storage_nodes_ref().is_empty()),
            "the fixture must store trie nodes, or their layout goes untested"
        );
        let provider_rw = factory.provider_rw().unwrap();
        provider_rw.write_trie_updates(trie_updates).unwrap();
        provider_rw.commit().unwrap();

        (factory, headers)
    }

    fn earliest(storage: &Arc<MdbxProofsStorage>) -> u64 {
        storage.provider_ro().unwrap().get_earliest_block().unwrap().number
    }

    #[test]
    fn window_only_init_backfills_to_latest_minus_window() {
        let (factory, headers) = chain_fixture();
        let dir = tempfile::tempdir().unwrap();
        let storage = open_proof_history_storage(dir.path()).unwrap();

        initialize_proof_history_storage(&factory, storage.clone()).unwrap();
        backfill_proof_history_window(
            &factory,
            storage.clone(),
            3,
            PROOF_HISTORY_BACKFILL_CHUNK_BLOCKS,
        )
        .unwrap();

        let ro = storage.provider_ro().unwrap();
        assert_eq!(ro.get_earliest_block().unwrap(), BlockNumHash::new(1, headers[1].hash()));
        assert_eq!(ro.get_latest_block().unwrap(), BlockNumHash::new(4, headers[4].hash()));
        for n in 1..=4 {
            let root = StateRoot::overlay_root(&ro, n, HashedPostState::default()).unwrap();
            assert_eq!(root, headers[n as usize].state_root, "state root at block {n}");
        }
    }

    #[test]
    fn backfill_resumes_and_extends_after_window_increase() {
        let (factory, _) = chain_fixture();
        let dir = tempfile::tempdir().unwrap();
        let storage = open_proof_history_storage(dir.path()).unwrap();
        initialize_proof_history_storage(&factory, storage.clone()).unwrap();

        backfill_proof_history_window(&factory, storage.clone(), 1, 1).unwrap();
        assert_eq!(earliest(&storage), 3);

        // The window is already full: a restart must not move it.
        backfill_proof_history_window(&factory, storage.clone(), 1, 1).unwrap();
        assert_eq!(earliest(&storage), 3);

        // A larger window resumes from the stored earliest block, one chunk at a time.
        backfill_proof_history_window(&factory, storage.clone(), 3, 1).unwrap();
        assert_eq!(earliest(&storage), 1);
    }

    #[test]
    fn backfill_targets_reth_head_after_unwind() {
        use reth_optimism_trie::api::OpProofsProviderRw;

        let (factory, headers) = chain_fixture();
        let dir = tempfile::tempdir().unwrap();
        let storage = open_proof_history_storage(dir.path()).unwrap();
        initialize_proof_history_storage(&factory, storage.clone()).unwrap();
        backfill_proof_history_window(&factory, storage.clone(), 2, 1).unwrap();
        assert_eq!(earliest(&storage), 2);

        // Unwind the store to its earliest block, as the sidecar's `UnwindToEarliest` does.
        let provider_rw = storage.provider_rw().unwrap();
        provider_rw
            .unwind_history(BlockWithParent::new(
                headers[2].hash(),
                BlockNumHash::new(3, headers[3].hash()),
            ))
            .unwrap();
        OpProofsProviderRw::commit(provider_rw).unwrap();
        let ro = storage.provider_ro().unwrap();
        assert_eq!(ro.get_earliest_block().unwrap().number, 2);
        assert_eq!(ro.get_latest_block().unwrap().number, 2);
        drop(ro);

        // Reth's head is still 4: the pruner will keep `[2, 4]`, so nothing below 2 is backfilled.
        backfill_proof_history_window(&factory, storage.clone(), 2, 1).unwrap();
        assert_eq!(earliest(&storage), 2);

        backfill_proof_history_window(&factory, storage.clone(), 3, 1).unwrap();
        assert_eq!(earliest(&storage), 1);
    }

    #[test]
    fn backfill_waits_while_reth_db_is_below_stored_earliest() {
        use reth_provider::BlockExecutionWriter;

        let (factory, headers) = chain_fixture();
        let dir = tempfile::tempdir().unwrap();
        let storage = open_proof_history_storage(dir.path()).unwrap();
        initialize_proof_history_storage(&factory, storage.clone()).unwrap();
        assert_eq!(earliest(&storage), 4);

        // A reorg below the persisted boundary unwinds reth's database under the initialized
        // store: blocks 3 and 4 leave the disk while the store still starts at 4.
        let provider_rw = factory.provider_rw().unwrap();
        provider_rw.remove_block_and_execution_above(2).unwrap();
        provider_rw.commit().unwrap();
        assert_eq!(factory.database_provider_ro().unwrap().best_block_number().unwrap(), 2);

        assert_eq!(
            backfill_proof_history_window(&factory, storage.clone(), 3, 1).unwrap(),
            ProofHistoryBackfill::WaitForPersistedEarliest { earliest: 4, on_disk_best: 2 }
        );
        let ro = storage.provider_ro().unwrap();
        assert_eq!(ro.get_earliest_block().unwrap(), BlockNumHash::new(4, headers[4].hash()));
        assert_eq!(ro.get_latest_block().unwrap(), BlockNumHash::new(4, headers[4].hash()));
        drop(ro);

        // Once reth persists blocks 3 and 4 again, the backfill fills the window.
        let mut data = BlockchainTestData::default();
        data.blocks.truncate(4);
        let provider_rw = factory.provider_rw().unwrap();
        for (block, outcome) in &data.blocks[2..] {
            provider_rw
                .append_blocks_with_state(
                    vec![block.clone()],
                    outcome,
                    outcome.hash_state_slow::<KeccakKeyHasher>().into_sorted(),
                )
                .unwrap();
        }
        provider_rw.update_pipeline_stages(4, false).unwrap();
        provider_rw.commit().unwrap();

        assert_eq!(
            backfill_proof_history_window(&factory, storage.clone(), 3, 1).unwrap(),
            ProofHistoryBackfill::Complete
        );
        assert_eq!(earliest(&storage), 1);
    }
}
