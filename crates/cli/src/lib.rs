#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! CLI entrypoints and command wiring for the Alethia Taiko node.
use std::{path::PathBuf, sync::Arc, time::Duration};

use clap::Parser;
use reth::{
    CliRunner,
    cli::{Cli, Commands},
    prometheus_exporter::install_prometheus_recorder,
};
use reth_cli_commands::launcher::FnLauncher;
use reth_db::DatabaseEnv;
use reth_node_builder::{NodeBuilder, WithLaunchContext};
use tracing::info;

use alethia_reth_block::config::TaikoEvmConfig;
use alethia_reth_chainspec::spec::TaikoChainSpec;
use alethia_reth_node::{
    TaikoNode,
    components::{ProviderTaikoBlockReader, reject_jit_args},
    consensus::validation::TaikoBeaconConsensus,
    proof_history::{
        DEFAULT_PROOF_HISTORY_MAX_STARTUP_PRUNE_BLOCKS,
        DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL, DEFAULT_PROOF_HISTORY_WINDOW,
    },
};
use reth_ethereum::EthPrimitives;
use reth_storage_api::noop::NoopProvider;

use crate::command::{TaikoNodeCommand, disable_state_masking_by_default};

pub mod command;
/// Chain-spec parser implementations for Taiko network names and genesis input.
pub mod parser;

pub use parser::TaikoChainSpecParser;

/// Additional Taiko CLI arguments layered on top of the base CLI.
#[derive(Debug, clap::Args)]
pub struct TaikoCliExtArgs {
    /// Proof-history sidecar configuration.
    #[command(flatten)]
    pub proof_history: TaikoProofHistoryArgs,

    /// Activate Etna at this Unix timestamp on canonical devnet or a Genesis variant of it.
    ///
    /// All fields outside alloc and chain id must match canonical devnet. Zero activates Etna at
    /// genesis.
    #[arg(
        long,
        env = "ALETHIA_RETH_DEVNET_ETNA_TIMESTAMP",
        value_name = "TIMESTAMP",
        help_heading = "Taiko"
    )]
    pub devnet_etna_timestamp: Option<u64>,
}

/// CLI arguments controlling the optional proof-history sidecar.
#[derive(Debug, Clone, clap::Args)]
pub struct TaikoProofHistoryArgs {
    /// Enable proof-history indexing and pruning.
    #[arg(long = "proofs-history", default_value_t = false, help_heading = "Taiko Proof History")]
    pub enabled: bool,

    /// Filesystem path for the proof-history MDBX database.
    #[arg(
        long = "proofs-history.storage-path",
        value_name = "PATH",
        help_heading = "Taiko Proof History"
    )]
    pub storage_path: Option<PathBuf>,

    /// Number of recent blocks retained in proof-history storage.
    #[arg(
        long = "proofs-history.window",
        value_name = "BLOCKS",
        default_value_t = DEFAULT_PROOF_HISTORY_WINDOW,
        help_heading = "Taiko Proof History"
    )]
    pub window: u64,

    /// Delay empty proof-history initialization until the finalized window start is reached,
    /// then initialize at the tip and backfill the retained window from reth changesets.
    #[arg(
        long = "proofs-history.backfill-window-only",
        default_value_t = false,
        help_heading = "Taiko Proof History"
    )]
    pub backfill_window_only: bool,

    /// Wall-clock interval between proof-history prune passes.
    #[arg(
        long = "proofs-history.prune-interval",
        value_name = "DURATION",
        default_value = "15s",
        value_parser = humantime::parse_duration,
        help_heading = "Taiko Proof History"
    )]
    pub prune_interval: Duration,

    /// Block interval between proof-history consistency checks; zero disables verification.
    #[arg(
        long = "proofs-history.verification-interval",
        value_name = "BLOCKS",
        default_value_t = DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL,
        help_heading = "Taiko Proof History"
    )]
    pub verification_interval: u64,

    /// Maximum number of retained blocks startup may prune automatically, e.g. after lowering
    /// the retention window. Startup refuses to prune more than this many blocks.
    #[arg(
        long = "proofs-history.max-startup-prune-blocks",
        value_name = "BLOCKS",
        default_value_t = DEFAULT_PROOF_HISTORY_MAX_STARTUP_PRUNE_BLOCKS,
        help_heading = "Taiko Proof History"
    )]
    pub max_startup_prune_blocks: u64,
}

/// The main alethia-reth cli interface.
#[derive(Debug)]
pub struct TaikoCli {
    /// Wrapped `reth` CLI structure containing parsed commands and global options.
    pub inner: Cli<TaikoChainSpecParser, TaikoCliExtArgs>,
}

