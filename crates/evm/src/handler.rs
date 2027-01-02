//! Taiko transaction registration, anchor validation and fee settlement.
use alloy_consensus::{Transaction, TxLegacy};
use alloy_primitives::{Address, U256};
use evm2::{
    Evm, EvmFeatures, TxResult,
    env::TxEnvExt,
    ethereum::{self, PreparedTx, TxEnvelope, eip1559, eip2930, eip4844, eip7702, legacy},
    handler::{GasSettlement, TxHandlerHooks},
    interpreter::GasTracker,
    registry::{HandlerResult, TxRegistry, TxRequest, handler},
};

use crate::{
    alloy::TAIKO_GOLDEN_TOUCH_ADDRESS,
    evm::{TaikoEvmExtraExecutionCtx, TaikoEvmTypes},
    factory::ETNA_COLD_ACCOUNT_SURCHARGE,
    spec::TaikoSpecId,
};
pub use alethia_reth_primitives::addresses::get_treasury_address;

/// Native host used by the typed transaction handlers.
type Host<'a> = Evm<'a, TaikoEvmTypes>;

/// Register only the transaction types enabled by the selected Ethereum ruleset.
pub(crate) fn taiko_tx_registry(
    spec: TaikoSpecId,
) -> TxRegistry<TaikoEvmTypes, TxResult<TaikoEvmTypes>> {
    let mut registry = TxRegistry::<TaikoEvmTypes, TxResult<TaikoEvmTypes>>::new();
    registry.register(
        0,
        TxEnvelope::as_legacy,
        handler(
            |req: &mut TxRequest<'_, '_, TaikoEvmTypes, TxLegacy>| {
                if core::mem::take(&mut req.host.ext_mut().unmetered_system_call) {
                    return Ok(None);
                }
                prepare(req, legacy::prepare_with_hooks::<_, TaikoEvmHandler>).map(Some)
            },
            |req, prepared| match prepared {
                Some(tx) => legacy::execute_prepared::<_, TaikoEvmHandler>(req, tx),
                None => execute_unmetered_call(req),
            },
        ),
    );
    /// Give each typed Ethereum handler the same anchor preparation and settlement hooks.
    macro_rules! register {
        ($id:literal, $extract:ident, $module:ident) => {
            registry.register(
                $id,
                TxEnvelope::$extract,
                handler(
                    |req| prepare(req, $module::prepare_with_hooks::<_, TaikoEvmHandler>),
                    $module::execute_prepared::<_, TaikoEvmHandler>,
                ),
            );
        };
    }
    register!(1, as_eip2930, eip2930);
    register!(2, as_eip1559, eip1559);
    if spec.is_enabled_in(TaikoSpecId::UNZEN) {
        register!(3, as_eip4844, eip4844);
        register!(4, as_eip7702, eip7702);
    }
    registry
}

/// Returns whether this is the block's anchor, the only transaction exempt from fees. Only the
/// nonce snapshotted at block start qualifies, so a later Golden Touch transaction pays.
fn is_anchor(host: &Host<'_>, caller: Address, tx: &TxEnvelope) -> bool {
    host.ext().context.as_ref().is_some_and(|ctx| {
        ctx.anchor_nonce == Some(tx.nonce()) &&
            caller == Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS) &&
            tx.to() == Some(get_treasury_address(host.version().chain_id))
    })
}

/// Runs Ethereum transaction preparation with Taiko's anchor fee exemption. The first anchor-shaped
/// transaction of a standalone replay fixes the anchor nonce, as block start does.
fn prepare<Tx>(
    req: &mut TxRequest<'_, '_, TaikoEvmTypes, Tx>,
    prepare_eth: impl FnOnce(&mut TxRequest<'_, '_, TaikoEvmTypes, Tx>) -> HandlerResult<PreparedTx>,
) -> HandlerResult<PreparedTx> {
    let caller = req.tx.signer();
    let host = &mut *req.host;
    if host.ext().standalone {
        if let Some(meter) = host.ext_mut().meter.as_mut() {
            meter.reset_transaction();
        }
        if host.ext().context.is_none() &&
            caller == Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS) &&
            req.envelope.to() == Some(get_treasury_address(host.version().chain_id))
        {
            let nonce = host.read_account_info(&caller)?.map_or(0, |account| account.nonce);
            host.ext_mut().context = Some(TaikoEvmExtraExecutionCtx {
                base_fee_share_pctg: None,
                anchor_nonce: Some(nonce),
            });
        }
    }
    if host.config_spec_id().is_enabled_in(TaikoSpecId::ETNA) {
        // evm2 charges every recipient except the sender at the cold account price.
        let charged = req.envelope.to().is_some_and(|to| to != caller);
        host.ext_mut().recipient_surcharge =
            if charged { u64::from(ETNA_COLD_ACCOUNT_SURCHARGE) } else { 0 };
    }
    if !is_anchor(host, caller, req.envelope) {
        return prepare_eth(req);
    }

    // evm2 checks the maximum fee plus value before the charge hook. The anchor bypasses
    // that balance check only during preparation. Value transfers see the real balance.
    let balance = {
        let mut account = host.state_mut().account(&caller)?;
        let balance = account.balance();
        account.set_balance(U256::MAX);
        balance
    };
    let prepared = prepare_eth(req);
    req.host.state_mut().account(&caller)?.set_balance(balance);
    prepared
}

