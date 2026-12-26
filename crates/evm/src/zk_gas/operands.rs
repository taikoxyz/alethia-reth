//! Unzen instruction ordering and charges on exceptional halts.

use core::num::NonZeroU8;

use evm2::{
    OpcodeConfig,
    interpreter::{
        Host, InstrStop, Interpreter,
        gas::{BASE, VERYLOW},
        instructions::create_with,
        op,
    },
    utils::WordExt,
    version::{GasId, GasParams},
};
use evm2_macros::instruction;

use crate::evm::TaikoEvmTypes;

/// Preserves Osaka's inactive instruction costs and CREATE2 validation order on Unzen only.
pub(crate) const fn install(config: &mut OpcodeConfig<TaikoEvmTypes>) {
    // The reference table takes the static charge even though these instructions are inactive.
    config.set_instruction::<inactive>(op::SLOTNUM, BASE as u16);
    config.set_instruction::<inactive>(op::DUPN, VERYLOW as u16);
    config.set_instruction::<inactive>(op::SWAPN, VERYLOW as u16);
    config.set_instruction::<inactive>(op::EXCHANGE, VERYLOW as u16);
    config.set_instruction::<unzen_create2>(op::CREATE2, config.static_gas(op::CREATE2));
}

/// Rejects the inactive instructions after charging their static cost.
#[instruction(EvmTypes = TaikoEvmTypes)]
fn inactive() -> Result {
    Err(InstrStop::NotActivated)
}

/// Unzen charges initcode and expands memory before popping the CREATE2 salt. Only a stack
/// containing exactly the first three operands distinguishes that order from evm2's.
#[instruction(no_stack_preamble, hooked, EvmTypes = TaikoEvmTypes)]
fn unzen_create2(cx: _) -> Result {
    if stack.len() == 3 && !cx.state.is_static() {
        let [_, offset, len] = stack.popn::<3>()?;
        let len = len.to_usize()?;
        if len > cx.state.version().max_initcode_size {
            return Err(InstrStop::CreateInitCodeSizeLimit);
        }
        if len != 0 {
            cx.gas.spend(cx.state.gas_params().initcode_cost(len))?;
            cx.state.resize_memory(cx.gas, offset.to_usize()?, len)?;
        }
        return Err(InstrStop::StackUnderflow);
    }
    create_with(stack, cx.gas, cx.state, true, |_, _, _| Ok(()), |_, _, _, _| Ok(()))
}

/// Zero-based stack depth of the byte count used to recover gas after a halt.
/// None of these counts occupies the top stack slot, so zero can represent a missing depth.
const LENGTH_DEPTH: [Option<NonZeroU8>; 256] = {
    let mut depths = [None; 256];
    depths[op::KECCAK256 as usize] = NonZeroU8::new(1);
    depths[op::LOG0 as usize] = NonZeroU8::new(1);
    depths[op::LOG1 as usize] = NonZeroU8::new(1);
    depths[op::LOG2 as usize] = NonZeroU8::new(1);
    depths[op::LOG3 as usize] = NonZeroU8::new(1);
    depths[op::LOG4 as usize] = NonZeroU8::new(1);
    depths[op::CALLDATACOPY as usize] = NonZeroU8::new(2);
    depths[op::CODECOPY as usize] = NonZeroU8::new(2);
    depths[op::MCOPY as usize] = NonZeroU8::new(2);
    depths[op::RETURNDATACOPY as usize] = NonZeroU8::new(2);
    depths[op::CREATE as usize] = NonZeroU8::new(2);
    depths[op::CREATE2 as usize] = NonZeroU8::new(2);
    depths[op::EXTCODECOPY as usize] = NonZeroU8::new(3);
    depths
};

/// Inputs needed if evm2 clears the remaining gas before the step-end hook.
#[derive(Default)]
pub(super) struct StepOperands {
    /// Byte count used for word, data, or initcode charges. Out-of-range lengths pay no such cost.
    len: Option<u64>,
    /// Cost of the memory already allocated before this step, in EVM gas.
    memory_cost: u64,
}