impl TaikoCli {
    /// Parsers only the default CLI arguments
    pub fn parse_args() -> Self {
        disable_state_masking_by_default();
        Self { inner: Cli::parse() }
    }

    /// Parsers only the default CLI arguments from the given iterator
    pub fn try_parse_args_from<I, T>(itr: I) -> Result<Self, clap::Error>
    where
        I: IntoIterator<Item = T>,
        T: Into<std::ffi::OsString> + Clone,
    {
        disable_state_masking_by_default();
        Cli::try_parse_from(itr).map(|inner| Self { inner })
    }

    /// Execute the configured cli command.
    ///
    /// This accepts a closure that is used to launch the node via the
    /// [`TaikoNodeCommand`], to ensure that all Taiko related database tables are initialized
    /// before the node is started.
    pub fn run<L, Fut>(mut self, launcher: L) -> eyre::Result<()>
    where
        L: FnOnce(
            WithLaunchContext<NodeBuilder<DatabaseEnv, TaikoChainSpec>>,
            TaikoCliExtArgs,
        ) -> Fut,
        Fut: Future<Output = eyre::Result<()>>,
    {
        let runner = CliRunner::try_default_runtime()?;
        if let Some(chain_spec) = self.inner.command.chain_spec() {
            self.inner.logs.log_file_directory =
                self.inner.logs.log_file_directory.join(chain_spec.inner.chain.to_string());
        }
        if matches!(self.inner.command, Commands::Node(_)) {
            self.inner.logs.apply_node_defaults();
        }
        // Kept alive so that all logs are flushed to disk.
        let _guard = self.inner.logs.init_tracing()?;
        info!(target: "reth::taiko::cli", "Initialized tracing, debug log directory: {}", self.inner.logs.log_file_directory);

        // Install the prometheus recorder to be sure to record all metrics
        let _ = install_prometheus_recorder();
        let rt = runner.runtime();

        let components = |spec: Arc<TaikoChainSpec>| {
            let evm = TaikoEvmConfig::new(spec.clone());
            let block_reader = Arc::new(ProviderTaikoBlockReader(NoopProvider::<
                TaikoChainSpec,
                EthPrimitives,
            >::new(spec.clone())));
            let consensus = Arc::new(TaikoBeaconConsensus::new(spec, block_reader));
            (evm, consensus)
        };
        match self.inner.command {
            Commands::Node(command) => runner.run_command_until_exit(|ctx| {
                TaikoNodeCommand(command).execute(
                    ctx,
                    FnLauncher::new::<TaikoChainSpecParser, TaikoCliExtArgs>(
                        async move |builder, ext| launcher(builder, ext).await,
                    ),
                )
            }),
            Commands::Init(command) => {
                runner.run_blocking_until_ctrl_c(command.execute::<TaikoNode>(rt))
            }
            Commands::InitState(command) => {
                runner.run_blocking_until_ctrl_c(command.execute::<TaikoNode>(rt))
            }
            Commands::Import(command) => {
                runner.run_blocking_until_ctrl_c(command.execute::<TaikoNode, _>(components, rt))
            }
            Commands::ImportEra(command) => {
                runner.run_blocking_until_ctrl_c(command.execute::<TaikoNode>(rt))
            }
            Commands::ExportEra(command) => {
                runner.run_blocking_until_ctrl_c(command.execute::<TaikoNode>(rt))
            }
            Commands::SnapshotManifest(command) => command.execute(),
            Commands::DumpGenesis(command) => runner.run_blocking_until_ctrl_c(command.execute()),
            Commands::Db(command) => {
                runner.run_command_until_exit(|ctx| command.execute::<TaikoNode>(ctx))
            }
            Commands::Download(command) => runner.run_blocking_until_ctrl_c(async move {
                command.execute::<TaikoNode>().await.map(|_| ())
            }),
            Commands::Stage(command) => runner
                .run_command_until_exit(|ctx| command.execute::<TaikoNode, _>(ctx, components)),
            Commands::P2P(command) => runner.run_until_ctrl_c(command.execute::<TaikoNode>()),
            Commands::Config(command) => runner.run_until_ctrl_c(command.execute()),
            Commands::Prune(command) => {
                runner.run_command_until_exit(|ctx| command.execute::<TaikoNode>(ctx))
            }
            Commands::ReExecute(command) => {
                reject_jit_args(&command.jit)?;
                runner.run_until_ctrl_c(command.execute::<TaikoNode>(components, rt))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{path::PathBuf, time::Duration};

    use clap::Parser;
    use reth::{args::EngineArgs, cli::Commands};

    use super::{
        DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL, DEFAULT_PROOF_HISTORY_WINDOW, TaikoCli,
        TaikoCliExtArgs,
    };
    use crate::command::{disable_state_masking_by_default, validate_engine_args};

    #[derive(Debug, Parser)]
    struct TestCli {
        #[command(flatten)]
        ext: TaikoCliExtArgs,
    }

    #[test]
    fn test_parse_devnet_etna_timestamp_flag_preserves_zero() {
        unsafe { std::env::remove_var("ALETHIA_RETH_DEVNET_ETNA_TIMESTAMP") };
        let cli = TestCli::try_parse_from(["alethia-reth"]).expect("default args should parse");
        assert_eq!(cli.ext.devnet_etna_timestamp, None);

        let cli = TestCli::try_parse_from(["alethia-reth", "--devnet-etna-timestamp", "0"])
            .expect("zero timestamp should parse");
        assert_eq!(cli.ext.devnet_etna_timestamp, Some(0));
    }

    #[test]
    fn test_parse_proof_history_flags() {
        let cli = TestCli::try_parse_from([
            "alethia-reth",
            "--proofs-history",
            "--proofs-history.storage-path",
            "/tmp/proofs-history",
            "--proofs-history.window",
            "256",
            "--proofs-history.backfill-window-only",
            "--proofs-history.prune-interval",
            "30s",
            "--proofs-history.verification-interval",
            "16",
            "--proofs-history.max-startup-prune-blocks",
            "5000",
        ])
        .expect("proof-history args should parse");
        let config = cli.ext.proof_history_config().unwrap().expect("the flag enables it");

        assert_eq!(config.storage_path, PathBuf::from("/tmp/proofs-history"));
        assert_eq!(config.window, 256);
        assert!(config.backfill_window_only);
        assert_eq!(config.prune_interval, Duration::from_secs(30));
        assert_eq!(config.verification_interval, 16);
        assert_eq!(config.max_startup_prune_blocks, 5000);
    }

    #[test]
    fn proof_history_defaults_to_off_and_needs_a_storage_path() {
        let cli = TestCli::try_parse_from(["alethia-reth"]).expect("default args should parse");
        assert!(cli.ext.proof_history_config().unwrap().is_none());

        let args = cli.ext.proof_history;
        assert!(!args.backfill_window_only);
        assert_eq!(args.window, DEFAULT_PROOF_HISTORY_WINDOW);
        assert_eq!(args.prune_interval, Duration::from_secs(15));
        assert_eq!(args.verification_interval, DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL);
        // A higher default would let a lowered window silently delete more history at startup.
        assert_eq!(args.max_startup_prune_blocks, 1000);

        let cli = TestCli::try_parse_from(["alethia-reth", "--proofs-history"])
            .expect("the parser accepts the flag alone");
        assert!(cli.ext.proof_history_config().is_err());
    }

    #[test]
    fn state_masking_defaults_to_off() {
        let cli = TaikoCli::try_parse_args_from(["alethia-reth", "node"])
            .expect("node args should parse");
        let Commands::Node(node) = cli.inner.command else { panic!("expected node command") };

        assert_eq!(node.engine.num_state_masking_blocks(), 0);
    }

    #[test]
    fn only_the_node_command_writes_log_files_by_default() {
        // State masking is refused right after logging starts, so no node is launched.
        let node = "node --engine.num-state-masking-blocks 1";
        let node_without_files = format!("{node} --log.file.max-files 0");
        for (command, writes_logs) in
            [(node, true), (&node_without_files, false), ("dump-genesis", false)]
        {
            let dir = tempfile::tempdir().unwrap();
            let logs = ["--chain", "devnet", "--log.file.directory", dir.path().to_str().unwrap()];
            let args = ["alethia-reth"].into_iter().chain(command.split(' ')).chain(logs);
            let cli = TaikoCli::try_parse_args_from(args).expect("args should parse");

            let result = cli.run(async |_, _| Ok(()));

            assert_eq!(result.is_err(), command.starts_with("node"), "{command}: {result:?}");
            assert_eq!(dir.path().join("167001/reth.log").exists(), writes_logs, "{command}");
        }
    }

    #[test]
    fn engine_args_validation_rejects_masking_and_invalid_thresholds() {
        disable_state_masking_by_default();
        let mut engine = EngineArgs { num_state_masking_blocks: 30, ..Default::default() };
        assert!(validate_engine_args(&engine).is_err());

        engine.num_state_masking_blocks = 0;
        assert!(validate_engine_args(&engine).is_ok());

        engine.persistence_threshold = 10;
        engine.persistence_backpressure_threshold = Some(5);
        assert!(validate_engine_args(&engine).is_err());
    }
}
