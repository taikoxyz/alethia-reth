//! Factory for Taiko's native evm2 host and fork-specific instruction tables.
use alethia_reth_primitives::ETNA_BASEFEE_SHARING_PCTG;
use evm2::{
    BaseEvmConfig, Evm, EvmConfig, EvmConfigSelector, EvmFeatures, ExecutionConfig, Inspector,
    NoopInspector, OpcodeConfig, SpecId, TxResult, Version,
    constants::MAX_TX_TOTAL_GAS_LIMIT_AMSTERDAM, env::BlockEnv, evm::DynDatabase,
    registry::TxRegistry,
};
use reth_evm_ethereum::{EthEvmEnv, EvmFactory};

use crate::{
    evm::{TaikoEvm, TaikoEvmExtraExecutionCtx, TaikoEvmTypes, TaikoExecutionState},
    handler::taiko_tx_registry,
    spec::TaikoSpecId,
    zk_gas::{adapter::ZkGasInspector, meter::ZkGasMeter, operands, schedule::schedule_for},
};

/// Osaka instructions with Unzen's inactive opcode costs and CREATE2 validation order.
pub struct UnzenConfig;

impl EvmConfig<TaikoEvmTypes> for UnzenConfig {
    /// All other instructions and gas costs follow Osaka.
    const BASE_SPEC_ID: SpecId = SpecId::OSAKA;
    /// Installs the Unzen overrides on a private copy of the Osaka table.
    const OPCODE_CONFIG: &'static OpcodeConfig<TaikoEvmTypes> = &{
        let mut config = OpcodeConfig::base::<Self>();
        operands::install(&mut config);
        config
    };
}

/// Selects a compile-time instruction table from the active Taiko fork.
pub struct TaikoConfigSelector;

impl EvmConfigSelector<TaikoEvmTypes> for TaikoConfigSelector {
    /// Unmodified Ethereum tables for base specifications.
    type Config<const BASE: u32, const CUSTOM: u32> = BaseEvmConfig<BASE>;

    /// Shanghai applies through Shasta. Only Unzen overrides Osaka instructions.
    fn execution_config(spec: TaikoSpecId) -> ExecutionConfig<TaikoEvmTypes> {
        match spec {
            TaikoSpecId::UNZEN => ExecutionConfig::for_config::<UnzenConfig>(),
            TaikoSpecId::ETNA => {
                ExecutionConfig::for_config::<BaseEvmConfig<{ SpecId::AMSTERDAM as u32 }>>()
            }
            TaikoSpecId::GENESIS |
            TaikoSpecId::ONTAKE |
            TaikoSpecId::PACAYA |
            TaikoSpecId::SHASTA => {
                ExecutionConfig::for_config::<BaseEvmConfig<{ SpecId::SHANGHAI as u32 }>>()
            }
        }
    }
}

/// Removes Amsterdam's default combined gas cap for Etna, preserving the 2²⁴ regular gas
/// cap and any nondefault combined limit supplied by a simulation.
fn taiko_version(spec: TaikoSpecId, mut version: Version) -> Version {
    if spec == TaikoSpecId::ETNA && version.tx_total_gas_cap == MAX_TX_TOTAL_GAS_LIMIT_AMSTERDAM {
        version.tx_total_gas_cap = u64::MAX;
    }
    version
}

/// Constructs Taiko EVMs for reth block execution, RPC simulations and replay.
#[derive(Default, Debug, Clone, Copy)]
pub struct TaikoEvmFactory;

impl EvmFactory for TaikoEvmFactory {
    /// Runtime state and Ethereum transaction envelope.
    type Types = TaikoEvmTypes;
    /// Preserves the exact Taiko fork supplied by the chain specification.
    type SpecId = TaikoSpecId;

    /// Maps an Ethereum ruleset to its Taiko equivalent when no chain fork is available.
    /// Shanghai forks share one EVM ruleset. Chain-aware callers pass the exact fork in the env.
    fn spec_id(&self, spec: SpecId) -> Self::SpecId {
        if spec.enables(SpecId::AMSTERDAM) {
            TaikoSpecId::ETNA
        } else if spec.enables(SpecId::OSAKA) {
            TaikoSpecId::UNZEN
        } else {
            TaikoSpecId::PACAYA
        }
    }

