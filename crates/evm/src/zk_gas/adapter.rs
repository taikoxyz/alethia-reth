//! Unzen zk gas metering shared by production execution and user inspectors.
//!
//! evm2 dispatches a child inside its parent's CALL or CREATE instruction. Charge the wrapper
//! when dispatch starts, before the child runs. All other steps, including CALL and CREATE
//! failures before dispatch, pay the measured gas delta at the end of the instruction.

use alloy_primitives::{Address, Bytes, Log, U256};
use evm2::{
    AnyError, Evm, ExecutionError, Inspector,
    bytecode::Bytecode,
    interpreter::{InstrStop, Interpreter, Message, MessageResult, op},
    registry::HandlerError,
};

use super::{
    meter::{ZkGasMeter, ZkGasOutcome, is_spawn_opcode},
    operands::StepOperands,
};
use crate::evm::TaikoEvmTypes;

/// Display text shared by the EVM and block executor for zk gas exhaustion.
pub const ZK_GAS_LIMIT_ERR: &str = "zk gas limit exceeded";

/// Signals that the current transaction cannot fit in the block's remaining zk gas budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZkGasLimitExceeded;

impl ZkGasLimitExceeded {
    /// Only a meter abort permits block truncation. Inspectors can report unrelated fatal errors.
    pub fn matches(error: &HandlerError) -> bool {
        matches!(error, HandlerError::Fatal(err) if err.downcast_ref::<Self>().is_some())
    }
}

impl std::fmt::Display for ZkGasLimitExceeded {
    /// Preserves the error text exposed to callers.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(ZK_GAS_LIMIT_ERR)
    }
}

impl std::error::Error for ZkGasLimitExceeded {}

/// Meters execution against the host's block meter and forwards inspection hooks to the caller.
pub struct ZkGasInspector<I> {
    /// Caller-supplied inspector, or evm2's no-op inspector during plain execution.
    inner: I,
    /// A dispatch consumes its parent's pending step before any child starts a step.
    pending: Option<PendingStep>,
    /// A call overridden by the inner inspector returns immediately without running a precompile.
    call_overridden: bool,
}

impl<I> ZkGasInspector<I> {
    /// Starts a fresh transaction's step bookkeeping without resetting the host's meter.
    pub const fn new(inner: I) -> Self {
        Self { inner, pending: None, call_overridden: false }
    }

    /// Exposes the inspector's observations after execution.
    pub const fn inner(&self) -> &I {
        &self.inner
    }

    /// Lets a caller update its inspector between transactions.
    pub fn inner_mut(&mut self) -> &mut I {
        &mut self.inner
    }

    /// Charges a dispatched wrapper before allowing the child to enter any inspector or host hook.
    /// Top-level messages have no pending opcode.
    fn charge_spawn(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) -> bool {
        let Some(step) = self.pending.take() else {
            return true;
        };
        debug_assert!(is_spawn_opcode(step.opcode));
        let gas_after = interp.gas().remaining();
        if let Some(meter) = interp.host().ext_mut().meter.as_mut() &&
            step.charge(meter, gas_after, true).is_err()
        {
            abort(interp);
            return false;
        }
        true
    }
}

impl<I: Inspector<TaikoEvmTypes>> ZkGasInspector<I> {
    /// Restores gas before the inspector sees the halt. Finishing the step here lets ordinary
    /// steps avoid saving state across the recovery call.
    #[cold]
    fn finish_halted_step(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        stop: InstrStop,
    ) {
        if stop.is_out_of_gas() &&
            stop != InstrStop::OutOfGas &&
            let Some(step) = &self.pending
        {
            step.operands.restore_halt_gas(interp, step.opcode, step.gas_before, stop);
        }
        self.finish_step(interp);
    }

    /// Clears the pending step, forwards the callback, and charges the step if it was pending.
    #[inline(always)]
    fn finish_step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        let step = self.pending.take();
        self.inner.step_end(interp);
        let Some(step) = step else {
            return;
        };
        let gas_after = interp.gas().remaining();
        if let Some(meter) = interp.host().ext_mut().meter.as_mut() &&
            step.charge(meter, gas_after, false).is_err()
        {
            abort(interp);
        }
    }
}

