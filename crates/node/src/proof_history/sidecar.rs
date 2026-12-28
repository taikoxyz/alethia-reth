//! Proof-history sidecar: notification handling, sync loop, pruner task.

use super::{
    config::ProofHistoryConfig,
    live::LiveTrieCollector,
    storage_init::{
        PROOF_HISTORY_BACKFILL_CHUNK_BLOCKS, ProofHistoryBackfill, backfill_proof_history_window,
        finalized_window_start, initialize_proof_history_storage, proof_history_sync_target,
        request_proof_history_rebuild,
    },
};
use alethia_reth_rpc::proof_state::ProofHistoryReadiness;
use alloy_consensus::BlockHeader;
use alloy_eips::{BlockNumHash, eip1898::BlockWithParent};
use alloy_primitives::B256;
use eyre::eyre;
use reth::{
    providers::{
        BlockHashReader, BlockNumReader, BlockReader, CanonStateNotification,
        CanonStateSubscriptions, DatabaseProviderFactory, TransactionVariant,
    },
    tasks::{TaskExecutor, shutdown::GracefulShutdown},
};
use reth_execution_types::Chain;
use reth_node_api::{FullNodeComponents, NodePrimitives, NodeTypes};
use reth_optimism_trie::{
    BlockStateDiff, OpProofStoragePruner, OpProofsBackfillStore, OpProofsStorage,
    OpProofsStorageError, OpProofsStore,
    api::{OpProofsProviderRO, OpProofsProviderRw, ProofWindowRange},
};
use reth_storage_api::ChainStateBlockReader;
use reth_trie_common::SortedTrieData;
use std::{panic, sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, Notify, broadcast},
    task,
    time::{self, MissedTickBehavior},
};
use tracing::{debug, error, info, warn};

/// Converts blocking-task join failures into errors while preserving panics as panics.
fn blocking_join_result<T>(
    result: Result<T, task::JoinError>,
    task_name: &'static str,
) -> eyre::Result<T> {
    match result {
        Ok(value) => Ok(value),
        Err(error) if error.is_panic() => panic::resume_unwind(error.into_panic()),
        Err(error) => Err(eyre!("{task_name} failed to join: {error}")),
    }
}

/// Logs a join failure from the proof-history pruner worker, preserving panics.
fn log_prune_join_result(result: Result<(), task::JoinError>) {
    if let Err(error) = blocking_join_result(result, "proof-history pruner worker") {
        error!(
            target: "reth::taiko::proof_history",
            ?error,
            "proof-history pruner task failed to join blocking worker"
        );
    }
}

/// Number of blocks the proof-history sync task executes in one batch.
const PROOF_HISTORY_SYNC_BATCH_SIZE: u64 = 50;

/// Delay between startup retries, checks for a replaced stored head, retries after a sync-loop
/// error, and polls of the executed head while caught up.
const PROOF_HISTORY_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// Number of proof-history blocks pruned in one pruning transaction.
const PROOF_HISTORY_PRUNE_BATCH_SIZE: u64 = 200;

/// Startup reconciliation action for existing proof-history storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProofHistoryStartupAction {
    /// Proof-history storage has no complete retained range and needs the normal initialization
    /// path.
    Uninitialized,
    /// Stored proof-history bounds match canonical state and can be served as-is.
    Ready,
    /// The stored earliest block is no longer canonical, so the storage can be neither unwound nor
    /// extended and must be rebuilt from scratch.
    RebuildRequired {
        /// Earliest stored proof-history block number.
        earliest: u64,
    },
    /// Stored proof-history must be unwound to its retained earliest block before syncing forward.
    UnwindToEarliest {
        /// Earliest retained proof-history block that still matches canonical state.
        earliest: BlockNumHash,
    },
    /// Canonical chain is below the stored earliest block; retry later.
    WaitForCanonicalEarliest {
        /// Earliest retained proof-history block number missing from the canonical chain.
        earliest: u64,
    },
    /// Canonical chain is below the stored latest block; retry later.
    WaitForCanonicalLatest {
        /// Latest retained proof-history block number.
        latest: u64,
        /// Canonical chain height observed at reconciliation time.
        canonical_best: u64,
    },
}