impl StepOperands {
    /// Saves length before it is popped and the memory baseline before either CALL range can grow.
    #[inline(always)]
    pub(super) fn capture(interp: &Interpreter<'_, '_, TaikoEvmTypes>) -> Self {
        let opcode = interp.opcode();
        let memory_cost = interp.gas().memory().expansion_cost;
        let Some(depth) = LENGTH_DEPTH[usize::from(opcode)] else {
            return Self { len: None, memory_cost };
        };
        // The return buffer and initcode limits are checked before charging for bytes.
        let len = interp.stack().peek(usize::from(depth.get())).filter(|len| match opcode {
            op::RETURNDATACOPY => *len <= interp.return_data().len(),
            op::CREATE | op::CREATE2 => *len <= interp.version().max_initcode_size,
            _ => true,
        });
        Self { len: len.and_then(|word| u64::try_from(word).ok()), memory_cost }
    }

    /// Recovers the gas visible to the Unzen meter before frame settlement.
    ///
    /// evm2 spends all the frame's gas before reporting any out-of-gas error. Unzen does that
    /// only for basic out-of-gas. Invalid operands, memory failures and the SSTORE sentry pay
    /// the costs that succeeded before the failure. The frame still forfeits all gas on exit.
    #[cold]
    pub(super) fn restore_halt_gas(
        &self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        opcode: u8,
        before: u64,
        stop: InstrStop,
    ) {
        let static_cost = interp.host().execution_config().opcode_config().static_gas(opcode);
        let params = &interp.version().gas_params;
        // A CALL can grow memory for its input before validating its output range. Failed
        // expansion changes the gas tracker, but only successful expansion grows the buffer.
        let expanded =
            params.memory_cost(interp.memory().len() / 32).saturating_sub(self.memory_cost);
        let after_static = before.saturating_sub(u64::from(static_cost));
        let cost = self.length_charge(opcode, params).saturating_add(expanded);
        let (stop, remaining) = restore_length_charge(stop, after_static, cost);
        interp.set_stop(stop);
        interp.gas_mut().set_remaining(remaining);
    }

    /// Uses u64 lengths on every target, so a narrow guest charges the same work as a 64-bit node.
    fn length_charge(&self, opcode: u8, params: &GasParams) -> u64 {
        let Some(len) = self.len else {
            return 0;
        };
        let rate = match opcode {
            op::KECCAK256 => GasId::Keccak256PerWord,
            op::CALLDATACOPY | op::CODECOPY | op::RETURNDATACOPY => GasId::CopyPerWord,
            op::EXTCODECOPY => GasId::ExtcodecopyPerWord,
            op::MCOPY => GasId::McopyPerWord,
            op::CREATE | op::CREATE2 => GasId::InitcodePerWord,
            op::LOG0..=op::LOG4 => {
                return params
                    .get(GasId::Logdata)
                    .saturating_mul(len)
                    .saturating_add(params.get(GasId::Logtopic) * u64::from(opcode - op::LOG0));
            }
            _ => return 0,
        };
        params.get(rate).saturating_mul(len.div_ceil(32))
    }
}