/// Raises an execution error that cannot be caught by a parent CALL.
#[cold]
fn abort(interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
    let stop = interp.fail(ExecutionError::Fatal(AnyError::new(ZkGasLimitExceeded)));
    interp.set_stop(stop);
}

impl<I: Inspector<TaikoEvmTypes>> Inspector<TaikoEvmTypes> for ZkGasInspector<I> {
    /// Exposes the newly entered frame to the caller.
    fn initialize_interp(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        self.inner.initialize_interp(interp);
    }

    /// Saves the instruction and its available gas before any execution or inspector changes.
    fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        let step = self.pending.insert(PendingStep {
            opcode: interp.opcode(),
            gas_before: interp.gas().remaining(),
            operands: StepOperands::default(),
            #[cfg(any(test, feature = "zk-gas-trace"))]
            depth: usize::from(interp.message().depth) + 1,
            #[cfg(any(test, feature = "zk-gas-trace"))]
            pc: interp.pc(),
        });
        step.operands.capture(interp);
        self.inner.step(interp);
        // evm2 skips step_end if the inspector stops before dispatch. The next callback may
        // already belong to the parent frame or another top-level message.
        if interp.result().is_err() {
            self.pending = None;
        }
    }

    /// Charges the completed step unless a dispatch hook already charged it.
    fn step_end(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        if let Err(stop) = interp.result() {
            self.finish_halted_step(interp, stop);
        } else {
            self.finish_step(interp);
        }
    }

    /// Forwards the log while its emitting frame is still active.
    fn log(&mut self, log: &Log, host: &mut Evm<'_, TaikoEvmTypes>) {
        self.inner.log(log, host);
    }

    /// Applies the wrapper estimate before the inner inspector can override a call.
    fn call(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        message: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        if !self.charge_spawn(interp) {
            return None;
        }
        let result = self.inner.call(interp, message);
        self.call_overridden = result.is_some();
        result
    }

    /// Accounts for native work before the caller can rewrite the result of a precompile.
    fn call_end(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        message: &Message<TaikoEvmTypes>,
        result: &mut MessageResult<TaikoEvmTypes>,
    ) {
        let target = message.call_target;
        let mut exceeded = false;
        if !std::mem::take(&mut self.call_overridden) &&
            matches!(
                result.stop,
                InstrStop::Return |
                    InstrStop::Revert |
                    InstrStop::PrecompileOOG |
                    InstrStop::PrecompileError
            ) &&
            interp.host().precompiles().contains(&target) &&
            let Some(meter) = interp.host().ext_mut().meter.as_mut()
        {
            let left = result.gas.remaining();
            #[cfg(any(test, feature = "zk-gas-trace"))]
            let before = meter.tx_zk_gas_used();
            let charge = meter.charge_precompile(&target, message.gas_limit.saturating_sub(left));
            #[cfg(any(test, feature = "zk-gas-trace"))]
            if meter.is_tracing() {
                meter.trace_precompile(
                    target,
                    message.gas_limit,
                    left,
                    !result.stop.is_halt(),
                    before,
                    charge,
                );
            }
            exceeded = charge.is_err();
        }
        self.inner.call_end(interp, message, result);
        if exceeded {
            abort(interp);
        }
    }

    /// Applies the wrapper estimate before initcode or a creation override runs.
    fn create(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        message: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        if !self.charge_spawn(interp) {
            return None;
        }
        let result = self.inner.create(interp, message);
        // Unzen executes the padding STOP for empty initcode. evm2 would skip that frame.
        // Keep the original input and the address already derived from it, including for CREATE2.
        if result.is_none() && message.code.is_empty() {
            message.code = Bytecode::new_legacy(Bytes::from_static(&[op::STOP]));
        }
        result
    }

    /// Forwards the result after initcode execution.
    fn create_end(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        message: &Message<TaikoEvmTypes>,
        result: &mut MessageResult<TaikoEvmTypes>,
    ) {
        self.inner.create_end(interp, message, result);
    }

    /// Forwards balance transfers caused by SELFDESTRUCT.
    fn selfdestruct(
        &mut self,
        contract: &Address,
        target: &Address,
        value: &U256,
        host: &mut Evm<'_, TaikoEvmTypes>,
    ) {
        self.inner.selfdestruct(contract, target, value, host);
    }
}