/// Determines how proof-history storage should be reconciled against canonical block hashes.
pub(super) fn proof_history_startup_action(
    earliest: BlockNumHash,
    latest: BlockNumHash,
    canonical_best: u64,
    canonical_earliest_hash: Option<B256>,
    canonical_latest_hash: Option<B256>,
) -> eyre::Result<ProofHistoryStartupAction> {
    if earliest.number > latest.number {
        return Err(eyre!(
            "proof-history storage has earliest block {} after latest block {}",
            earliest.number,
            latest.number
        ));
    }

    // No canonical header at the earliest height yet: the chain database is (re-)syncing and has
    // not reached the retained range. Failing here would crash the node before it could ever sync
    // past this point, so wait instead; a *mismatching* hash requires a rebuild below.
    let Some(canonical_earliest) = canonical_earliest_hash else {
        return Ok(ProofHistoryStartupAction::WaitForCanonicalEarliest {
            earliest: earliest.number,
        });
    };
    if canonical_earliest != earliest.hash {
        return Ok(ProofHistoryStartupAction::RebuildRequired { earliest: earliest.number });
    }

    // The stored head runs ahead of the canonical chain. This is the normal aftermath of an
    // ungraceful restart: live indexing follows in-memory commits, which outpace the persisted
    // head by up to the engine persistence threshold. Wait for canonical state to catch back up
    // and only then decide between `Ready` and an unwind — discarding the retained window here
    // would trade a few seconds of catch-up for days of re-execution.
    if latest.number > canonical_best {
        return Ok(ProofHistoryStartupAction::WaitForCanonicalLatest {
            latest: latest.number,
            canonical_best,
        });
    }

    let Some(canonical_latest) = canonical_latest_hash else {
        return Err(eyre!(
            "canonical chain has no canonical hash for stored proof-history latest block {} at or below canonical best {canonical_best}",
            latest.number
        ));
    };

    if canonical_latest == latest.hash {
        return Ok(ProofHistoryStartupAction::Ready);
    }

    // The canonical chain reached the stored height with a different block: real divergence
    // (a reorg happened while the sidecar was down). Rewind to the validated earliest anchor.
    Ok(ProofHistoryStartupAction::UnwindToEarliest { earliest })
}

/// Taiko proof-history sidecar that keeps OP proofs storage behind locally executed state.
#[derive(Debug)]
pub(super) struct ProofHistorySidecar<Node, Storage>
where
    Node: FullNodeComponents,
{
    /// Canonical provider used for state notifications and block reads.
    provider: Node::Provider,
    /// EVM configuration used to execute blocks for proof-history updates.
    evm_config: Node::Evm,
    /// Task executor used to spawn critical proof-history workers.
    task_executor: TaskExecutor,
    /// Proof-history storage populated by the extension.
    storage: OpProofsStorage<Storage>,
    /// Runtime settings that govern proof-history retention and startup behavior.
    config: ProofHistoryConfig,
    /// Readiness flag consumed by the RPC layer; set only while storage is reconciled.
    readiness: ProofHistoryReadiness,
    /// Serializes proof-history writers across live notifications, background sync, and pruning.
    write_lock: Arc<Mutex<()>>,
}

/// Ensures a canonical reorg or revert does not replace the retained proof-history anchor.
fn ensure_canonical_update_above_earliest(
    update_kind: &'static str,
    earliest: BlockNumHash,
    first_old: BlockNumHash,
) -> eyre::Result<()> {
    if first_old.number <= earliest.number {
        return Err(eyre!(
            "proof-history {update_kind} touches retained earliest block {} hash {:?} with old block {} hash {:?}; restart the node, which rebuilds proof-history storage once that block is no longer canonical",
            earliest.number,
            earliest.hash,
            first_old.number,
            first_old.hash
        ));
    }

    Ok(())
}

impl<Node, Storage> ProofHistorySidecar<Node, Storage>
where
    Node: FullNodeComponents,
{
    /// Creates a proof-history sidecar with Taiko backfill guards.
    pub(super) fn new(
        provider: Node::Provider,
        evm_config: Node::Evm,
        task_executor: TaskExecutor,
        storage: OpProofsStorage<Storage>,
        config: ProofHistoryConfig,
        readiness: ProofHistoryReadiness,
    ) -> Self {
        Self {
            provider,
            evm_config,
            task_executor,
            storage,
            config,
            readiness,
            write_lock: Arc::new(Mutex::new(())),
        }
    }
}

