//! Taiko node command wrapper and execution entrypoint.
use std::{ffi::OsString, fmt, path::PathBuf, sync::Arc};

use alloy_hardforks::EthereumHardforks;
use clap::Parser;
use reth::{
    CliContext,
    args::{DefaultEngineValues, EngineArgs},
    chainspec::EthChainSpec,
    core::version,
};
use reth_cli::chainspec::ChainSpecParser;
use reth_cli_commands::{NodeCommand, launcher::Launcher, node::NoArgs};
use reth_db::mdbx::init_db_for;
use reth_node_builder::{NodeBuilder, NodeConfig};

use alethia_reth_node::{
    chainspec::spec::{TaikoDevnetConfigExt, TaikoExecutorSpec, validate_etna_staking_address},
    proof_history::ProofHistoryConfig,
};

use crate::{TaikoCliExtArgs, tables::TaikoTables};

/// Trait implemented by CLI extensions that can tweak Taiko-specific runtime options.
pub trait TaikoNodeExtArgs {
    /// Returns the configured devnet Unzen activation timestamp override.
    fn devnet_unzen_timestamp(&self) -> u64;

    /// Returns the optional devnet Etna activation timestamp override.
    fn devnet_etna_timestamp(&self) -> Option<u64>;

    /// Returns the configured proof-history sidecar options.
    fn proof_history_config(&self) -> ProofHistoryConfig;
}

impl TaikoNodeExtArgs for NoArgs {
    /// Returns the default devnet Unzen activation timestamp override.
    fn devnet_unzen_timestamp(&self) -> u64 {
        0
    }

    /// Leaves Etna disabled for commands without Taiko options.
    fn devnet_etna_timestamp(&self) -> Option<u64> {
        None
    }

    /// Returns a disabled proof-history configuration for commands without Taiko options.
    fn proof_history_config(&self) -> ProofHistoryConfig {
        ProofHistoryConfig::disabled()
    }
}

impl TaikoNodeExtArgs for TaikoCliExtArgs {
    /// Returns the configured devnet Unzen activation timestamp override.
    fn devnet_unzen_timestamp(&self) -> u64 {
        self.devnet_unzen_timestamp
    }

    /// Returns the optional devnet Etna activation timestamp override.
    fn devnet_etna_timestamp(&self) -> Option<u64> {
        self.devnet_etna_timestamp
    }

    /// Returns proof-history configuration derived from parsed Taiko CLI flags.
    fn proof_history_config(&self) -> ProofHistoryConfig {
        ProofHistoryConfig {
            enabled: self.proof_history.enabled,
            storage_path: self.proof_history.storage_path.clone(),
            window: self.proof_history.window,
            backfill_window_only: self.proof_history.backfill_window_only,
            prune_interval: self.proof_history.prune_interval,
            verification_interval: self.proof_history.verification_interval,
            max_startup_prune_blocks: self.proof_history.max_startup_prune_blocks,
        }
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
pub struct TaikoNodeCommand<C: ChainSpecParser, Ext: clap::Args + fmt::Debug = NoArgs>(
    /// Inner `reth` node command configuration.
    pub Box<NodeCommand<C, Ext>>,
);

impl<C: ChainSpecParser> TaikoNodeCommand<C> {
    /// Parsers only the default CLI arguments
    pub fn parse_args() -> Self {
        disable_state_masking_by_default();
        Self(Box::new(NodeCommand::<C, NoArgs>::parse()))
    }

    /// Parsers only the default [`NodeCommand`] arguments from the given iterator
    pub fn try_parse_args_from<I, T>(itr: I) -> Result<Self, clap::error::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<OsString> + Clone,
    {
        disable_state_masking_by_default();
        NodeCommand::<C, NoArgs>::try_parse_from(itr).map(|inner| Self(Box::new(inner)))
    }
}

impl<C: ChainSpecParser, Ext: clap::Args + fmt::Debug> TaikoNodeCommand<C, Ext> {
    /// Returns the underlying chain being used to run this command
    pub fn chain_spec(&self) -> Option<&Arc<C::ChainSpec>> {
        Some(&self.0.chain)
    }
}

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
    // Apply Taiko-specific devnet Unzen timestamp override if specified.
    if let Some(overridden_chain) =
        chain.as_ref().clone_with_devnet_unzen_timestamp(devnet_unzen_timestamp)
    {
        *chain = Arc::new(overridden_chain);
    }
    apply_devnet_etna_override(chain, devnet_etna_timestamp)?;
    validate_etna_staking_address(chain.as_ref())?;
    Ok(())
}

impl<C, Ext> TaikoNodeCommand<C, Ext>
where
    C: ChainSpecParser,
    C::ChainSpec: EthChainSpec + EthereumHardforks + TaikoDevnetConfigExt + TaikoExecutorSpec,
    Ext: clap::Args + fmt::Debug + TaikoNodeExtArgs,
{
    /// Launches the node
    ///
    /// This transforms the node command into a node config and launches the node using the given
    /// launcher.
    pub async fn execute<L>(self, ctx: CliContext, launcher: L) -> eyre::Result<()>
    where
        L: Launcher<C, Ext>,
    {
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

        // set up node config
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
            ext.devnet_unzen_timestamp(),
            ext.devnet_etna_timestamp(),
        )?;

        let data_dir = node_config.datadir();
        let db_path = data_dir.db();

        // Initialize the database with extra tables for Taiko.
        tracing::info!(target: "reth::taiko::cli", path = ?db_path, "Opening database");
        let database =
            init_db_for::<PathBuf, TaikoTables>(db_path.clone(), self.0.db.database_args())?
                .with_metrics();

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
    fn devnet_etna_override_applies_only_to_the_canonical_devnet() {
        let mut devnet = TAIKO_DEVNET.clone();
        apply_devnet_etna_override(&mut devnet, Some(0)).unwrap();
        assert_eq!(devnet.taiko_fork_activation(TaikoHardfork::Etna), ForkCondition::Timestamp(0));

        // An omitted flag keeps the original spec; a non-devnet chain fails startup.
        let mut devnet = TAIKO_DEVNET.clone();
        apply_devnet_etna_override(&mut devnet, None).unwrap();
        assert!(Arc::ptr_eq(&devnet, &TAIKO_DEVNET));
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
