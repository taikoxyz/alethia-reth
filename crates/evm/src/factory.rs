use alethia_reth_primitives::ETNA_BASEFEE_SHARING_PCTG;
use evm2::{
    BaseEvmConfig, Evm, EvmConfig, EvmConfigSelector, EvmFeatures, ExecutionConfig, NoopInspector,
    OpcodeConfig, SpecId, Version, constants::MAX_TX_TOTAL_GAS_LIMIT_AMSTERDAM, env::BlockEnv,
    evm::DynDatabase, version::GasId,
};
use reth_evm_ethereum::EthEvmEnv;

use crate::{
    evm::{TaikoEvm, TaikoEvmExtraExecutionCtx, TaikoEvmTypes, TaikoExecutionState},
    handler::taiko_tx_registry,
    precompiles::precompiles_for,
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

/// Gas that Etna adds to each cold account access and to each access-list address. It is flat
/// because evm2 learns a code's length only after reading it. A charge by length could run out of
/// gas after the read, which leaves the code in the witness for the price of the access alone.
const ETNA_COLD_ACCOUNT_SURCHARGE: u32 = 2_048;

/// Amsterdam's price for a cold account, on top of the warm access price.
pub(crate) const AMSTERDAM_COLD_ACCOUNT_GAS: u32 = 2_900;

/// Etna's price for a cold account, on top of the warm access price.
pub(crate) const ETNA_COLD_ACCOUNT_GAS: u32 =
    AMSTERDAM_COLD_ACCOUNT_GAS + ETNA_COLD_ACCOUNT_SURCHARGE;

/// Etna's price for an access-list address. Amsterdam's is 4,180.
const ETNA_ACCESS_LIST_ADDRESS_GAS: u32 = 4_180 + ETNA_COLD_ACCOUNT_SURCHARGE;

/// Raises Etna's access-list price and removes Amsterdam's default combined gas cap, preserving
/// the 2²⁴ regular gas cap and any nondefault combined limit supplied by a simulation.
fn taiko_version(spec: TaikoSpecId, mut version: Version) -> Version {
    if spec == TaikoSpecId::ETNA {
        version.gas_params.set(GasId::TxAccessListAddressCost, ETNA_ACCESS_LIST_ADDRESS_GAS);
        if version.tx_total_gas_cap == MAX_TX_TOTAL_GAS_LIMIT_AMSTERDAM {
            version.tx_total_gas_cap = u64::MAX;
        }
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
        // `evm_env` keeps Amsterdam's price because the transaction pool charges the recipient at
        // it, as transaction preparation does.
        if spec.is_enabled_in(TaikoSpecId::ETNA) {
            version.gas_params.set(GasId::ColdAccountAdditionalCost, ETNA_COLD_ACCOUNT_GAS);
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
            precompiles_for(env.spec),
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
