//! Interpreter-side zk gas metering used by the production no-inspector path.

use reth_revm::{
    context::{ContextError, ContextTr},
    interpreter::{
        GasTable, Interpreter, InterpreterAction,
        instructions::InstructionTable,
        interpreter::EthInterpreter,
        interpreter_types::{Jumps, LoopControl},
    },
};

use super::{
    adapter::ZK_GAS_LIMIT_ERR,
    meter::{ZkGasMeter, ZkGasOutcome, is_spawn_opcode},
};
#[cfg(any(test, feature = "zk-gas-trace"))]
use reth_revm::context::JournalTr;

/// Runs the interpreter loop while charging zk gas directly in the production path.
///
/// Mirrors revm's `Interpreter::run_plain` control flow — every step signals loop exit through
/// its `Err(InstructionResult)` — with one deliberate difference: an exceptional halt is
/// materialized *before* the step's zk gas charge instead of after the loop.
/// [`Interpreter::halt`] spends all remaining gas for `OutOfGas` results, and that forfeited
/// gas is part of the step's consensus charge: pre-2.4.0 revm called `halt_oog()` (spend-all)
/// inside `step` itself, taiko-geth's zk mirror follows that reference behavior, and these
/// totals feed `header.difficulty` on Unzen. revm's inspected loop materializes the halt
/// before `step_end` for the same reason, which keeps [`super::adapter::ZkGasInspector`]'s
/// measurements identical to this loop's.
#[inline]
pub(crate) fn run_metered_plain<CTX: ContextTr>(
    context: &mut CTX,
    interpreter: &mut Interpreter<EthInterpreter>,
    instruction_table: &InstructionTable<EthInterpreter, CTX>,
    gas_table: &GasTable,
    #[cfg(not(feature = "unzen-guard"))] meter: &mut ZkGasMeter<'static>,
    #[cfg(feature = "unzen-guard")] mut meter: Option<&mut ZkGasMeter<'static>>,
    #[cfg(feature = "unzen-guard")] mut observe: impl FnMut(&Interpreter<EthInterpreter>, &CTX),
) -> InterpreterAction {
    loop {
        #[cfg(feature = "unzen-guard")]
        observe(interpreter, context);
        let opcode = interpreter.bytecode.opcode();
        let gas_before = interpreter.gas.remaining();
        // Test-only trace hook: the step's depth, pc and the in-flight zk gas before its charge.
        #[cfg(all(any(test, feature = "zk-gas-trace"), not(feature = "unzen-guard")))]
        let trace_pre = meter.is_tracing().then(|| {
            (context.journal_ref().depth(), interpreter.bytecode.pc(), meter.tx_zk_gas_used())
        });
        #[cfg(all(any(test, feature = "zk-gas-trace"), feature = "unzen-guard"))]
        let trace_pre = meter.as_deref().filter(|m| m.is_tracing()).map(|meter| {
            (context.journal_ref().depth(), interpreter.bytecode.pc(), meter.tx_zk_gas_used())
        });

        let step_result = interpreter.step(instruction_table, gas_table, context);

        // Materialize an exceptional halt before charging so the `OutOfGas` spend-all is
        // reflected in the measured step gas (see the function docs).
        if let Err(result) = step_result &&
            interpreter.bytecode.action().is_none()
        {
            interpreter.halt(result);
        }

        // Shadow collection can run before a fork installs the consensus meter.
        #[cfg(feature = "unzen-guard")]
        let Some(meter) = meter.as_deref_mut() else {
            if step_result.is_err() {
                break;
            }
            continue;
        };
        let charge = if is_spawn_opcode(opcode) &&
            matches!(interpreter.bytecode.action(), Some(InterpreterAction::NewFrame(_)))
        {
            meter.charge_spawn_opcode(opcode)
        } else {
            meter.charge_opcode(opcode, gas_before.saturating_sub(interpreter.gas.remaining()))
        };

        // Test-only trace hook, before a refused charge replaces the step's action.
        #[cfg(any(test, feature = "zk-gas-trace"))]
        if let Some((depth, pc, zk_before)) = trace_pre {
            let spawned = is_spawn_opcode(opcode) &&
                matches!(interpreter.bytecode.action(), Some(InterpreterAction::NewFrame(_)));
            meter.trace_step(
                depth,
                pc,
                opcode,
                gas_before,
                interpreter.gas.remaining(),
                spawned,
                zk_before,
                charge,
            );
        }

        if let Err(ZkGasOutcome::LimitExceeded) = charge {
            halt_for_zk_gas_limit(context, interpreter);
            break;
        }

        if step_result.is_err() {
            break;
        }
    }

    interpreter.take_next_action()
}

/// Replaces any pending interpreter action with the dedicated zk-gas fatal halt.
///
/// Spawn opcodes install `NewFrame` before the wrapper charge runs. Consuming that action first is
/// required in debug builds (where replacing an action directly is rejected) and prevents the
/// child frame from being dispatched after the wrapper charge exceeds the block budget.
pub(crate) fn halt_for_zk_gas_limit<CTX: ContextTr>(
    context: &mut CTX,
    interpreter: &mut Interpreter<EthInterpreter>,
) {
    set_custom_error(context);
    if interpreter.bytecode.action().is_some() {
        let _ = interpreter.take_next_action();
    }
    interpreter.halt_fatal();
}

/// Sets the dedicated custom zk gas limit error on the EVM context when none is present yet.
pub(crate) fn set_custom_error<CTX: ContextTr>(context: &mut CTX) {
    let err_slot = context.error();
    if err_slot.is_ok() {
        *err_slot = Err(ContextError::Custom(ZK_GAS_LIMIT_ERR.to_string()));
    }
}
