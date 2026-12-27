//! Taiko node command wrapper and execution entrypoint.
use std::sync::Arc;

use reth::{
    CliContext,
    args::{DefaultEngineValues, EngineArgs},
    chainspec::EthChainSpec,
    core::version,
};
use reth_cli_commands::{NodeCommand, launcher::Launcher};
use reth_db::mdbx::init_db;
use reth_node_builder::{NodeBuilder, NodeConfig};

use alethia_reth_node::{
    chainspec::spec::{TaikoDevnetConfigExt, TaikoExecutorSpec, validate_etna_staking_address},
    db::model::Tables,
    proof_history::ProofHistoryConfig,
};

use crate::{TaikoChainSpecParser, TaikoCliExtArgs};

impl TaikoCliExtArgs {
    /// Returns the proof-history configuration, or `None` without `--proofs-history`. Fails when
    /// the flag lacks a storage path.
    pub fn proof_history_config(&self) -> eyre::Result<Option<ProofHistoryConfig>> {
        let args = &self.proof_history;
        if !args.enabled {
            return Ok(None);
        }
        let storage_path = args.storage_path.clone().ok_or_else(|| {
            eyre::eyre!("proof-history storage path is required when proof history is enabled")
        })?;
        Ok(Some(ProofHistoryConfig {
            storage_path,
            window: args.window,
            backfill_window_only: args.backfill_window_only,
            prune_interval: args.prune_interval,
            verification_interval: args.verification_interval,
            max_startup_prune_blocks: args.max_startup_prune_blocks,
        }))
    }
}

/// Defaults reth state masking to zero before clap reads the global engine defaults.
///
/// An already-initialized global is ignored here: [`validate_engine_args`] still rejects a nonzero
/// value at launch.
pub(crate) fn disable_state_masking_by_default() {
    let _ = DefaultEngineValues::default().with_num_state_masking_blocks(0).try_init();
}

/// Validates the engine arguments at launch: refuses state masking, which alethia-reth does not
/// support, then runs reth's own cross-field checks, as reth's `node` command does.
pub(crate) fn validate_engine_args(engine: &EngineArgs) -> eyre::Result<()> {
    eyre::ensure!(
        engine.num_state_masking_blocks() == 0,
        "--engine.num-state-masking-blocks (or RETH_ENGINE_NUM_STATE_MASKING_BLOCKS) must be 0 on alethia-reth: state masking is not supported"
    );
    engine.validate()
}

/// Wrapper around `reth` `NodeCommand` that injects Taiko DB initialization and overrides.
#[derive(Debug)]
pub struct TaikoNodeCommand(
    /// Inner `reth` node command configuration.
    pub Box<NodeCommand<TaikoChainSpecParser, TaikoCliExtArgs>>,
);

/// Applies `--devnet-etna-timestamp` to `chain`, failing startup on any chain other than Taiko
/// devnet or a variant of it that differs only in alloc and chain id.
fn apply_devnet_etna_override<S: TaikoDevnetConfigExt>(
    chain: &mut Arc<S>,
    timestamp: Option<u64>,
) -> eyre::Result<()> {
    let Some(timestamp) = timestamp else { return Ok(()) };
    let overridden = chain.clone_with_devnet_etna_timestamp(timestamp).ok_or_else(|| {
        eyre::eyre!(
            "--devnet-etna-timestamp (ALETHIA_RETH_DEVNET_ETNA_TIMESTAMP) {timestamp} requires \
             the canonical Taiko devnet genesis, or a variant that differs only in alloc and \
             chain id"
        )
    })?;
    *chain = Arc::new(overridden);
    Ok(())
}

/// Prepares the chain spec for startup: applies the devnet overrides, then refuses a chain that
/// schedules Etna without a built-in `EtnaStaking` proxy address.
fn prepare_chain_spec<S: TaikoDevnetConfigExt + TaikoExecutorSpec + EthChainSpec>(
    chain: &mut Arc<S>,
    devnet_unzen_timestamp: u64,
    devnet_etna_timestamp: Option<u64>,
) -> eyre::Result<()> {
    if devnet_unzen_timestamp != 0 && devnet_etna_timestamp.is_some() {
        eyre::bail!("--devnet-unzen-timestamp and --devnet-etna-timestamp cannot be combined");
    }
    if let Some(overridden_chain) =
        chain.as_ref().clone_with_devnet_unzen_timestamp(devnet_unzen_timestamp)
    {
        *chain = Arc::new(overridden_chain);
    }
    apply_devnet_etna_override(chain, devnet_etna_timestamp)?;
    validate_etna_staking_address(chain.as_ref())?;
    Ok(())
}