impl<Node, Storage, Primitives> ProofHistorySidecar<Node, Storage>
where
    Node: FullNodeComponents<Types: NodeTypes<Primitives = Primitives>>,
    <Node::Provider as DatabaseProviderFactory>::Provider: ChainStateBlockReader,
    Primitives: NodePrimitives,
    Storage: OpProofsBackfillStore + Clone + Send + 'static,
{
    /// Runs proof-history indexing until the node shuts down.
    pub(super) async fn run(self, mut shutdown: GracefulShutdown) -> eyre::Result<()> {
        let collector =
            LiveTrieCollector::new(self.evm_config.clone(), self.provider.clone(), &self.storage);
        let mut notifications = self.provider.subscribe_to_canonical_state();
        let mut sync_wake = self.try_start().await?;
        let mut poll_interval = time::interval(PROOF_HISTORY_POLL_INTERVAL);
        poll_interval.set_missed_tick_behavior(MissedTickBehavior::Delay);

        loop {
            tokio::select! {
                notification = notifications.recv() => {
                    let notification = match notification {
                        Ok(notification) => notification,
                        Err(broadcast::error::RecvError::Closed) => break,
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            warn!(
                                target: "reth::taiko::proof_history",
                                skipped,
                                "proof-history sidecar lagged canonical notifications"
                            );
                            // Replace the lagged receiver before reconciliation. The old
                            // receiver's retained suffix is no longer useful after storage is
                            // reconciled, and the fresh receiver buffers commits published while
                            // recovery brings storage back in line with canonical state.
                            notifications = self.provider.subscribe_to_canonical_state();
                            if let Some(wake) = sync_wake.as_ref() {
                                let _write_guard = self.write_lock.lock().await;
                                self.recover_missed_notifications(wake).await?;
                            }
                            continue;
                        }
                    };
                    if sync_wake.is_none() {
                        sync_wake = self.try_start().await?;
                    }

                    let Some(wake) = sync_wake.as_ref() else {
                        continue;
                    };

                    self.handle_notification(notification, &collector, wake).await?;
                }
                _ = &mut shutdown => break,
                _ = poll_interval.tick() => {
                    let Some(wake) = sync_wake.as_ref() else {
                        sync_wake = self.try_start().await?;
                        continue;
                    };
                    let _write_guard = self.write_lock.lock().await;
                    match self.stored_head_replaced() {
                        // reth queues a reorg's notification before it writes the new branch to
                        // disk, so an empty queue means that none is coming.
                        Ok(true) if notifications.is_empty() => {
                            self.recover_missed_notifications(wake).await?;
                        }
                        Ok(_) => {}
                        Err(error) => {
                            error!(target: "reth::taiko::proof_history", ?error, "failed to check the stored proof-history head");
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Reconciles storage if possible and spawns the sync and pruner tasks on first success.
    ///
    /// Window-only mode first runs [`backfill_proof_history_window`]; if that fails because the
    /// earliest block was reorged out, the storage is marked for a rebuild on the next start.
    /// `None` means retry later.
    async fn try_start(&self) -> eyre::Result<Option<Arc<Notify>>> {
        if !self.reconcile_or_wait(self.startup_action()?).await? {
            return Ok(None);
        }
        if self.config.backfill_window_only {
            let provider = self.provider.clone();
            let storage = self.storage.inner().clone();
            let window = self.config.window;
            let backfill_task = task::spawn_blocking(move || {
                backfill_proof_history_window(
                    &provider,
                    storage,
                    window,
                    PROOF_HISTORY_BACKFILL_CHUNK_BLOCKS,
                )
            });
            let backfilled =
                blocking_join_result(backfill_task.await, "proof-history backfill worker")?;
            match backfilled {
                Ok(ProofHistoryBackfill::Complete) => {}
                Ok(ProofHistoryBackfill::WaitForPersistedEarliest { earliest, on_disk_best }) => {
                    warn!(
                        target: "reth::taiko::proof_history",
                        earliest,
                        on_disk_best,
                        "reth's persisted head is below the proof-history earliest block; waiting for persistence before backfilling"
                    );
                    return Ok(None);
                }
                Err(error) => {
                    // Only a reorged-out earliest block asks for a rebuild; a failed re-check
                    // keeps the backfill error.
                    if let Ok(ProofHistoryStartupAction::RebuildRequired { earliest }) =
                        self.startup_action()
                    {
                        return Err(self.request_rebuild(earliest));
                    }
                    return Err(error);
                }
            }
        }
        self.readiness.set_ready();
        let sync_wake = self.spawn_sync_task();
        self.spawn_pruner_task();
        Ok(Some(sync_wake))
    }

    /// Returns whether the chain has another block at the stored head's height, on disk as well as
    /// in memory. Staged sync replaces blocks without a canonical notification.
    fn stored_head_replaced(&self) -> eyre::Result<bool> {
        let latest = self.storage.provider_ro()?.get_latest_block()?;
        let disk = self.provider.database_provider_ro()?;
        // Staged sync writes the headers first and moves both heads when it is done.
        if disk.best_block_number()?.min(self.provider.best_block_number()?) < latest.number {
            return Ok(false);
        }
        let on_disk = disk.block_hash(latest.number)?;
        Ok(on_disk.is_some_and(|hash| hash != latest.hash) &&
            on_disk == self.provider.block_hash(latest.number)?)
    }

    /// Reconciles proof-history storage after missing canonical notifications. The caller holds
    /// `write_lock`.
    async fn recover_missed_notifications(&self, sync_wake: &Notify) -> eyre::Result<()> {
        warn!(
            target: "reth::taiko::proof_history",
            "missed canonical notifications; reconciling proof-history storage"
        );
        // Notifications were missed, so the stored bounds are unvalidated until reconciliation
        // succeeds; stop serving proof-history state in the meantime.
        self.readiness.set_not_ready();
        let earliest = self.storage.provider_ro()?.get_earliest_block()?;
        let action = match self.startup_action()? {
            // At startup the chain may still be catching up. Here it moved back.
            ProofHistoryStartupAction::WaitForCanonicalLatest { .. } => {
                ProofHistoryStartupAction::UnwindToEarliest { earliest }
            }
            action => action,
        };
        if !self.reconcile_or_wait(action).await? {
            return Err(eyre!(
                "canonical chain moved below the proof-history earliest block {} without a notification; restart the node to recover",
                earliest.number
            ));
        }
        self.readiness.set_ready();
        sync_wake.notify_one();
        Ok(())
    }

    /// Reconciles proof-history storage with `action`. Returns `false` if it has to wait.
    async fn reconcile_or_wait(&self, action: ProofHistoryStartupAction) -> eyre::Result<bool> {
        match action {
            ProofHistoryStartupAction::Uninitialized => self.initialize_or_wait().await,
            ProofHistoryStartupAction::Ready => {
                self.ensure_initialized()?;
                Ok(true)
            }
            ProofHistoryStartupAction::RebuildRequired { earliest } => {
                Err(self.request_rebuild(earliest))
            }
            ProofHistoryStartupAction::UnwindToEarliest { earliest } => {
                self.unwind_to_earliest(earliest).await?;
                Ok(true)
            }
            ProofHistoryStartupAction::WaitForCanonicalEarliest { earliest } => {
                // Can last for days during a re-sync, so log at debug level.
                debug!(
                    target: "reth::taiko::proof_history",
                    earliest,
                    "canonical chain has not reached the proof-history earliest block; waiting for sync"
                );
                Ok(false)
            }
            ProofHistoryStartupAction::WaitForCanonicalLatest { latest, canonical_best } => {
                // Warn, so that a stuck wait stays visible.
                warn!(
                    target: "reth::taiko::proof_history",
                    latest,
                    canonical_best,
                    "canonical chain is behind the stored proof-history head; waiting for the node to catch up before reconciling"
                );
                Ok(false)
            }
        }
    }

    /// Computes the reconciliation action for the current proof-history storage bounds.
    fn startup_action(&self) -> eyre::Result<ProofHistoryStartupAction> {
        let ProofWindowRange { earliest, latest } =
            match self.storage.provider_ro()?.get_proof_window() {
                Ok(window) => window,
                Err(OpProofsStorageError::NoBlocksFound) => {
                    return Ok(ProofHistoryStartupAction::Uninitialized);
                }
                Err(error) => return Err(error.into()),
            };

        proof_history_startup_action(
            earliest,
            latest,
            self.provider.best_block_number()?,
            self.provider.block_hash(earliest.number)?,
            self.provider.block_hash(latest.number)?,
        )
    }

    /// Asks the next start to rebuild proof-history storage whose earliest block `earliest` is no
    /// longer canonical, and returns the error that stops this run.
    fn request_rebuild(&self, earliest: u64) -> eyre::Report {
        match request_proof_history_rebuild(&self.config.storage_path) {
            Ok(()) => eyre!(
                "proof-history earliest stored block {earliest} is no longer canonical; the storage is rebuilt from scratch on the next start"
            ),
            Err(error) => error.wrap_err(format!(
                "proof-history earliest stored block {earliest} is no longer canonical; wipe proof-history storage and restart"
            )),
        }
    }

    /// Unwinds proof-history storage so its latest retained block is the canonical earliest block.
    async fn unwind_to_earliest(&self, earliest: BlockNumHash) -> eyre::Result<()> {
        let latest = self.storage.provider_ro()?.get_latest_block()?.number;
        info!(
            target: "reth::taiko::proof_history",
            latest,
            earliest = earliest.number,
            "unwinding proof-history storage to retained canonical earliest block"
        );

        // `unwind_history` reads only the block number and the parent hash.
        let unwind_to =
            BlockWithParent::new(earliest.hash, BlockNumHash::new(earliest.number + 1, B256::ZERO));

        let storage = self.storage.clone();
        let unwind_task = task::spawn_blocking(move || -> Result<(), OpProofsStorageError> {
            let provider_rw = storage.provider_rw()?;
            provider_rw.unwind_history(unwind_to)?;
            provider_rw.commit()
        });
        blocking_join_result(unwind_task.await, "proof-history unwind worker")??;
        Ok(())
    }

    /// Initializes proof-history storage immediately or waits for the finalized window.
    async fn initialize_or_wait(&self) -> eyre::Result<bool> {
        if self.config.backfill_window_only && !self.finalized_window_start_reached()? {
            return Ok(false);
        }
        let provider = self.provider.clone();
        let storage = self.storage.inner().clone();
        let init_task =
            task::spawn_blocking(move || initialize_proof_history_storage(&provider, storage));
        blocking_join_result(init_task.await, "proof-history init worker")??;
        Ok(true)
    }

    /// Returns whether local execution has reached the finalized window start, so empty storage
    /// may initialize in window-only mode.
    fn finalized_window_start_reached(&self) -> eyre::Result<bool> {
        // Gate on the on-disk best block: current-state initialization anchors there, while the
        // in-memory canonical tip from `provider().best_block_number()` can outpace disk by up to
        // `engine.persistence-threshold` blocks.
        let db_provider = self.provider.database_provider_ro()?;
        let finalized_block = db_provider.last_finalized_block_number()?;
        let executed_head = db_provider.best_block_number()?;

        let start_block =
            finalized_window_start(finalized_block, executed_head, self.config.window);
        if let Some(start_block) = start_block {
            info!(
                target: "reth::taiko::proof_history",
                ?finalized_block,
                executed_head,
                start_block,
                "local execution reached the finalized window start; initializing empty proof-history storage at the on-disk tip, then backfilling the window"
            );
        } else {
            debug!(
                target: "reth::taiko::proof_history",
                ?finalized_block,
                executed_head,
                "waiting for local execution to reach the finalized proof-history window start"
            );
        }
        Ok(start_block.is_some())
    }

    /// Verifies the proof-history database is initialized and safe to prune automatically.
    fn ensure_initialized(&self) -> eyre::Result<()> {
        let ProofWindowRange { earliest, latest } =
            self.storage.provider_ro()?.get_proof_window()?;

        let target_earliest = latest.number.saturating_sub(self.config.window);
        if target_earliest > earliest.number {
            let blocks_to_prune = target_earliest - earliest.number;
            if blocks_to_prune > self.config.max_startup_prune_blocks {
                return Err(eyre!(
                    "configuration requires pruning {} proof-history blocks, which exceeds the safety threshold of {}; raise --proofs-history.max-startup-prune-blocks or restore the previous --proofs-history.window to proceed",
                    blocks_to_prune,
                    self.config.max_startup_prune_blocks
                ));
            }
        }

        Ok(())
    }

    /// Spawns the periodic proof-history pruning task.
    fn spawn_pruner_task(&self) {
        let pruner = Arc::new(
            OpProofStoragePruner::new(
                self.storage.clone(),
                self.provider.clone(),
                self.config.window,
            )
            .with_batch_size(PROOF_HISTORY_PRUNE_BATCH_SIZE),
        );
        let prune_interval = self.config.prune_interval;
        let retention_window = self.config.window;
        let write_lock = self.write_lock.clone();
        let storage = self.storage.clone();
        let provider = self.provider.clone();
        let stored_head_is_canonical = move || -> eyre::Result<bool> {
            let latest = storage.provider_ro()?.get_latest_block()?;
            // The provider also finds replaced blocks on disk above the chain's head.
            Ok(latest.number <= provider.best_block_number()? &&
                provider.block_hash(latest.number)? == Some(latest.hash))
        };

        self.task_executor
            .spawn_critical_with_graceful_shutdown_signal(
                "taiko::proof_history::pruner",
                move |mut signal| Box::pin(async move {
                    info!(
                        target: "reth::taiko::proof_history",
                        window = retention_window,
                        interval_secs = prune_interval.as_secs(),
                        "starting proof-history pruner task"
                    );

                    let mut interval = time::interval(prune_interval);
                    interval.set_missed_tick_behavior(MissedTickBehavior::Delay);

                    loop {
                        tokio::select! {
                            // Checked first, so no prune starts after a shutdown request.
                            biased;
                            _ = &mut signal => {
                                info!(target: "reth::taiko::proof_history", "proof-history pruner task stopped");
                                break;
                            }
                            _ = interval.tick() => {
                                let _write_guard = write_lock.lock().await;
                                // The pruner takes the hash of the new earliest block from the
                                // chain, which must not label the state of a replaced block.
                                let canonical = stored_head_is_canonical();
                                if !matches!(canonical, Ok(true)) {
                                    warn!(target: "reth::taiko::proof_history", ?canonical, "skipped a prune because the stored head is not canonical");
                                    continue;
                                }
                                let pruner = pruner.clone();
                                // Blocking work cannot be aborted: shutdown waits here for the prune,
                                // so no write transaction is torn down.
                                log_prune_join_result(
                                    task::spawn_blocking(move || pruner.run()).await,
                                );
                            }
                        }
                    }
                })
            );
    }

    /// Spawns the guarded proof-history backfill task and returns its wake-up handle.
    fn spawn_sync_task(&self) -> Arc<Notify> {
        let sync_wake = Arc::new(Notify::new());
        let task_wake = sync_wake.clone();
        let task_storage = self.storage.clone();
        let task_provider = self.provider.clone();
        let task_evm_config = self.evm_config.clone();
        let task_write_lock = self.write_lock.clone();

        self.task_executor.spawn_critical_with_graceful_shutdown_signal(
            "taiko::proof_history::sync_loop",
            move |shutdown| {
                Box::pin(async move {
                    Self::sync_loop(
                        shutdown,
                        task_wake,
                        task_storage,
                        task_provider,
                        task_evm_config,
                        task_write_lock,
                    )
                    .await;
                })
            },
        );

        sync_wake
    }

    /// Backfills proof-history only through blocks the node has locally executed.
    ///
    /// Live notifications only wake this loop up; the backfill target is always re-derived from
    /// the node's on-disk executed head, so re-execution never reads unpersisted blocks and a
    /// staged-sync gap is caught up even when no notification arrives.
    async fn sync_loop(
        mut shutdown: GracefulShutdown,
        wake: Arc<Notify>,
        storage: OpProofsStorage<Storage>,
        provider: Node::Provider,
        evm_config: Node::Evm,
        write_lock: Arc<Mutex<()>>,
    ) {
        debug!(target: "reth::taiko::proof_history", "starting proof-history sync loop");

        loop {
            let write_guard = write_lock.lock().await;
            let heads = (|| -> eyre::Result<(u64, u64)> {
                let latest = storage.provider_ro()?.get_latest_block()?.number;
                // The on-disk head, not the in-memory tip.
                let executed_head = provider.database_provider_ro()?.best_block_number()?;
                Ok((latest, executed_head))
            })();
            let (latest, executed_head) = match heads {
                Ok(heads) => heads,
                Err(error) => {
                    error!(target: "reth::taiko::proof_history", ?error, "failed to read proof-history latest block or executed head");
                    drop(write_guard);
                    if Self::sleep_or_shutdown(&mut shutdown, PROOF_HISTORY_POLL_INTERVAL).await {
                        return;
                    }
                    continue;
                }
            };

            let Some(target) = proof_history_sync_target(latest, executed_head) else {
                drop(write_guard);
                tokio::select! {
                    _ = &mut shutdown => {
                        info!(target: "reth::taiko::proof_history", "proof-history sync loop stopped");
                        return;
                    }
                    _ = wake.notified() => {}
                    _ = time::sleep(PROOF_HISTORY_POLL_INTERVAL) => {}
                }
                continue;
            };

            let batch_provider = provider.clone();
            let batch_storage = storage.clone();
            let batch_evm_config = evm_config.clone();
            // Each block write commits independently; if this batch fails part-way through, the
            // next loop rereads `latest` and resumes after the last committed block.
            let batch_task = task::spawn_blocking(move || {
                let collector = LiveTrieCollector::new(
                    batch_evm_config,
                    batch_provider.clone(),
                    &batch_storage,
                );
                Self::process_batch(latest, target, &batch_provider, &collector)
            });
            // Blocking work cannot be aborted: shutdown waits here for the batch and its commits.
            let batch_result = blocking_join_result(batch_task.await, "proof-history batch worker")
                .and_then(|result| result);
            drop(write_guard);

            match batch_result {
                Ok(backfilled_to) => {
                    info!(
                        target: "reth::taiko::proof_history",
                        backfilled_to,
                        head = executed_head,
                        "proof-history backfill batch committed"
                    );
                }
                Err(error) => {
                    error!(target: "reth::taiko::proof_history", ?error, "proof-history batch processing failed");
                    if Self::sleep_or_shutdown(&mut shutdown, PROOF_HISTORY_POLL_INTERVAL).await {
                        return;
                    }
                }
            }

            if Self::sleep_or_shutdown(&mut shutdown, Duration::ZERO).await {
                return;
            }
        }
    }

    /// Sleeps for `duration` unless shutdown is requested first; returns whether to stop.
    async fn sleep_or_shutdown(shutdown: &mut GracefulShutdown, duration: Duration) -> bool {
        tokio::select! {
            biased;
            _ = shutdown => {
                info!(target: "reth::taiko::proof_history", "proof-history sync loop stopped");
                true
            }
            _ = time::sleep(duration) => false,
        }
    }

    /// Processes a bounded batch of canonical blocks into proof-history storage.
    ///
    /// Returns the highest block number processed in this batch.
    fn process_batch(
        start: u64,
        target: u64,
        provider: &Node::Provider,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
    ) -> eyre::Result<u64> {
        let end = start.saturating_add(PROOF_HISTORY_SYNC_BATCH_SIZE).min(target);
        debug!(target: "reth::taiko::proof_history", start, end, "processing proof-history batch");

        for block_num in (start + 1)..=end {
            let block = provider
                .recovered_block(block_num.into(), TransactionVariant::NoHash)?
                .ok_or_else(|| eyre!("missing block {block_num}"))?;
            collector.execute_and_store_block_updates(&block)?;
        }

        Ok(end)
    }

    /// Handles a canonical notification and advances proof-history storage or wakes the backfill.
    async fn handle_notification(
        &self,
        notification: CanonStateNotification<Primitives>,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
        sync_wake: &Notify,
    ) -> eyre::Result<()> {
        let _write_guard = self.write_lock.lock().await;
        let ProofWindowRange { earliest, latest } =
            self.storage.provider_ro()?.get_proof_window()?;

        match &notification {
            CanonStateNotification::Commit { new } => {
                self.handle_chain_committed(new, latest, collector, sync_wake).await?
            }
            CanonStateNotification::Reorg { old, new } => {
                if old.first().number() > latest.number && !new.is_empty() {
                    // Nothing stored is replaced, so the new branch is a plain commit.
                    self.handle_chain_committed(new, latest, collector, sync_wake).await?
                } else {
                    self.handle_chain_reorged(old, new, earliest, latest, collector, sync_wake)
                        .await?
                }
            }
        }

        Ok(())
    }

    /// Handles a canonical chain commit notification.
    async fn handle_chain_committed(
        &self,
        new: &Chain<Primitives>,
        latest: BlockNumHash,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
        sync_wake: &Notify,
    ) -> eyre::Result<()> {
        if new.tip().number() <= latest.number {
            return Ok(());
        }

        let Some(next) = new.blocks().get(&(latest.number + 1)) else {
            // The backfill closes the gap.
            sync_wake.notify_one();
            return Ok(());
        };
        // Staged sync unwound the stored head if the commit builds on another branch. A commit that
        // a queued reorg replaced again does not count, and `process_block` skips it.
        if next.parent_hash() != latest.hash &&
            self.provider.block_hash(next.number())? == Some(next.hash())
        {
            return self.recover_missed_notifications(sync_wake).await;
        }
        for block_number in next.number()..=new.tip().number() {
            self.process_block(block_number, new, collector)?;
        }

        Ok(())
    }

    /// Processes one block from notification trie data when possible, or by execution otherwise.
    fn process_block(
        &self,
        block_number: u64,
        chain: &Chain<Primitives>,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
    ) -> eyre::Result<()> {
        let block = &chain.blocks()[&block_number];
        let should_verify = self.config.verification_interval > 0 &&
            block_number.is_multiple_of(self.config.verification_interval);

        let result = if !should_verify && let Some(trie_data) = chain.trie_data_at(block_number) {
            let SortedTrieData { hashed_state, trie_updates } = trie_data.get();
            collector.store_block_updates(
                block.block_with_parent(),
                (**trie_updates).clone(),
                (**hashed_state).clone(),
            )
        } else {
            collector.execute_and_store_block_updates(block)
        };
        // A reorg can replace a queued block and drop its parent state. Skip such a block and its
        // descendants: the reorg's own notification follows in the queue and stores the new branch.
        if let Err(error) = &result &&
            self.provider.block_hash(block_number)? != Some(block.hash())
        {
            debug!(target: "reth::taiko::proof_history", block_number, %error, "skipped a block that is no longer canonical");
            return Ok(());
        }
        Ok(result?)
    }

    /// Handles a canonical chain reorg notification. An empty `new` chain is a plain revert.
    async fn handle_chain_reorged(
        &self,
        old: &Chain<Primitives>,
        new: &Chain<Primitives>,
        earliest_stored: BlockNumHash,
        latest: BlockNumHash,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
        sync_wake: &Notify,
    ) -> eyre::Result<()> {
        if old.first().number() > latest.number {
            return Ok(());
        }

        // The storage cannot check the fork block, because it keeps no hash for it. The fork block
        // is the stored one if the stored head is on the old branch, or on the new one, which the
        // backfill can store first.
        let has_stored_head = |chain: &Chain<Primitives>| {
            chain.blocks().get(&latest.number).is_some_and(|block| block.hash() == latest.hash)
        };
        if !has_stored_head(old) && !has_stored_head(new) {
            return self.recover_missed_notifications(sync_wake).await;
        }

        ensure_canonical_update_above_earliest(
            if new.is_empty() { "revert" } else { "reorg" },
            earliest_stored,
            BlockNumHash::new(old.first().number(), old.first().hash()),
        )?;

        if !new.is_empty() && old.fork_block() != new.fork_block() {
            return Err(eyre!(
                "proof-history fork blocks do not match: old={:?}, new={:?}",
                old.fork_block(),
                new.fork_block()
            ));
        }

        // A reorg replacing the whole retained window bases at the earliest stored block, which
        // `replace_updates` rejects even though `unwind_history` accepts unwinding one block
        // higher. Route that boundary through the unwind path so the reorg still applies.
        if new.is_empty() || old.first().number() == earliest_stored.number + 1 {
            return self.reorg_by_unwind_and_reprocess(old, new, collector);
        }

        let mut block_updates = Vec::with_capacity(new.len());
        for (block_number, block) in new.blocks() {
            let Some(trie_data) = new.trie_data_at(*block_number) else {
                return self.reorg_by_unwind_and_reprocess(old, new, collector);
            };
            let SortedTrieData { hashed_state, trie_updates } = trie_data.get();
            block_updates.push((
                block.block_with_parent(),
                BlockStateDiff {
                    sorted_trie_updates: (**trie_updates).clone(),
                    sorted_post_state: (**hashed_state).clone(),
                },
            ));
        }

        collector.unwind_and_store_block_updates(block_updates)?;
        Ok(())
    }

    /// Applies a reorg by unwinding the old branch first and reprocessing the new blocks
    /// individually, so each block reads post-unwind parent state instead of stale
    /// old-branch state. Blocks with notification trie data are stored directly; the rest are
    /// re-executed.
    fn reorg_by_unwind_and_reprocess(
        &self,
        old: &Chain<Primitives>,
        new: &Chain<Primitives>,
        collector: &LiveTrieCollector<'_, Node::Evm, Node::Provider, Storage>,
    ) -> eyre::Result<()> {
        collector.unwind_history(old.first().block_with_parent())?;
        for block_number in new.blocks().keys() {
            self.process_block(*block_number, new, collector)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ProofHistoryStartupAction, ensure_canonical_update_above_earliest,
        proof_history_startup_action,
    };
    use alloy_eips::BlockNumHash;
    use alloy_primitives::B256;

    fn hash(byte: u8) -> B256 {
        B256::with_last_byte(byte)
    }

    #[test]
    fn proof_history_update_guard_rejects_reorg_touching_earliest() {
        // The same block at that height means a revert, which would drop the anchor too.
        for old_hash in [hash(11), hash(10)] {
            let error = ensure_canonical_update_above_earliest(
                "reorg",
                BlockNumHash::new(10, hash(10)),
                BlockNumHash::new(10, old_hash),
            )
            .expect_err("replacing earliest must fail closed");

            let message = error.to_string();
            assert!(message.contains("proof-history reorg touches retained earliest block 10"));
            assert!(message.contains("rebuilds proof-history storage"));
        }
    }

    #[test]
    fn proof_history_update_guard_allows_reorg_above_earliest() {
        ensure_canonical_update_above_earliest(
            "reorg",
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(11, hash(11)),
        )
        .expect("reorg after retained earliest should be allowed");
    }

    #[test]
    fn proof_history_startup_action_ready_when_latest_is_canonical() {
        let action = proof_history_startup_action(
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(20, hash(20)),
            20,
            Some(hash(10)),
            Some(hash(20)),
        )
        .expect("canonical latest should be ready");

        assert_eq!(action, ProofHistoryStartupAction::Ready);
    }

    #[test]
    fn proof_history_startup_action_rebuilds_when_earliest_is_noncanonical() {
        // A canonical latest block must not hide it, and a reorged one must not cause an unwind.
        for latest_hash in [hash(20), hash(21)] {
            let action = proof_history_startup_action(
                BlockNumHash::new(10, hash(11)),
                BlockNumHash::new(20, latest_hash),
                20,
                Some(hash(10)),
                Some(hash(20)),
            )
            .unwrap();

            assert_eq!(action, ProofHistoryStartupAction::RebuildRequired { earliest: 10 });
        }
    }

    #[test]
    fn proof_history_startup_action_unwinds_when_latest_mismatches_and_earliest_is_canonical() {
        let action = proof_history_startup_action(
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(20, hash(21)),
            20,
            Some(hash(10)),
            Some(hash(20)),
        )
        .expect("canonical earliest should allow retained-window rewind");

        assert_eq!(
            action,
            ProofHistoryStartupAction::UnwindToEarliest {
                earliest: BlockNumHash::new(10, hash(10))
            }
        );
    }

    #[test]
    fn proof_history_startup_action_waits_when_latest_is_ahead_of_canonical_best() {
        let action = proof_history_startup_action(
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(25, hash(25)),
            20,
            Some(hash(10)),
            None,
        )
        .expect("latest ahead of canonical best should wait for the node to catch up");

        assert_eq!(
            action,
            ProofHistoryStartupAction::WaitForCanonicalLatest { latest: 25, canonical_best: 20 }
        );
    }

    #[test]
    fn proof_history_startup_action_waits_when_canonical_has_not_reached_earliest() {
        let action = proof_history_startup_action(
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(20, hash(20)),
            5,
            None,
            None,
        )
        .expect("canonical chain below stored earliest should wait for sync");

        assert_eq!(action, ProofHistoryStartupAction::WaitForCanonicalEarliest { earliest: 10 });
    }

    #[test]
    fn proof_history_startup_action_errors_when_latest_hash_is_missing_within_canonical_range() {
        // The stored latest height is within the canonical chain, yet the canonical hash lookup
        // returned nothing: a provider inconsistency that waiting cannot repair. Fail closed.
        let error = proof_history_startup_action(
            BlockNumHash::new(10, hash(10)),
            BlockNumHash::new(20, hash(20)),
            20,
            Some(hash(10)),
            None,
        )
        .expect_err("missing canonical hash below best must fail closed");

        assert!(error.to_string().contains("no canonical hash"));
    }
}