/// Replays the dynamic charge against gas after the static cost. On a 32-bit target a length
/// can fail conversion before this charge. A shortfall takes precedence over the operand error.
fn restore_length_charge(stop: InstrStop, before: u64, cost: u64) -> (InstrStop, u64) {
    match before.checked_sub(cost) {
        Some(left) => (stop, left),
        None => (InstrStop::OutOfGas, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::{
        factory::TaikoEvmFactory,
        spec::TaikoSpecId,
        zk_gas::{meter::ZkGasMeter, schedule::ZkGasSchedule, unzen::UNZEN_ZK_GAS_SCHEDULE},
    };
    use evm2::{
        Version,
        bytecode::Bytecode,
        evm::InMemoryDB,
        interpreter::{MessageExt, MessageKind},
    };
    use reth_evm_ethereum::EthEvmEnv;

    fn run_frame(code: &[u8], gas_limit: u64, kind: MessageKind) -> (InstrStop, u64) {
        let spec = TaikoSpecId::UNZEN;
        let mut evm = TaikoEvmFactory.create_evm(
            InMemoryDB::default(),
            EthEvmEnv { spec, version: Version::new(spec.into()), block: Default::default() },
        );
        static UNLIMITED: ZkGasSchedule =
            ZkGasSchedule { block_limit: u64::MAX, ..UNZEN_ZK_GAS_SCHEDULE };
        *evm.meter_mut().unwrap() = ZkGasMeter::new(&UNLIMITED);
        let mut message = MessageExt {
            code: Bytecode::new_legacy(code.to_vec().into()),
            gas_limit,
            kind,
            ..Default::default()
        };
        let result = evm.execute_message(&mut message).unwrap();
        (result.stop, evm.meter().unwrap().tx_zk_gas_used())
    }

    #[test]
    fn inactive_amsterdam_opcodes_pay_static_gas_on_unzen() {
        for (opcode, cost) in [(op::SLOTNUM, 2), (op::DUPN, 3), (op::SWAPN, 3), (op::EXCHANGE, 3)] {
            assert_eq!(
                run_frame(&[opcode], 100_000, MessageKind::Call),
                (InstrStop::NotActivated, cost * u64::from(u16::MAX))
            );
            assert_eq!(
                run_frame(&[opcode], cost - 1, MessageKind::Call),
                (InstrStop::OutOfGas, (cost - 1) * u64::from(u16::MAX))
            );
        }
    }

    #[test]
    fn missing_create2_salt_still_pays_initcode_and_memory() {
        let code = [op::PUSH2, 4, 0, op::PUSH0, op::PUSH0, op::CREATE2];
        // 1024 bytes require 32 initcode words and expansion to 32 words of memory.
        let prefix = 24 + 2 * 26;
        let initcode = 32 * 2;
        let memory = 32 * 3 + 32 * 32 / 512;
        assert_eq!(
            run_frame(&code, 100_000, MessageKind::Call),
            (InstrStop::StackUnderflow, prefix + initcode + memory)
        );
        assert_eq!(
            run_frame(&code, 7 + initcode + 1, MessageKind::Call),
            (InstrStop::MemoryOOG, prefix + initcode)
        );
    }

    #[test]
    fn wide_adapter_preserves_earlier_static_context_failure() {
        let code = [op::PUSH5, 1, 0, 0, 0, 0, op::PUSH0, op::LOG0];
        assert_eq!(
            run_frame(&code, 100_000, MessageKind::StaticCall),
            (InstrStop::StateChangeDuringStaticCall, 27 + 26 + 375 * 3)
        );
    }

    #[test]
    fn narrow_length_shortfall_becomes_full_oog() {
        assert_eq!(
            restore_length_charge(InstrStop::InvalidOperandOOG, 100_000, 402_653_184),
            (InstrStop::OutOfGas, 0)
        );
    }

    #[test]
    fn narrow_length_charge_is_kept_when_it_fits() {
        assert_eq!(
            restore_length_charge(InstrStop::InvalidOperandOOG, 1_000_000_000, 402_653_184),
            (InstrStop::InvalidOperandOOG, 597_346_816)
        );
    }

    #[test]
    fn recorded_length_charge_is_not_repeated() {
        let code = [op::PUSH5, 1, 0, 0, 0, 0, op::PUSH0, op::PUSH0, op::MCOPY];
        let (stop, charge) = run_frame(&code, 1_000_000_000, MessageKind::Call);
        assert!(matches!(stop, InstrStop::MemoryOOG | InstrStop::InvalidOperandOOG));
        assert_eq!(charge, 27 + 2 * 26 + (3 + 402_653_184) * 4);
    }
}