/// Hook shared by all Ethereum envelope variants. Only legacy anchors avoid gas deductions.
pub struct TaikoEvmHandler;

impl TxHandlerHooks<TaikoEvmTypes> for TaikoEvmHandler {
    /// Keeps Amsterdam's charge for the recipient, which the calldata floor also contains.
    fn adjust_intrinsic_gas(
        host: &mut Host<'_>,
        _tx: &TxEnvelope,
        intrinsic: &mut u64,
        _initial_state_gas: &mut u64,
        floor_gas: &mut u64,
    ) -> HandlerResult<()> {
        let surcharge = host.ext().recipient_surcharge;
        *intrinsic -= surcharge;
        *floor_gas = floor_gas.saturating_sub(surcharge);
        Ok(())
    }

    /// Deduct the effective gas cost unless the sender matches the legacy anchor snapshot.
    fn before_execution(
        host: &mut Host<'_>,
        tx: &TxEnvelope,
        caller: Address,
        upfront_fee: U256,
    ) -> HandlerResult<()> {
        if !is_anchor(host, caller, tx) {
            ethereum::charge_upfront(host, caller, upfront_fee)?;
        }
        Ok(())
    }

    /// Reimburse unused gas and split the base fee on the final charged gas. evm2 excludes the
    /// unused Amsterdam reservoir and accounts for the calldata floor in `tx_gas_used`.
    fn settle_transaction(
        host: &mut Host<'_>,
        tx: &TxEnvelope,
        gas: GasSettlement<TaikoEvmTypes>,
    ) -> HandlerResult<TxResult<TaikoEvmTypes>> {
        if is_anchor(host, gas.caller, tx) {
            // An anchor was never debited and must not be reimbursed. The beneficiary still
            // receives the effective tip, which is zero for the canonical anchor.
            let tip = gas.gas_price.saturating_sub(host.block().basefee);
            let result = ethereum::finalize_gas(host, gas)?;
            if host.feature(EvmFeatures::FEE_CHARGE) {
                let beneficiary = host.block().beneficiary;
                host.state_mut()
                    .account(&beneficiary)?
                    .add_balance(tip * U256::from(result.tx_gas_used()));
            }
            return Ok(result);
        }

        let result = ethereum::default_settle_gas(host, gas)?;
        if host.feature(EvmFeatures::FEE_CHARGE) &&
            let Some(share_pctg) =
                host.ext().context.as_ref().and_then(|context| context.base_fee_share_pctg)
        {
            let fee = host.block().basefee * U256::from(result.tx_gas_used());
            let share = fee.saturating_mul(U256::from(share_pctg)) / U256::from(100);
            let remainder = fee.saturating_sub(share);
            tracing::debug!(target: "taiko_evm", block = %host.block().number, coinbase = %share, treasury = %remainder, "Sharing base fee");
            let beneficiary = host.block().beneficiary;
            host.state_mut().account(&beneficiary)?.add_balance(share);
            // A zero credit would introduce an extra read into Etna's block access list.
            if !remainder.is_zero() || !host.config_spec_id().is_enabled_in(TaikoSpecId::ETNA) {
                let treasury = get_treasury_address(host.version().chain_id);
                host.state_mut().account(&treasury)?.add_balance(remainder);
            }
        }
        Ok(result)
    }
}

/// Executes the Etna block-start message inside evm2's transaction lifecycle so that finalization
/// and rollback include all reads, without the reservoir evm2's ordinary system calls add.
fn execute_unmetered_call(
    req: TxRequest<'_, '_, TaikoEvmTypes, TxLegacy>,
) -> HandlerResult<TxResult<TaikoEvmTypes>> {
    let host = req.host;
    let caller = req.tx.signer();
    let tx = req.tx.inner();
    ethereum::warm_base_accounts(host, tx.to);
    host.state_mut().prewarm(&caller);
    *host.tx_env_mut() = TxEnvExt {
        origin: caller,
        chain_id: U256::from(host.version().chain_id),
        ..Default::default()
    };
    let mut gas = GasTracker::new_with_execution_gas_and_reservoir(tx.gas_limit, 0);
    let frame =
        ethereum::prepare_initial_frame(host, caller, 0, tx.to, &tx.input, U256::ZERO, &mut gas)?;
    let result = ethereum::execute_initial_frame(host, frame, &mut gas, tx.gas_limit, 0)?;
    ethereum::finalize_gas(
        host,
        GasSettlement {
            caller,
            gas_price: U256::ZERO,
            gas_limit: tx.gas_limit,
            floor_gas: 0,
            initial_state_gas: 0,
            result,
        },
    )
}