/// Pre-instruction state consumed once by either a dispatch hook or the end of the step.
struct PendingStep {
    /// Opcode byte as seen before execution.
    opcode: u8,
    /// Remaining EVM gas before the static charge.
    gas_before: u64,
    /// Operands needed to recover gas paid before a non-basic out-of-gas halt.
    operands: StepOperands,
    /// One-based call depth in the shared trace format.
    #[cfg(any(test, feature = "zk-gas-trace"))]
    depth: usize,
    /// Byte offset of the opcode in the executing contract.
    #[cfg(any(test, feature = "zk-gas-trace"))]
    pc: usize,
}

impl PendingStep {
    /// Charges the active schedule and reports accepted or rejected work to the trace sink.
    fn charge(
        self,
        meter: &mut ZkGasMeter<'_>,
        gas_after: u64,
        spawned: bool,
    ) -> Result<(), ZkGasOutcome> {
        #[cfg(any(test, feature = "zk-gas-trace"))]
        let before = meter.tx_zk_gas_used();
        let charge = if spawned {
            meter.charge_spawn_opcode(self.opcode)
        } else {
            meter.charge_step(self.opcode, self.gas_before, gas_after)
        };
        #[cfg(any(test, feature = "zk-gas-trace"))]
        if meter.is_tracing() {
            meter.trace_step(
                self.depth,
                self.pc,
                self.opcode,
                self.gas_before,
                gas_after,
                spawned,
                before,
                charge,
            );
        }
        charge
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        alloy::TaikoZkGasEvm, factory::TaikoEvmFactory, spec::TaikoSpecId,
        zk_gas::unzen::UNZEN_ZK_GAS_SCHEDULE,
    };
    use evm2::{
        Version,
        evm::InMemoryDB,
        interpreter::{Host, MessageExt},
    };
    use reth_evm_ethereum::EthEvmEnv;

    #[test]
    fn reset_transaction_clears_meter_and_step_bookkeeping() {
        struct StopAtPop;

        impl Inspector<TaikoEvmTypes> for StopAtPop {
            fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
                if interp.opcode() == op::POP {
                    interp.set_stop(InstrStop::Revert);
                }
            }
        }

        let spec = TaikoSpecId::UNZEN;
        let mut evm = TaikoEvmFactory.create_evm(
            InMemoryDB::default(),
            EthEvmEnv { spec, version: Version::new(spec.into()), block: Default::default() },
        );
        // Keep the same adapter across both messages, including the early stop during step.
        evm.inner.set_inspector(ZkGasInspector::new(StopAtPop));
        for _ in 0..2 {
            let mut message = MessageExt {
                code: Bytecode::new_legacy(Bytes::from_static(&[op::PUSH0, op::POP])),
                gas_limit: 100_000,
                ..Default::default()
            };
            assert_eq!(evm.execute_message(&mut message).unwrap().stop, InstrStop::Revert);
            assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), 26); // PUSH0 only
            evm.reset_transaction_zk_gas();
            assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), 0);
        }
    }

    #[test]
    fn charge_finished_step_uses_active_meter_schedule_for_spawn_estimate() {
        let mut meter = ZkGasMeter::new(&UNZEN_ZK_GAS_SCHEDULE);
        let step = PendingStep {
            opcode: 0xf0,
            gas_before: 10,
            operands: StepOperands::default(),
            depth: 1,
            pc: 0,
        };
        step.charge(&mut meter, 9, true).expect("spawn estimate should fit");

        assert_eq!(
            meter.tx_zk_gas_used(),
            UNZEN_ZK_GAS_SCHEDULE.spawn_estimates.create *
                u64::from(UNZEN_ZK_GAS_SCHEDULE.opcode_multipliers[0xf0])
        );
    }
}
