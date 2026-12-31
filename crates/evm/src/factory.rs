use alethia_reth_primitives::ETNA_BASEFEE_SHARING_PCTG;
use evm2::{
    BaseEvmConfig, Evm, EvmConfig, EvmConfigSelector, EvmFeatures, ExecutionConfig, NoopInspector,
    OpcodeConfig, Precompiles, SpecId, Version, constants::MAX_TX_TOTAL_GAS_LIMIT_AMSTERDAM,
    env::BlockEnv, evm::DynDatabase,
};
use reth_evm_ethereum::EthEvmEnv;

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

impl TaikoEvmFactory {
    /// Combines the selected Taiko instruction table with the caller's runtime gas settings.
    fn execution_config(
        &self,
        spec: TaikoSpecId,
        version: Version,
    ) -> ExecutionConfig<TaikoEvmTypes> {
        let mut version = taiko_version(spec, version);
        // Like revm, resolve markers on every fork; the registry rejects type-4 txs until Unzen.
        if !spec.is_enabled_in(TaikoSpecId::UNZEN) {
            version.features.insert(EvmFeatures::EIP7702);
        }
        ExecutionConfig::for_spec_and_version(spec, version)
    }

    /// Initialize fork-specific state before the first transaction or system call.
    fn configure_evm(&self, evm: &mut Evm<'_, TaikoEvmTypes>) {
        let spec = evm.config_spec_id();
        let meter = schedule_for(spec).map(ZkGasMeter::new);
        if meter.is_some() {
            evm.set_inspector(ZkGasInspector::new(NoopInspector::default()));
        }
        *evm.ext_mut() = TaikoExecutionState {
            context: spec.is_enabled_in(TaikoSpecId::ETNA).then(|| TaikoEvmExtraExecutionCtx {
                base_fee_share_pctg: Some(u64::from(ETNA_BASEFEE_SHARING_PCTG)),
                anchor_nonce: None,
            }),
            meter,
            ..Default::default()
        };
    }

    /// Builds a block or simulation environment with Taiko's fork-specific gas limits.
    pub fn evm_env(
        &self,
        spec: TaikoSpecId,
        block: BlockEnv<TaikoEvmTypes>,
        chain_id: u64,
    ) -> EthEvmEnv<TaikoEvmTypes> {
        let mut version = Version::new(spec.into());
        version.chain_id = chain_id;
        EthEvmEnv::new_with_version(spec, block, taiko_version(spec, version))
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
            taiko_tx_registry(env.spec),
            db,
            Precompiles::base(env.spec.into()),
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
}
