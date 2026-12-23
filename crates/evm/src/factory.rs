use std::sync::LazyLock;

use alloy_evm::{Database, EvmEnv, EvmFactory};
use reth_evm::precompiles::PrecompilesMap;
use reth_revm::{
    Context, Inspector, MainBuilder, MainContext,
    context::{
        BlockEnv, CfgEnv, DBErrorMarker, TxEnv,
        result::{EVMError, HaltReason},
    },
    context_interface::cfg::{GasId, GasParams},
    inspector::NoOpInspector,
    interpreter::interpreter::EthInterpreter,
};

use crate::{
    alloy::{TaikoEvmContext, TaikoEvmWrapper},
    evm::{TaikoEvm, TaikoEvmExtraExecutionCtx},
    precompiles::precompiles_for,
    spec::TaikoSpecId,
    zk_gas::{adapter::ZkGasInspector, operands, schedule::schedule_for},
};
use alethia_reth_primitives::ETNA_BASEFEE_SHARING_PCTG;

/// Returns the fee context every Etna EVM starts with: the fixed base-fee share and no anchor
/// exemption. Earlier forks start without one.
fn etna_fee_context(spec_id: TaikoSpecId) -> Option<TaikoEvmExtraExecutionCtx> {
    spec_id.is_enabled_in(TaikoSpecId::ETNA).then(|| {
        TaikoEvmExtraExecutionCtx::for_anchorless_block(u64::from(ETNA_BASEFEE_SHARING_PCTG))
    })
}

/// Gas that Etna adds to each cold account access and to each access-list address. It is flat
/// because revm learns a code's length only after reading it. A charge by length could run out of
/// gas after the read, which leaves the code in the witness for the price of the access alone.
const ETNA_COLD_ACCOUNT_SURCHARGE: u64 = 2_048;

/// Amsterdam's gas table with [`ETNA_COLD_ACCOUNT_SURCHARGE`].
static ETNA_GAS_PARAMS: LazyLock<GasParams> = LazyLock::new(|| {
    let mut params = GasParams::new_spec(TaikoSpecId::ETNA.into());
    let surcharged = [GasId::cold_account_additional_cost(), GasId::tx_access_list_address_cost()]
        .map(|id| (id, params.get(id) + ETNA_COLD_ACCOUNT_SURCHARGE));
    params.override_gas(surcharged);
    params
});

/// Installs [`ETNA_GAS_PARAMS`] on Etna. Earlier forks keep their gas table.
fn with_etna_gas_params(cfg: CfgEnv<TaikoSpecId>) -> CfgEnv<TaikoSpecId> {
    if cfg.spec.is_enabled_in(TaikoSpecId::ETNA) {
        cfg.with_gas_params(ETNA_GAS_PARAMS.clone())
    } else {
        cfg
    }
}

/// A factory type for creating instances of the Taiko EVM given a certain input.
#[derive(Default, Debug, Clone, Copy)]
pub struct TaikoEvmFactory;

impl EvmFactory for TaikoEvmFactory {
    /// The EVM type that this factory creates.
    type Evm<DB: Database, I: Inspector<TaikoEvmContext<DB>, EthInterpreter>> =
        TaikoEvmWrapper<DB, I, Self::Precompiles>;
    /// Transaction environment.
    type Tx = TxEnv;
    /// EVM error.
    type Error<DBError: DBErrorMarker> = EVMError<DBError>;
    /// Halt reason.
    type HaltReason = HaltReason;
    /// The EVM context for inspectors.
    type Context<DB: Database> = TaikoEvmContext<DB>;
    /// The EVM specification identifier
    type Spec = TaikoSpecId;
    /// Block environment used by the EVM.
    type BlockEnv = BlockEnv;
    /// Precompiles used by the EVM.
    type Precompiles = PrecompilesMap;

    /// Creates a new instance of an EVM.
    fn create_evm<DB: Database>(
        &self,
        db: DB,
        input: EvmEnv<Self::Spec, Self::BlockEnv>,
    ) -> Self::Evm<DB, NoOpInspector> {
        let spec_id = input.cfg_env.spec;
        let schedule = schedule_for(spec_id);
        let mut evm = Context::mainnet()
            .with_cfg(with_etna_gas_params(input.cfg_env))
            .with_block(input.block_env)
            .with_db(db)
            .build_mainnet_with_inspector(ZkGasInspector::new(NoOpInspector {}, None))
            .with_precompiles(PrecompilesMap::from_static(precompiles_for(spec_id)));

        operands::install(evm.instruction.instruction_table_mut(), schedule.is_some());

        let mut evm = TaikoEvm::new(evm).with_zk_gas_schedule(schedule);
        evm.extra_execution_ctx = etna_fee_context(spec_id);
        TaikoEvmWrapper::new(evm, false)
    }

    /// Creates a new instance of an EVM with an inspector.
    fn create_evm_with_inspector<DB: Database, I: Inspector<Self::Context<DB>>>(
        &self,
        db: DB,
        input: EvmEnv<Self::Spec, Self::BlockEnv>,
        inspector: I,
    ) -> Self::Evm<DB, I> {
        let spec_id = input.cfg_env.spec;
        let schedule = schedule_for(spec_id);
        let mut evm = Context::mainnet()
            .with_cfg(with_etna_gas_params(input.cfg_env))
            .with_block(input.block_env)
            .with_db(db)
            .build_mainnet_with_inspector(ZkGasInspector::new(inspector, schedule))
            .with_precompiles(PrecompilesMap::from_static(precompiles_for(spec_id)));

        operands::install(evm.instruction.instruction_table_mut(), schedule.is_some());

        let mut evm = TaikoEvm::new(evm);
        evm.extra_execution_ctx = etna_fee_context(spec_id);
        TaikoEvmWrapper::new(evm, true)
    }
}