impl TaikoNodeCommand {
    /// Opens the database with reth's and Taiko's tables and launches the node with `launcher`.
    pub async fn execute(
        self,
        ctx: CliContext,
        launcher: impl Launcher<TaikoChainSpecParser, TaikoCliExtArgs>,
    ) -> eyre::Result<()> {
        tracing::info!(target: "reth::taiko::cli", version = ?version::version_metadata().short_version, "Starting alethia-reth");

        let NodeCommand {
            datadir,
            config,
            chain,
            metrics,
            instance,
            with_unused_ports,
            network,
            rpc,
            txpool,
            builder,
            debug,
            db,
            dev,
            pruning,
            ext,
            engine,
            era,
            static_files,
            storage,
            jit,
        } = *self.0;

        validate_engine_args(&engine)?;

        let mut node_config = NodeConfig {
            datadir,
            config,
            chain,
            metrics,
            instance,
            network,
            rpc,
            txpool,
            builder,
            debug,
            db,
            dev,
            pruning,
            engine,
            era,
            static_files,
            storage,
            jit,
        };

        prepare_chain_spec(
            &mut node_config.chain,
            ext.devnet_unzen_timestamp,
            ext.devnet_etna_timestamp,
        )?;

        let data_dir = node_config.datadir();
        let db_path = data_dir.db();

        tracing::info!(target: "reth::taiko::cli", path = ?db_path, "Opening database");
        let mut database = init_db(&db_path, self.0.db.database_args())?;
        database.create_and_track_tables_for::<Tables>()?;
        let database = database.with_metrics();

        if with_unused_ports {
            node_config = node_config.with_unused_ports();
        }

        let builder = NodeBuilder::new(node_config)
            .with_database(database)
            .with_launch_context(ctx.task_executor);

        launcher.entrypoint(builder, ext).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use alethia_reth_node::chainspec::{
        TAIKO_DEVNET, TAIKO_MAINNET,
        hardfork::TaikoHardfork,
        spec::{MissingEtnaStakingAddress, TaikoChainSpec, TaikoExecutorSpec},
    };
    use alloy_hardforks::ForkCondition;
    use reth::chainspec::EthChainSpec;

    use super::{apply_devnet_etna_override, prepare_chain_spec};

    /// Parses canonical devnet's genesis relabelled with `chain_id`, as `--chain <file>` does.
    fn devnet_genesis_with_chain_id(chain_id: u64) -> Arc<TaikoChainSpec> {
        let mut genesis = TAIKO_DEVNET.genesis().clone();
        genesis.config.chain_id = chain_id;
        Arc::new(TaikoChainSpec::from(genesis))
    }

    #[test]
    fn devnet_etna_override_fails_on_other_chains() {
        let mut mainnet = TAIKO_MAINNET.clone();
        assert!(apply_devnet_etna_override(&mut mainnet, Some(0)).is_err());
        assert!(Arc::ptr_eq(&mainnet, &TAIKO_MAINNET));
    }

    #[test]
    fn startup_refuses_etna_without_a_staking_address() {
        let mut devnet = TAIKO_DEVNET.clone();
        prepare_chain_spec(&mut devnet, 0, Some(0)).unwrap();
        let mut custom = devnet_genesis_with_chain_id(167_100);
        prepare_chain_spec(&mut custom, 0, Some(0)).unwrap();
        assert!(custom.is_etna_active(0));
        // The devnet override keeps the genesis chain id, so these ids still lack an address.
        for chain_id in [167_000, 167_013] {
            let mut relabelled = devnet_genesis_with_chain_id(chain_id);
            let err = prepare_chain_spec(&mut relabelled, 0, Some(0)).unwrap_err();
            assert_eq!(err.downcast_ref(), Some(&MissingEtnaStakingAddress { chain_id }));
        }
        let mut mainnet = TAIKO_MAINNET.clone();
        prepare_chain_spec(&mut mainnet, 0, None).unwrap();

        let mut scheduled = TAIKO_MAINNET.as_ref().clone();
        scheduled.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(0));
        let mut scheduled = Arc::new(scheduled);
        let err = prepare_chain_spec(&mut scheduled, 0, None).unwrap_err();
        assert!(err.to_string().contains("EtnaStaking"), "{err}");
    }

    #[test]
    fn devnet_unzen_and_etna_overrides_cannot_be_combined() {
        // Rejected before either override runs, so an alloc-only genesis cannot drop the Unzen one.
        let mut devnet = TAIKO_DEVNET.clone();
        assert!(prepare_chain_spec(&mut devnet, 42, Some(0)).is_err());
        assert!(Arc::ptr_eq(&devnet, &TAIKO_DEVNET));
        prepare_chain_spec(&mut devnet, 42, None).unwrap();
        assert_eq!(
            devnet.taiko_fork_activation(TaikoHardfork::Unzen),
            ForkCondition::Timestamp(42)
        );
    }
}