    /// Supplies the same Taiko gas limits to RPC estimates and transaction validation.
    fn version(&self, spec: SpecId, chain_id: u64) -> Version {
        let mut version = Version::new(spec);
        version.chain_id = chain_id;
        taiko_version(self.spec_id(spec), version)
    }

    /// Combines the selected Taiko instruction table with the caller's runtime gas settings.
    fn execution_config(
        &self,
        spec: TaikoSpecId,
        version: Version,
    ) -> ExecutionConfig<TaikoEvmTypes> {
        let mut version = taiko_version(spec, version);
        // revm resolved existing delegation markers even on Shanghai. The transaction registry
        // separately rejects authorization envelopes until Unzen.
        if !spec.is_enabled_in(TaikoSpecId::UNZEN) {
            version.features.insert(EvmFeatures::EIP7702);
        }
        ExecutionConfig::for_spec_and_version(spec, version)
    }

    /// Register Ethereum handlers with Taiko's anchor and settlement rules.
    fn tx_registry(&self, spec: TaikoSpecId) -> TxRegistry<TaikoEvmTypes, TxResult<TaikoEvmTypes>> {
        taiko_tx_registry(spec)
    }

    /// Initialize fork-specific state before the first transaction or system call.
    fn configure_evm(&self, evm: &mut Evm<'_, TaikoEvmTypes>) {
        let spec = evm.config_spec_id();
        let meter = schedule_for(spec).map(ZkGasMeter::new);
        if meter.is_some() {
            evm.set_inspector(ZkGasInspector::new(NoopInspector::default()));
        }
        *evm.ext_mut() = TaikoExecutionState {
            context: spec.is_enabled_in(TaikoSpecId::ETNA).then(|| {
                TaikoEvmExtraExecutionCtx::for_anchorless_block(u64::from(
                    ETNA_BASEFEE_SHARING_PCTG,
                ))
            }),
            meter,
            ..Default::default()
        };
    }
}

impl TaikoEvmFactory {
    /// Builds a block or simulation environment with Taiko's fork-specific gas limits.
    pub fn evm_env(
        &self,
        spec: TaikoSpecId,
        block: BlockEnv<TaikoEvmTypes>,
        chain_id: u64,
    ) -> EthEvmEnv<TaikoEvmTypes> {
        EthEvmEnv::new_with_version(spec, block, self.version(spec.into(), chain_id))
    }

    /// Constructs a block-scoped EVM over the supplied database. Each instance owns its meter.
    pub fn create_evm<'a>(
        &self,
        db: impl DynDatabase + 'a,
        env: EthEvmEnv<TaikoEvmTypes>,
    ) -> TaikoEvm<'a> {
        let mut inner = Evm::new_with_execution_config(
            self.execution_config(env.spec, env.version),
            env.spec,
            env.block,
            self.tx_registry(env.spec),
            db,
            self.precompiles(env.spec),
        );
        self.configure_evm(&mut inner);
        // Match evm2's native fiber size. Host calls recurse on this stack even in debug builds.
        #[cfg(feature = "std")]
        let stack = corosensei::stack::DefaultStack::new(16 * 1024 * 1024)
            .expect("failed to reserve the EVM execution stack");
        TaikoEvm {
            inner,
            inspector: None,
            #[cfg(feature = "std")]
            stack,
        }
    }

    /// Creates a tracing EVM with the same Taiko fee policy and proving budget as plain execution.
    pub fn create_evm_with_inspector<'a>(
        &self,
        db: impl DynDatabase + 'a,
        env: EthEvmEnv<TaikoEvmTypes>,
        inspector: impl Inspector<TaikoEvmTypes> + 'static,
    ) -> TaikoEvm<'a> {
        let mut evm = self.create_evm(db, env);
        evm.set_inspector(inspector);
        evm
    }
}
