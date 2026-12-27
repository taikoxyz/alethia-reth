//! Tests for fork-scoped zk gas schedule selection.

use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U256, address};
use evm2::{
    AccountInfo, ExecutedTx, Inspector, NoopInspector, Version,
    bytecode::Bytecode,
    env::BlockEnvExt,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    evm::InMemoryDB,
    interpreter::{InstrStop, Interpreter, Message, MessageResult, op as opcode},
};
use reth_evm_ethereum::EthEvmEnv;
use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::{
    alloy::TaikoZkGasEvm, evm::TaikoEvmTypes, factory::TaikoEvmFactory, spec::TaikoSpecId,
};

use super::{
    adapter::ZkGasLimitExceeded,
    meter::{ZkGasMeter, ZkGasOutcome},
    schedule::{FAILSAFE_MULTIPLIER, ZkGasSchedule, schedule_for},
    unzen::{TX_INTRINSIC_ZK_GAS, UNZEN_ZK_GAS_SCHEDULE},
};

const BENCH_CALLER: Address = Address::repeat_byte(0xee);
const BENCH_TARGET: Address = Address::repeat_byte(0xff);
const BENCH_BALANCE: U256 = U256::from_limbs([10_000_000_000_000_000, 0, 0, 0]);

const EXPECTED_SPAWN_OPCODES: [u8; 6] = [0xf0, 0xf1, 0xf2, 0xf4, 0xf5, 0xfa];

fn expected_is_spawn_opcode(opcode: u8) -> bool {
    EXPECTED_SPAWN_OPCODES.contains(&opcode)
}

#[test]
fn unzen_schedule_is_selected_only_for_unzen() {
    assert!(std::ptr::eq(
        schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule"),
        &UNZEN_ZK_GAS_SCHEDULE
    ));
    assert!(schedule_for(TaikoSpecId::SHASTA).is_none());
    assert!(schedule_for(TaikoSpecId::ETNA).is_none());
}

#[test]
fn unzen_schedule_uses_the_spec_block_limit() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    assert_eq!(schedule.block_limit, 100_000_000);
}

#[test]
fn unzen_schedule_uses_spec_opcode_and_precompile_multipliers() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");

    assert_eq!(schedule.opcode_multipliers[0x20], 31); // keccak256
    assert_eq!(schedule.opcode_multipliers[0xf1], 20); // call
    assert_eq!(schedule.opcode_multipliers[0xfe], 0); // invalid (terminal)
    assert_eq!(schedule.opcode_multipliers[0xac], u16::MAX); // unlisted -> failsafe

    assert_eq!(schedule.precompile_multiplier(&Address::with_last_byte(0x05)), 154); // modexp
    assert_eq!(schedule.precompile_multiplier(&Address::with_last_byte(0x01)), 47); // ecrecover
    assert_eq!(schedule.precompile_multiplier(&Address::with_last_byte(0x04)), 6); // identity
    assert_eq!(schedule.precompile_multiplier(&Address::with_last_byte(0x14)), u16::MAX); // failsafe
}

#[test]
fn unzen_schedule_uses_spec_spawn_estimates() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");

    assert_eq!(schedule.spawn_estimates.call, 12_500);
    assert_eq!(schedule.spawn_estimates.callcode, 12_500);
    assert_eq!(schedule.spawn_estimates.delegatecall, 3_500);
    assert_eq!(schedule.spawn_estimates.staticcall, 3_500);
    assert_eq!(schedule.spawn_estimates.create, 37_000);
    assert_eq!(schedule.spawn_estimates.create2, 44_500);
}

#[test]
fn unzen_schedule_pins_default_tx_intrinsic_zk_gas_at_243_000() {
    assert_eq!(UNZEN_ZK_GAS_SCHEDULE.tx_intrinsic_zk_gas, 243_000);
    assert_eq!(TX_INTRINSIC_ZK_GAS, 243_000);
}

#[test]
fn meter_promotes_committed_tx_usage_into_block_usage() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_opcode(0x01, 3).expect("charge");
    meter.commit_transaction().expect("commit");

    assert_eq!(meter.block_zk_gas_used(), 3 * u64::from(schedule.opcode_multipliers[0x01]));
}

#[test]
fn meter_reserves_finalized_block_budget_without_touching_in_flight_usage() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);
    meter.charge_opcode(0xf0, 7).expect("in-flight charge");

    meter.reserve_block_budget(2_000_000).expect("reserve");

    assert_eq!(meter.block_zk_gas_used(), 2_000_000);
    assert_eq!(meter.tx_zk_gas_used(), 7);
}

#[test]
fn meter_rejects_reserve_past_remaining_budget_without_mutation() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);
    meter.reserve_block_budget(schedule.block_limit - 1).expect("initial reserve");

    assert_eq!(meter.reserve_block_budget(2), Err(ZkGasOutcome::LimitExceeded));
    assert_eq!(meter.block_zk_gas_used(), schedule.block_limit - 1);
}

#[test]
fn meter_charge_tx_intrinsic_adds_schedule_value_to_in_flight_tx() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_tx_intrinsic().expect("intrinsic should fit");
    assert_eq!(meter.tx_zk_gas_used(), schedule.tx_intrinsic_zk_gas);
    assert_eq!(meter.block_zk_gas_used(), 0);

    meter.commit_transaction().expect("commit");
    assert_eq!(meter.block_zk_gas_used(), schedule.tx_intrinsic_zk_gas);
}

#[test]
fn meter_charge_tx_intrinsic_returns_limit_exceeded_when_remaining_budget_is_too_small() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    // Fill the block budget to within (intrinsic - 1) of the limit so the next intrinsic
    // charge alone would bust it. CREATE has a multiplier of 1, which makes the arithmetic
    // trivial.
    let prefill = schedule.block_limit - schedule.tx_intrinsic_zk_gas + 1;
    assert_eq!(u64::from(schedule.opcode_multipliers[0xf0]), 1);
    meter.charge_opcode(0xf0, prefill).expect("prefill");
    meter.commit_transaction().expect("commit prefill");

    assert!(matches!(meter.charge_tx_intrinsic(), Err(ZkGasOutcome::LimitExceeded)));
}

#[test]
fn meter_treats_opcode_multiplication_overflow_as_limit_exceeded() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);
    let raw_gas = (u64::MAX / u64::from(schedule.opcode_multipliers[0x01])) + 1;

    assert!(matches!(meter.charge_opcode(0x01, raw_gas), Err(ZkGasOutcome::LimitExceeded)));
}

#[test]
fn meter_treats_precompile_multiplication_overflow_as_limit_exceeded() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);
    let raw_gas =
        (u64::MAX / u64::from(schedule.precompile_multiplier(&Address::with_last_byte(0x01)))) + 1;

    assert!(matches!(
        meter.charge_precompile(&Address::with_last_byte(0x01), raw_gas),
        Err(ZkGasOutcome::LimitExceeded)
    ));
}

#[test]
fn meter_resets_transaction_usage_without_affecting_block_usage() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_opcode(0x01, 2).expect("charge");
    meter.reset_transaction();

    assert_eq!(meter.tx_zk_gas_used(), 0);
    assert_eq!(meter.block_zk_gas_used(), 0);
    meter.charge_opcode(0xf0, schedule.block_limit).expect("reset should restore full budget");
}

#[test]
fn meter_allows_exactly_remaining_block_budget() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_opcode(0xf0, schedule.block_limit - 1).expect("prefill");
    meter.commit_transaction().expect("commit");

    assert_eq!(meter.block_zk_gas_used(), schedule.block_limit - 1);

    meter.charge_opcode(0xf0, 1).expect("remaining budget");
    meter.commit_transaction().expect("commit");

    assert_eq!(meter.block_zk_gas_used(), schedule.block_limit);
}

#[test]
fn meter_rejects_block_budget_plus_one() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_opcode(0xf0, schedule.block_limit - 1).expect("prefill");
    meter.commit_transaction().expect("commit");

    assert!(matches!(meter.charge_opcode(0xf0, 2), Err(ZkGasOutcome::LimitExceeded)));
}

#[test]
fn measured_steps_match_full_width_charges_at_word_and_budget_boundaries() {
    let word = u64::from(u32::MAX);
    for limit in [0, UNZEN_ZK_GAS_SCHEDULE.block_limit, word, word + 1, u64::MAX] {
        for multiplier in [0, 1, 47, u16::MAX] {
            let mut schedule = ZkGasSchedule { block_limit: limit, ..UNZEN_ZK_GAS_SCHEDULE };
            schedule.opcode_multipliers[0] = multiplier;
            let mut meter = ZkGasMeter::new(&schedule);
            for (before, after) in [
                (1, 2),
                (word, word - 1),
                (word, 0),
                (word + 1, word),
                (word + 1, 0),
                (0, u64::MAX),
                (u64::MAX, 0),
                (0, 0),
            ] {
                let expected = u128::from(before.saturating_sub(after)) * u128::from(multiplier);
                let used = meter.tx_zk_gas_used();
                let fits = expected <= u128::from(limit - used);
                assert_eq!(meter.charge_step(0, before, after).is_ok(), fits);
                assert_eq!(
                    meter.tx_zk_gas_used(),
                    if fits { used + expected as u64 } else { used }
                );
            }
        }
    }
}

#[test]
fn reservation_survives_reset_and_is_excluded_from_the_commit_trace() {
    use super::trace::{TraceLog, TraceRecord::Event, ZkGasTraceEvent::*};
    let schedule =
        ZkGasSchedule { block_limit: 11, tx_intrinsic_zk_gas: 4, ..UNZEN_ZK_GAS_SCHEDULE };
    let mut meter = ZkGasMeter::new(&schedule);
    let log = TraceLog::default();
    meter.set_trace_sink(Some(Box::new(log.clone())));
    meter.charge_tx_intrinsic().unwrap();
    meter.reserve_block_budget(4).unwrap();
    assert!(meter.reserve_block_budget(4).is_err());
    assert!(meter.charge_tx_intrinsic().is_err());
    assert_eq!(meter.tx_zk_gas_used(), 4);
    meter.reset_transaction();
    assert_eq!(meter.block_zk_gas_used(), 4);
    assert_eq!(meter.tx_zk_gas_used(), 0);
    meter.charge_tx_intrinsic().unwrap();
    meter.reserve_block_budget(3).unwrap();
    meter.commit_transaction().unwrap();
    assert_eq!(meter.block_zk_gas_used(), 11);
    assert_eq!(meter.tx_zk_gas_used(), 0);
    assert_eq!(
        log.take(),
        [
            Event(TxIntrinsic { zk_charge: 4, ok: true }),
            Event(TxIntrinsic { zk_charge: 4, ok: false }),
            Event(TxReset),
            Event(TxIntrinsic { zk_charge: 4, ok: true }),
            Event(TxCommit { tx_zk: 4 }),
        ]
    );
}

#[test]
fn meter_commit_would_exceed_agrees_with_commit_transaction_at_boundaries() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");

    // In-flight usage that lands exactly on the block limit commits.
    let mut at_limit = ZkGasMeter::with_usage_for_tests(schedule, schedule.block_limit - 1, 1);
    assert!(!at_limit.commit_would_exceed_block_limit());
    assert!(at_limit.commit_transaction().is_ok());
    assert_eq!(at_limit.block_zk_gas_used(), schedule.block_limit);

    // One zk gas past the limit is rejected, and the predicate agrees before the commit runs.
    let mut past_limit = ZkGasMeter::with_usage_for_tests(schedule, schedule.block_limit - 1, 2);
    assert!(past_limit.commit_would_exceed_block_limit());
    assert!(matches!(past_limit.commit_transaction(), Err(ZkGasOutcome::LimitExceeded)));

    // A `u64` overflow in the running block total also counts as exceeding the limit.
    let overflow_schedule = ZkGasSchedule { block_limit: u64::MAX, ..UNZEN_ZK_GAS_SCHEDULE };
    let mut overflowing = ZkGasMeter::with_usage_for_tests(&overflow_schedule, u64::MAX, 1);
    assert!(overflowing.commit_would_exceed_block_limit());
    assert!(matches!(overflowing.commit_transaction(), Err(ZkGasOutcome::LimitExceeded)));
}

#[test]
fn meter_returns_limit_exceeded_for_precompile_over_block_budget() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    assert!(matches!(
        meter.charge_precompile(&Address::with_last_byte(0x01), schedule.block_limit),
        Err(ZkGasOutcome::LimitExceeded)
    ));
}

#[test]
fn meter_exposes_its_schedule() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let meter = ZkGasMeter::new(schedule);

    assert!(std::ptr::eq(meter.schedule(), schedule));
}

#[derive(Clone, Copy, Debug)]
struct StepProbe {
    opcode: u8,
    raw_gas: u64,
    selected_new_frame: bool,
}

#[derive(Default, Debug)]
struct StepGasProbeInspector {
    pending: Vec<(usize, u64)>,
    steps: Vec<StepProbe>,
    call_targets: Vec<Address>,
    create_count: usize,
    precompile_gas_used: Option<u64>,
}

impl Inspector<TaikoEvmTypes> for StepGasProbeInspector {
    fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        self.pending.push((self.steps.len(), interp.gas().remaining()));
        self.steps.push(StepProbe {
            opcode: interp.opcode(),
            raw_gas: 0,
            selected_new_frame: false,
        });
    }

    fn step_end(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        let (index, before) = self.pending.pop().expect("step recorded");
        if !self.steps[index].selected_new_frame {
            self.steps[index].raw_gas = before.saturating_sub(interp.gas().remaining());
        }
    }

    fn call(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        inputs: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        self.record_dispatch(interp);
        self.call_targets.push(inputs.call_target);
        None
    }

    fn call_end(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        inputs: &Message<TaikoEvmTypes>,
        outcome: &mut MessageResult<TaikoEvmTypes>,
    ) {
        if interp.host().precompiles().contains(&inputs.call_target) {
            self.precompile_gas_used =
                Some(inputs.gas_limit.saturating_sub(outcome.gas.remaining()));
        }
    }

    fn create(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        _inputs: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        self.record_dispatch(interp);
        self.create_count += 1;
        None
    }
}

impl StepGasProbeInspector {
    fn record_dispatch(&mut self, interp: &Interpreter<'_, '_, TaikoEvmTypes>) {
        if let Some(&(index, before)) = self.pending.last() {
            self.steps[index].selected_new_frame = true;
            self.steps[index].raw_gas = before.saturating_sub(interp.gas().remaining());
        }
    }
}

#[derive(Default)]
struct PrecompileGasMutatingInspector {
    observed_precompile: bool,
}

impl Inspector<TaikoEvmTypes> for PrecompileGasMutatingInspector {
    fn call_end(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        inputs: &Message<TaikoEvmTypes>,
        outcome: &mut MessageResult<TaikoEvmTypes>,
    ) {
        if interp.host().precompiles().contains(&inputs.call_target) {
            self.observed_precompile = true;
            outcome.gas.set_remaining(0);
        }
    }
}

#[test]
fn unzen_adapter_uses_spawn_estimate_for_precompile_dispatch() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(staticcall_identity_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        StepGasProbeInspector::default(),
    );

    let _ = evm.call_tx(&tx_env(100_000)).expect("Unzen tx should execute");

    let zk_gas_used = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();
    let probe = evm.inspector_mut::<StepGasProbeInspector>().unwrap();
    let precompile_gas_used = probe.precompile_gas_used.expect("precompile gas recorded");

    let expected = probe.steps.iter().fold(
        u64::from(schedule.precompile_multiplier(&Address::with_last_byte(0x04))) *
            precompile_gas_used,
        |acc, step| {
            let raw_gas = if step.opcode == opcode::STATICCALL {
                schedule.spawn_estimates.staticcall
            } else {
                step.raw_gas
            };
            acc + raw_gas * u64::from(schedule.opcode_multipliers[step.opcode as usize])
        },
    );
    let naive_expected = probe.steps.iter().fold(
        u64::from(schedule.precompile_multiplier(&Address::with_last_byte(0x04))) *
            precompile_gas_used,
        |acc, step| {
            acc + (step.raw_gas * u64::from(schedule.opcode_multipliers[step.opcode as usize]))
        },
    );

    assert!(
        probe
            .steps
            .iter()
            .any(|step| { step.opcode == opcode::STATICCALL && step.selected_new_frame })
    );
    assert!(probe.call_targets.contains(&Address::with_last_byte(0x04)));
    assert_eq!(zk_gas_used, expected);
    assert_ne!(zk_gas_used, naive_expected);
}

#[test]
fn production_metered_path_matches_inspector_path_for_precompile_dispatch() {
    let mut production_evm = TaikoEvmFactory
        .create_evm(db_with_contract(staticcall_identity_bytecode()), evm_env(TaikoSpecId::UNZEN));
    let _ = production_evm.call_tx(&tx_env(100_000)).expect("production path should execute");
    let production_zk_gas =
        production_evm.meter().expect("production path should install a meter").tx_zk_gas_used();

    let mut inspector_evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(staticcall_identity_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let _ = inspector_evm.call_tx(&tx_env(100_000)).expect("inspector path should execute");
    let inspector_zk_gas =
        inspector_evm.meter().expect("inspector path should install a meter").tx_zk_gas_used();

    assert_eq!(production_zk_gas, inspector_zk_gas);
}

#[test]
fn precompile_metering_snapshots_gas_before_inner_call_end_mutation() {
    let mut baseline_evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(staticcall_identity_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let _ =
        baseline_evm.call_tx(&tx_env(100_000)).expect("baseline precompile call should execute");
    let baseline_zk_gas =
        baseline_evm.meter().expect("baseline path should install a meter").tx_zk_gas_used();

    let mut mutating_evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(staticcall_identity_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        PrecompileGasMutatingInspector::default(),
    );
    let _ = mutating_evm.call_tx(&tx_env(100_000)).expect("mutating inspector path should execute");
    let mutated_zk_gas =
        mutating_evm.meter().expect("mutating path should install a meter").tx_zk_gas_used();

    assert!(
        mutating_evm.inspector_mut::<PrecompileGasMutatingInspector>().unwrap().observed_precompile,
        "test must mutate a precompile result"
    );
    assert_eq!(
        mutated_zk_gas, baseline_zk_gas,
        "inner inspector output mutation must not rewrite completed precompile work"
    );
}

#[test]
fn overridden_precompile_pays_the_wrapper_only() {
    struct OverrideIdentity;

    impl Inspector<TaikoEvmTypes> for OverrideIdentity {
        fn call(
            &mut self,
            _interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
            inputs: &mut Message<TaikoEvmTypes>,
        ) -> Option<MessageResult<TaikoEvmTypes>> {
            (inputs.call_target == Address::with_last_byte(4)).then(|| {
                evm2::interpreter::MessageResultExt {
                    stop: InstrStop::Return,
                    ..Default::default()
                }
            })
        }
    }

    let mut evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(staticcall_identity_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        OverrideIdentity,
    );
    assert!(evm.call_tx(&tx_env(100_000)).unwrap().is_success());
    // Five PUSH1s, one PUSH2 and one STATICCALL. The override spent no native gas.
    assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), 5 * 27 + 24 + 3_500 * 23);
}

#[test]
fn production_metered_path_matches_inspector_path_for_ordinary_opcodes() {
    let mut production_evm = TaikoEvmFactory
        .create_evm(db_with_contract(simple_arithmetic_bytecode()), evm_env(TaikoSpecId::UNZEN));
    let _ = production_evm.call_tx(&tx_env(100_000)).expect("production path should execute");
    let production_zk_gas =
        production_evm.meter().expect("production path should install a meter").tx_zk_gas_used();

    let mut inspector_evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(simple_arithmetic_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let _ = inspector_evm.call_tx(&tx_env(100_000)).expect("inspector path should execute");
    let inspector_zk_gas =
        inspector_evm.meter().expect("inspector path should install a meter").tx_zk_gas_used();

    assert_eq!(production_zk_gas, inspector_zk_gas);
}

#[test]
fn metered_paths_handle_length_operands_consistently() {
    // Opcode, length stack index, topic count, multiplier, static gas, successful step gas.
    // The last column covers length 0 and 33, including memory. Address zero is warm coinbase.
    let cases = [
        (opcode::KECCAK256, 1, 0, 31, 30, [30, 48]),
        (opcode::CALLDATACOPY, 2, 0, 13, 3, [3, 15]),
        (opcode::CODECOPY, 2, 0, 12, 3, [3, 15]),
        (opcode::EXTCODECOPY, 3, 0, 4, 100, [100, 112]),
        (opcode::MCOPY, 2, 0, 4, 3, [3, 15]),
        (opcode::LOG0, 1, 0, 3, 375, [375, 645]),
        (opcode::LOG1, 1, 1, 3, 375, [750, 1_020]),
        (opcode::LOG2, 1, 2, 2, 375, [1_125, 1_395]),
        (opcode::LOG3, 1, 3, 2, 375, [1_500, 1_770]),
        (opcode::LOG4, 1, 4, 2, 375, [1_875, 2_145]),
    ];

    for (op, length_index, topics, multiplier, static_gas, success_gas) in cases {
        for length in [0u128, 33, (1 << 32) - 1, 1 << 32, (1 << 32) + 1, (1 << 64) - 1, 1 << 64] {
            let mut code = vec![opcode::PUSH0; topics];
            code.push(opcode::PUSH32);
            code.extend_from_slice(&[0; 16]);
            code.extend_from_slice(&length.to_be_bytes());
            code.extend(std::iter::repeat_n(opcode::PUSH0, length_index));
            code.extend([op, opcode::STOP]);
            let bytecode = Bytecode::new_raw(Bytes::from(code));

            // PUSH32 costs 3 gas / 57 zk gas; every PUSH0 costs 2 gas / 26 zk gas.
            let prefix_gas = 3 + 2 * (length_index + topics) as u64;
            let prefix_zk_gas = 57 + 26 * (length_index + topics) as u64;
            let step_gas = match length {
                0 => success_gas[0],
                33 => success_gas[1],
                0x1_0000_0000_0000_0000 => static_gas,
                _ => 79_000 - prefix_gas,
            };
            let expected_zk_gas = prefix_zk_gas + step_gas * multiplier;

            for inspected in [false, true] {
                let db = db_with_contract(bytecode.clone());
                let env = evm_env(TaikoSpecId::UNZEN);
                let mut evm = if inspected {
                    TaikoEvmFactory.create_evm_with_inspector(db, env, NoopInspector::default())
                } else {
                    TaikoEvmFactory.create_evm(db, env)
                };
                let result = evm.call_tx(&tx_env(100_000)).expect("length operand tx executes");
                let expected_halt = if length >= 1 << 64 {
                    Some(InstrStop::InvalidOperandOOG)
                } else if length >= (1 << 32) - 1 {
                    Some(InstrStop::OutOfGas)
                } else {
                    None
                };
                let label = format!("opcode {op:#x}, length {length}, inspected {inspected}");
                if let Some(expected) = expected_halt {
                    assert!(result.is_halt() && result.stop == expected, "{label}: {:?}", result,);
                } else {
                    assert!(result.is_success(), "{label}: {:?}", result);
                }
                assert_eq!(
                    evm.meter().expect("Unzen meter").tx_zk_gas_used(),
                    expected_zk_gas,
                    "{label}",
                );
            }
        }
    }
}

#[test]
fn length_operand_failures_preserve_validation_order() {
    // With only one operand, stack validation wins over length conversion.
    for (op, static_zk_gas) in [
        (opcode::KECCAK256, 930),
        (opcode::CALLDATACOPY, 39),
        (opcode::CODECOPY, 36),
        (opcode::EXTCODECOPY, 400),
        (opcode::MCOPY, 12),
        (opcode::LOG0, 1_125),
        (opcode::LOG4, 750),
    ] {
        let code = Bytecode::new_raw(Bytes::from(vec![opcode::PUSH5, 1, 0, 0, 0, 0, op]));
        let expected = 27 + static_zk_gas;
        assert_eq!(
            metered_paths_zk_gas_for_halting_tx(code, 100_000, |reason| {
                matches!(reason, InstrStop::StackUnderflow)
            }),
            (expected, expected),
            "opcode {op:#x}",
        );
    }

    // LOG4 checks its length before popping topics, so missing topics do not mask dynamic OOG.
    let log = Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH5,
        1,
        0,
        0,
        0,
        0,
        opcode::PUSH0,
        opcode::LOG4,
    ]));
    assert_eq!(
        metered_paths_zk_gas_for_halting_tx(log.clone(), 100_000, |reason| {
            matches!(reason, InstrStop::OutOfGas)
        }),
        (158_043, 158_043), // 27 + 26 + (79_000 - 5) * 2
    );

    // In a static child the same LOG4 must fail before converting its length or reading topics.
    let child = Address::with_last_byte(0xBB);
    let parent = Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::PUSH1,
        0xBB,
        opcode::PUSH2,
        0xFF,
        0xFF,
        opcode::STATICCALL,
        opcode::STOP,
    ]));
    for inspected in [false, true] {
        let mut db = db_with_contract(parent.clone());
        insert_contract(&mut db, child, log.clone());
        let env = evm_env(TaikoSpecId::UNZEN);
        let mut evm = if inspected {
            TaikoEvmFactory.create_evm_with_inspector(db, env, NoopInspector::default())
        } else {
            TaikoEvmFactory.create_evm(db, env)
        };
        assert!(evm.call_tx(&tx_env(100_000)).expect("static call executes").is_success());
        // Parent pushes: 155; STATICCALL: 3_500 * 23; child pushes: 53; static LOG4: 375 * 2.
        assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), 81_458);
    }
}

#[derive(Clone, Copy, Debug)]
enum SpawnFamily {
    Call,
    CallCode,
    DelegateCall,
    StaticCall,
    Create,
    Create2,
}

impl SpawnFamily {
    const ALL: [Self; 6] = [
        Self::Call,
        Self::CallCode,
        Self::DelegateCall,
        Self::StaticCall,
        Self::Create,
        Self::Create2,
    ];

    const fn opcode(self) -> u8 {
        match self {
            Self::Call => opcode::CALL,
            Self::CallCode => opcode::CALLCODE,
            Self::DelegateCall => opcode::DELEGATECALL,
            Self::StaticCall => opcode::STATICCALL,
            Self::Create => opcode::CREATE,
            Self::Create2 => opcode::CREATE2,
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Call => "CALL",
            Self::CallCode => "CALLCODE",
            Self::DelegateCall => "DELEGATECALL",
            Self::StaticCall => "STATICCALL",
            Self::Create => "CREATE",
            Self::Create2 => "CREATE2",
        }
    }

    fn spawned_bytecode(self, child: Address) -> Bytecode {
        let mut code = match self {
            Self::Call | Self::CallCode => vec![
                opcode::PUSH1,
                0x00, // return size
                opcode::PUSH1,
                0x00, // return offset
                opcode::PUSH1,
                0x00, // input size
                opcode::PUSH1,
                0x00, // input offset
                opcode::PUSH1,
                0x00, // value
                opcode::PUSH20,
            ],
            Self::DelegateCall | Self::StaticCall => vec![
                opcode::PUSH1,
                0x00, // return size
                opcode::PUSH1,
                0x00, // return offset
                opcode::PUSH1,
                0x00, // input size
                opcode::PUSH1,
                0x00, // input offset
                opcode::PUSH20,
            ],
            Self::Create => {
                return Bytecode::new_raw(Bytes::from(vec![
                    opcode::PUSH1,
                    0x00, // init-code size
                    opcode::PUSH1,
                    0x00, // init-code offset
                    opcode::PUSH1,
                    0x00, // value
                    opcode::CREATE,
                    opcode::STOP,
                ]));
            }
            Self::Create2 => {
                return Bytecode::new_raw(Bytes::from(vec![
                    opcode::PUSH1,
                    0x00, // salt
                    opcode::PUSH1,
                    0x00, // init-code size
                    opcode::PUSH1,
                    0x00, // init-code offset
                    opcode::PUSH1,
                    0x00, // value
                    opcode::CREATE2,
                    opcode::STOP,
                ]));
            }
        };
        code.extend_from_slice(child.as_slice());
        code.extend_from_slice(&[opcode::PUSH2, 0xff, 0xff, self.opcode(), opcode::STOP]);
        Bytecode::new_raw(Bytes::from(code))
    }

    fn prefix_zk_gas(self, schedule: &ZkGasSchedule) -> u64 {
        let charge = |opcode: u8| 3 * u64::from(schedule.opcode_multipliers[usize::from(opcode)]);
        match self {
            Self::Call | Self::CallCode => {
                5 * charge(opcode::PUSH1) + charge(opcode::PUSH20) + charge(opcode::PUSH2)
            }
            Self::DelegateCall | Self::StaticCall => {
                4 * charge(opcode::PUSH1) + charge(opcode::PUSH20) + charge(opcode::PUSH2)
            }
            Self::Create => 3 * charge(opcode::PUSH1),
            Self::Create2 => 4 * charge(opcode::PUSH1),
        }
    }

    const fn spawn_raw_gas(self, schedule: &ZkGasSchedule) -> u64 {
        match self {
            Self::Call => schedule.spawn_estimates.call,
            Self::CallCode => schedule.spawn_estimates.callcode,
            Self::DelegateCall => schedule.spawn_estimates.delegatecall,
            Self::StaticCall => schedule.spawn_estimates.staticcall,
            Self::Create => schedule.spawn_estimates.create,
            Self::Create2 => schedule.spawn_estimates.create2,
        }
    }

    fn was_dispatched(self, probe: &StepGasProbeInspector, child: Address) -> bool {
        match self {
            Self::Call | Self::CallCode | Self::DelegateCall | Self::StaticCall => {
                probe.call_targets.contains(&child)
            }
            Self::Create | Self::Create2 => probe.create_count != 0,
        }
    }
}

fn spawn_case_db(family: SpawnFamily, child: Address) -> InMemoryDB {
    let mut db = db_with_contract(family.spawned_bytecode(child));
    insert_contract(&mut db, child, simple_arithmetic_bytecode());
    db
}

fn expected_probe_zk_gas(probe: &StepGasProbeInspector, schedule: &ZkGasSchedule) -> u64 {
    let opcode_total = probe.steps.iter().fold(0_u64, |total, step| {
        let raw_gas = if step.selected_new_frame && expected_is_spawn_opcode(step.opcode) {
            SpawnFamily::ALL
                .into_iter()
                .find(|family| family.opcode() == step.opcode)
                .expect("spawn opcode belongs to a family")
                .spawn_raw_gas(schedule)
        } else {
            step.raw_gas
        };
        total + raw_gas * u64::from(schedule.opcode_multipliers[usize::from(step.opcode)])
    });
    let precompile_total = probe.precompile_gas_used.map_or(0, |native_gas| {
        native_gas * u64::from(schedule.precompile_multiplier(&Address::with_last_byte(0x04)))
    });
    opcode_total + precompile_total
}

#[test]
fn spawn_opcode_classifier_matches_independent_protocol_set() {
    for opcode in u8::MIN..=u8::MAX {
        assert_eq!(
            super::meter::is_spawn_opcode(opcode),
            expected_is_spawn_opcode(opcode),
            "unexpected spawn classification for opcode {opcode:#04x}"
        );
    }
}

#[test]
fn metered_paths_select_identical_raw_gas_for_all_spawn_and_nonspawn_actions() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let child = Address::with_last_byte(0xD1);

    for family in SpawnFamily::ALL {
        let mut plain =
            TaikoEvmFactory.create_evm(spawn_case_db(family, child), evm_env(TaikoSpecId::UNZEN));
        let plain_result = plain
            .call_tx(&tx_env(500_000))
            .unwrap_or_else(|err| panic!("{} plain spawn failed: {err}", family.name()));
        let plain_zk_gas = plain.meter().expect("plain meter").tx_zk_gas_used();

        let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
            spawn_case_db(family, child),
            evm_env(TaikoSpecId::UNZEN),
            StepGasProbeInspector::default(),
        );
        let inspected_result = inspected
            .call_tx(&tx_env(500_000))
            .unwrap_or_else(|err| panic!("{} inspected spawn failed: {err}", family.name()));
        let inspected_zk_gas = inspected.meter().expect("inspected meter").tx_zk_gas_used();
        let probe = inspected.inspector_mut::<StepGasProbeInspector>().unwrap();
        let spawn_step = probe
            .steps
            .iter()
            .find(|step| step.opcode == family.opcode())
            .unwrap_or_else(|| panic!("{} step was not observed", family.name()));

        assert!(plain_result.is_success(), "{} plain result", family.name());
        assert!(inspected_result.is_success(), "{} inspected result", family.name());
        assert!(spawn_step.selected_new_frame, "{} must dispatch a child", family.name());
        assert_ne!(
            spawn_step.raw_gas,
            family.spawn_raw_gas(schedule),
            "{} test must distinguish interpreter delta from spawn estimate",
            family.name()
        );
        assert!(family.was_dispatched(probe, child), "{} child must dispatch", family.name());
        assert_eq!(inspected_zk_gas, expected_probe_zk_gas(probe, schedule), "{}", family.name());
        assert_eq!(plain_zk_gas, inspected_zk_gas, "{} spawn parity", family.name());

        let failing = Bytecode::new_raw(Bytes::from(vec![family.opcode()]));
        let mut plain = TaikoEvmFactory
            .create_evm(db_with_contract(failing.clone()), evm_env(TaikoSpecId::UNZEN));
        let plain_result = plain
            .call_tx(&tx_env(100_000))
            .unwrap_or_else(|err| panic!("{} plain nonspawn errored: {err}", family.name()));
        let plain_zk_gas = plain.meter().expect("plain meter").tx_zk_gas_used();

        let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
            db_with_contract(failing),
            evm_env(TaikoSpecId::UNZEN),
            StepGasProbeInspector::default(),
        );
        let inspected_result = inspected
            .call_tx(&tx_env(100_000))
            .unwrap_or_else(|err| panic!("{} inspected nonspawn errored: {err}", family.name()));
        let inspected_zk_gas = inspected.meter().expect("inspected meter").tx_zk_gas_used();
        let probe = inspected.inspector_mut::<StepGasProbeInspector>().unwrap();
        let failed_step = probe.steps.first().expect("failing opcode step");

        assert!(plain_result.is_halt());
        assert!(inspected_result.is_halt());
        assert!(!failed_step.selected_new_frame, "{} must not spawn", family.name());
        assert_ne!(
            failed_step.raw_gas,
            family.spawn_raw_gas(schedule),
            "{} nonspawn test must distinguish raw-gas sources",
            family.name()
        );
        assert!(!family.was_dispatched(probe, child), "{} must not dispatch", family.name());
        assert_eq!(inspected_zk_gas, expected_probe_zk_gas(probe, schedule), "{}", family.name());
        assert_eq!(plain_zk_gas, inspected_zk_gas, "{} nonspawn parity", family.name());
    }
}

#[test]
fn metered_paths_match_for_dynamic_opcode_and_custom_inspector_composition() {
    let dynamic = Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH2,
        0x01,
        0x00,
        opcode::PUSH1,
        0x00,
        opcode::KECCAK256,
        opcode::STOP,
    ]));
    let mut plain =
        TaikoEvmFactory.create_evm(db_with_contract(dynamic.clone()), evm_env(TaikoSpecId::UNZEN));
    let _ = plain.call_tx(&tx_env(100_000)).expect("plain dynamic opcode execution");
    let plain_zk_gas = plain.meter().expect("plain meter").tx_zk_gas_used();

    let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(dynamic),
        evm_env(TaikoSpecId::UNZEN),
        StepGasProbeInspector::default(),
    );
    let _ = inspected.call_tx(&tx_env(100_000)).expect("inspected dynamic opcode execution");
    let inspected_zk_gas = inspected.meter().expect("inspected meter").tx_zk_gas_used();
    let probe = inspected.inspector_mut::<StepGasProbeInspector>().unwrap();
    let keccak = probe
        .steps
        .iter()
        .find(|step| step.opcode == opcode::KECCAK256)
        .expect("custom inspector observes KECCAK256");

    assert!(keccak.raw_gas > 30, "memory expansion must contribute dynamic gas");
    assert!(!keccak.selected_new_frame);
    assert_eq!(inspected_zk_gas, expected_probe_zk_gas(probe, &UNZEN_ZK_GAS_SCHEDULE));
    assert_eq!(plain_zk_gas, inspected_zk_gas);
}

fn assert_spawn_limit_rejected_before_dispatch(family: SpawnFamily) {
    let schedule = &UNZEN_ZK_GAS_SCHEDULE;
    let child = Address::with_last_byte(0xD2);
    let spawn_charge = family.spawn_raw_gas(schedule) *
        u64::from(schedule.opcode_multipliers[usize::from(family.opcode())]);
    let admitted = family.prefix_zk_gas(schedule) + spawn_charge - 1;
    let reserved = schedule.block_limit - admitted;

    let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
        spawn_case_db(family, child),
        evm_env(TaikoSpecId::UNZEN),
        StepGasProbeInspector::default(),
    );
    inspected.reserve_block_zk_gas(reserved).expect("inspected reserve fits");
    let inspected_result = inspected.call_tx(&tx_env(500_000));
    let inspected_zk_gas = inspected.meter().expect("inspected meter").tx_zk_gas_used();
    let dispatched =
        family.was_dispatched(inspected.inspector_mut::<StepGasProbeInspector>().unwrap(), child);

    let mut plain =
        TaikoEvmFactory.create_evm(spawn_case_db(family, child), evm_env(TaikoSpecId::UNZEN));
    plain.reserve_block_zk_gas(reserved).expect("plain reserve fits");
    let plain_run = catch_unwind(AssertUnwindSafe(|| plain.call_tx(&tx_env(500_000))));
    assert!(
        plain_run.is_ok(),
        "{} plain path must refuse dispatch without a debug assertion",
        family.name()
    );
    let plain_result = plain_run.expect("panic checked above");
    let plain_zk_gas = plain.meter().expect("plain meter").tx_zk_gas_used();

    let inspected_error = inspected_result.expect_err("inspected wrapper charge must be fatal");
    let plain_error = plain_result.expect_err("plain wrapper charge must be fatal");
    for err in [inspected_error, plain_error] {
        assert!(ZkGasLimitExceeded::matches(&err), "{}: {err}", family.name());
    }
    assert!(!dispatched, "{} must not dispatch child work", family.name());
    assert_eq!(inspected_zk_gas, family.prefix_zk_gas(schedule), "{}", family.name());
    assert_eq!(plain_zk_gas, inspected_zk_gas, "{} fatal parity", family.name());
}

macro_rules! spawn_limit_test {
    ($name:ident, $family:expr) => {
        #[test]
        fn $name() {
            assert_spawn_limit_rejected_before_dispatch($family);
        }
    };
}

spawn_limit_test!(call_limit_rejection_prevents_child_dispatch, SpawnFamily::Call);
spawn_limit_test!(callcode_limit_rejection_prevents_child_dispatch, SpawnFamily::CallCode);
spawn_limit_test!(delegatecall_limit_rejection_prevents_child_dispatch, SpawnFamily::DelegateCall);
spawn_limit_test!(staticcall_limit_rejection_prevents_child_dispatch, SpawnFamily::StaticCall);
spawn_limit_test!(create_limit_rejection_prevents_child_dispatch, SpawnFamily::Create);
spawn_limit_test!(create2_limit_rejection_prevents_child_dispatch, SpawnFamily::Create2);

#[test]
fn transact_meters_each_run_from_zero_on_a_reused_evm() {
    // RPC helpers like `eth_estimateGas` build one EVM and re-run the same transaction many
    // times (initial run, optimistic run, binary search). Every run must meter against a fresh
    // transaction budget instead of inheriting the in-flight zk gas of the previous runs.
    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(simple_arithmetic_bytecode()), evm_env(TaikoSpecId::UNZEN));

    let _ = evm.call_tx(&tx_env(100_000)).expect("first run should execute");
    let first_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();
    assert!(first_run > 0, "the metered run must charge zk gas");

    let _ = evm.call_tx(&tx_env(100_000)).expect("second run should execute");
    let second_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();

    assert_eq!(
        second_run, first_run,
        "a reused EVM must not accumulate in-flight zk gas across transact calls"
    );
}

#[test]
fn inspected_transact_meters_each_run_from_zero_on_a_reused_evm() {
    // Same reused-EVM shape as the production-path test above, on the inspector metering path.
    let mut evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(simple_arithmetic_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );

    let _ = evm.call_tx(&tx_env(100_000)).expect("first run should execute");
    let first_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();
    assert!(first_run > 0, "the metered run must charge zk gas");

    let _ = evm.call_tx(&tx_env(100_000)).expect("second run should execute");
    let second_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();

    assert_eq!(
        second_run, first_run,
        "a reused EVM must not accumulate in-flight zk gas across transact calls"
    );
}

#[test]
fn disabled_per_transact_reset_preserves_executor_accumulation_semantics() {
    // The block executor calls `set_per_transact_zk_gas_reset_enabled(false)` and brackets
    // each transaction itself (reset, intrinsic charge, commit); with the entry reset
    // disabled, in-flight usage must keep accumulating across transact calls.
    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(simple_arithmetic_bytecode()), evm_env(TaikoSpecId::UNZEN));
    evm.set_per_transact_zk_gas_reset_enabled(false);

    let _ = evm.call_tx(&tx_env(100_000)).expect("first run should execute");
    let first_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();
    assert!(first_run > 0, "the metered run must charge zk gas");

    let _ = evm.call_tx(&tx_env(100_000)).expect("second run should execute");
    let second_run = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();

    assert_eq!(
        second_run,
        first_run * 2,
        "a disabled entry reset must preserve cross-transact accumulation for the executor"
    );
}

#[test]
fn reset_clears_step_bookkeeping_after_a_limit_exceeded_nested_call() {
    // A nested abort must leave no pending step that could charge into the next transaction.
    let cheap_target = Address::with_last_byte(0xEE);

    assert_no_step_bookkeeping_leak_across_transacts(
        limit_exceeding_keccak_bytecode(),
        cheap_target,
    );
}

#[test]
fn reset_clears_step_bookkeeping_after_repeated_near_spawn_sized_charges() {
    // Variant where ~250k-zk KECCAK256 iterations exhaust the remaining budget inside a nested
    // frame, exercising the same transaction reset after many charges close to one CALL estimate.
    assert_no_step_bookkeeping_leak_across_transacts(
        quarter_million_keccak_loop_bytecode(),
        Address::with_last_byte(0xEF),
    );
}

/// Runs the shared bookkeeping-leak scenario: a nested call chain to `buster_bytecode` busts the
/// zk gas limit on a reused EVM, then a cheap unrelated transaction must meter exactly like a fresh
/// EVM would.
fn assert_no_step_bookkeeping_leak_across_transacts(
    buster_bytecode: Bytecode,
    cheap_target: Address,
) {
    let mut evm = TaikoEvmFactory.create_evm_with_inspector(
        nested_limit_db(cheap_target, buster_bytecode.clone()),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let err = evm.call_tx(&tx_env(16_000_000)).expect_err("nested call must bust the limit");
    assert!(ZkGasLimitExceeded::matches(&err), "unexpected error: {err}");

    let _ = evm
        .call_tx(&cheap_tx_env(cheap_target))
        .expect("cheap tx should execute after the failure");
    let reused = evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();

    let mut fresh_evm = TaikoEvmFactory.create_evm_with_inspector(
        nested_limit_db(cheap_target, buster_bytecode),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let _ = fresh_evm.call_tx(&cheap_tx_env(cheap_target)).expect("cheap tx should execute");
    let fresh = fresh_evm.meter().expect("Unzen should install a meter").tx_zk_gas_used();

    assert_eq!(
        reused, fresh,
        "step bookkeeping left by a failed transaction must not leak into the next one"
    );
}

#[test]
fn reused_evm_replays_a_heavy_tx_without_tripping_the_block_limit() {
    // Regression for the observed `eth_estimateGas` failure: a transaction whose single run
    // costs ~68M zk gas (under the 100M Unzen block limit) was pushed over the limit by the
    // estimate flow's repeated simulations because the meter carried usage between runs.
    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(half_limit_keccak_bytecode()), evm_env(TaikoSpecId::UNZEN));

    for run in 0..4u32 {
        let result = evm
            .call_tx(&tx_env(5_000_000))
            .unwrap_or_else(|err| panic!("run {run} must not hit the zk gas limit: {err}"));
        assert!(result.is_success(), "run {run} must succeed: {:?}", result);
    }
}

/// Executes `bytecode` on Unzen through the production (no user inspector) and the inspected
/// metered path, asserting both halt with `expected_halt` and returning the per-tx zk gas
/// charged by each.
fn metered_paths_zk_gas_for_halting_tx(
    bytecode: Bytecode,
    gas_limit: u64,
    expected_halt: fn(&InstrStop) -> bool,
) -> (u64, u64) {
    let mut production_evm =
        TaikoEvmFactory.create_evm(db_with_contract(bytecode.clone()), evm_env(TaikoSpecId::UNZEN));
    let result = production_evm.call_tx(&tx_env(gas_limit)).expect("production path executes");
    assert!(
        result.is_halt() && expected_halt(&result.stop),
        "production path halted unexpectedly: {:?}",
        result,
    );
    let production_zk_gas =
        production_evm.meter().expect("production path installs a meter").tx_zk_gas_used();

    let mut inspector_evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(bytecode),
        evm_env(TaikoSpecId::UNZEN),
        NoopInspector::default(),
    );
    let result = inspector_evm.call_tx(&tx_env(gas_limit)).expect("inspector path executes");
    assert!(
        result.is_halt() && expected_halt(&result.stop),
        "inspector path halted unexpectedly: {:?}",
        result,
    );
    let inspector_zk_gas =
        inspector_evm.meter().expect("inspector path installs a meter").tx_zk_gas_used();

    (production_zk_gas, inspector_zk_gas)
}

#[test]
fn metered_paths_charge_forfeited_gas_for_an_oog_halting_step() {
    // The gas limit admits both `PUSH1` steps (3 gas each) but dies on `ADD`'s table-driven
    // static charge with 1 gas left. An `OutOfGas` halt forfeits all remaining gas
    // and that forfeiture is part of the step's zk gas charge committed in `header.difficulty`.
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let push_multiplier = u64::from(schedule.opcode_multipliers[usize::from(opcode::PUSH1)]);
    let add_multiplier = u64::from(schedule.opcode_multipliers[usize::from(opcode::ADD)]);
    let forfeited_gas = 1;
    let expected = 2 * 3 * push_multiplier + forfeited_gas * add_multiplier;

    let (production_zk_gas, inspector_zk_gas) =
        metered_paths_zk_gas_for_halting_tx(simple_arithmetic_bytecode(), 21_000 + 7, |reason| {
            reason.is_out_of_gas()
        });

    assert_eq!(
        production_zk_gas, expected,
        "OOG-halting step must charge the gas it forfeited via spend-all"
    );
    assert_eq!(
        inspector_zk_gas, expected,
        "inspector path must charge the OOG-halting step exactly like production"
    );
}

#[test]
fn metered_paths_charge_static_gas_zk_gas_for_a_stack_underflow_step() {
    // `ADD` on an empty stack: the static charge (3 gas) lands before the interpreter validates
    // the stack, so the halting step contributes `3 x multiplier`. Known cross-client
    // divergence: taiko-geth validates the stack before charging gas and meters 0 for this
    // step; the fix is tracked on the geth side, so this pins reth's committed value.
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let add_multiplier = u64::from(schedule.opcode_multipliers[usize::from(opcode::ADD)]);
    let expected = 3 * add_multiplier;

    let (production_zk_gas, inspector_zk_gas) =
        metered_paths_zk_gas_for_halting_tx(stack_underflow_bytecode(), 100_000, |reason| {
            matches!(reason, InstrStop::StackUnderflow)
        });

    assert_eq!(production_zk_gas, expected, "stack-underflow step must charge its static gas cost");
    assert_eq!(
        inspector_zk_gas, expected,
        "inspector path must charge the underflow-halting step exactly like production"
    );
}

#[test]
fn unzen_adapter_raises_dedicated_error_when_limit_is_exceeded() {
    let mut evm = TaikoEvmFactory.create_evm(
        db_with_contract(limit_exceeding_keccak_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
    );

    let err = evm.call_tx(&tx_env(16_000_000)).expect_err("Unzen tx should abort");

    assert!(ZkGasLimitExceeded::matches(&err), "{err}");
    assert!(evm.meter().is_some());
}

#[test]
fn unzen_default_create_evm_path_is_metered() {
    let mut evm = TaikoEvmFactory.create_evm(
        db_with_contract(limit_exceeding_keccak_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
    );

    assert!(evm.meter().is_some());
    assert!(evm.call_tx(&tx_env(16_000_000)).is_err());
}

#[test]
fn production_metered_path_stays_metered_when_noop_inspector_is_enabled() {
    let mut evm = TaikoEvmFactory.create_evm(
        db_with_contract(limit_exceeding_keccak_bytecode()),
        evm_env(TaikoSpecId::UNZEN),
    );

    evm.set_inspector(NoopInspector::default());
    let err = evm.call_tx(&tx_env(16_000_000)).expect_err("Unzen tx should stay metered");

    assert!(ZkGasLimitExceeded::matches(&err), "{err}");
}

#[test]
fn factory_installs_unzen_schedule() {
    let env = evm_env(TaikoSpecId::UNZEN);
    let evm = TaikoEvmFactory.create_evm(db_with_contract(limit_exceeding_keccak_bytecode()), env);
    let meter = evm.meter().expect("Unzen schedule should install a meter");

    assert!(std::ptr::eq(meter.schedule(), &UNZEN_ZK_GAS_SCHEDULE));
    assert_eq!(meter.schedule().block_limit, 100_000_000);
}

#[test]
fn taiko_zk_gas_evm_charge_tx_intrinsic_adds_intrinsic_to_in_flight_tx() {
    use crate::alloy::TaikoZkGasEvm;

    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(staticcall_identity_bytecode()), evm_env(TaikoSpecId::UNZEN));

    evm.charge_tx_intrinsic_zk_gas().expect("intrinsic should fit");
    let meter = evm.meter().expect("Unzen schedule installs a meter");
    assert_eq!(meter.tx_zk_gas_used(), meter.schedule().tx_intrinsic_zk_gas);
}

#[test]
fn taiko_zk_gas_evm_charge_tx_intrinsic_is_ok_when_metering_is_disabled() {
    use crate::alloy::TaikoZkGasEvm;

    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(staticcall_identity_bytecode()), evm_env(TaikoSpecId::SHASTA));

    assert!(evm.meter().is_none());
    evm.charge_tx_intrinsic_zk_gas().expect("disabled metering should be a no-op");
}

#[test]
fn non_unzen_default_create_evm_path_keeps_metering_disabled() {
    let mut evm = TaikoEvmFactory
        .create_evm(db_with_contract(simple_arithmetic_bytecode()), evm_env(TaikoSpecId::SHASTA));

    assert!(evm.meter().is_none());
    let _ = evm.call_tx(&tx_env(5_000_000)).expect("non-Unzen tx should stay on the legacy path");
}

fn evm_env(spec: TaikoSpecId) -> EthEvmEnv<TaikoEvmTypes> {
    let mut version = Version::new(spec.into());
    version.chain_id = 167;
    EthEvmEnv {
        spec,
        version,
        block: BlockEnvExt { gas_limit: U256::from(30_000_000), ..Default::default() },
    }
}

fn tx_env(gas_limit: u64) -> RecoveredTxEnvelope {
    call_tx(BENCH_TARGET, gas_limit)
}

fn call_tx(target: Address, gas_limit: u64) -> RecoveredTxEnvelope {
    Recovered::new_unchecked(
        TxEnvelope::Legacy(TxLegacy {
            chain_id: Some(167),
            to: TxKind::Call(target),
            gas_limit,
            ..Default::default()
        }),
        BENCH_CALLER,
    )
}

fn db_with_contract(bytecode: Bytecode) -> InMemoryDB {
    let mut db = InMemoryDB::default();
    db.insert_account_info(
        &BENCH_TARGET,
        AccountInfo::default().with_nonce(1).with_balance(BENCH_BALANCE).with_code(bytecode),
    );
    db.insert_account_info(&BENCH_CALLER, AccountInfo::default().with_balance(BENCH_BALANCE));
    db
}

fn staticcall_identity_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x00,
        opcode::PUSH1,
        0x00,
        opcode::PUSH1,
        0x00,
        opcode::PUSH1,
        0x00,
        opcode::PUSH1,
        0x04,
        opcode::PUSH2,
        0xff,
        0xff,
        opcode::STATICCALL,
        opcode::STOP,
    ]))
}

fn limit_exceeding_keccak_bytecode() -> Bytecode {
    // Hash 0x18_0000 (1.5 MiB) of zero memory from offset 0x20. Sized so the metered KECCAK256
    // cost busts the 100M Unzen block zk gas limit even after the recalibration lowered the
    // keccak256 opcode multiplier (85 -> 31).
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x20,
        opcode::PUSH3,
        0x18,
        0x00,
        0x00,
        opcode::KECCAK256,
        opcode::STOP,
    ]))
}

/// Pushes a zero-arg, zero-value `CALL` to `target` forwarding `gas`, then `STOP`.
fn call_into_bytecode(target: Address, gas: u32) -> Bytecode {
    let mut code = vec![
        opcode::PUSH1,
        0x00, // retLen
        opcode::PUSH1,
        0x00, // retOff
        opcode::PUSH1,
        0x00, // argLen
        opcode::PUSH1,
        0x00, // argOff
        opcode::PUSH1,
        0x00, // value
        opcode::PUSH20,
    ];
    code.extend_from_slice(target.as_slice());
    code.push(opcode::PUSH4);
    code.extend_from_slice(&gas.to_be_bytes());
    code.push(opcode::CALL);
    code.push(opcode::STOP);
    Bytecode::new_raw(Bytes::from(code))
}

/// `BENCH_TARGET` -> middle -> buster call chain that reaches the zk gas limit in the deepest
/// frame; `cheap_target` holds an unrelated cheap contract for the follow-up transaction.
fn nested_limit_db(cheap_target: Address, buster_bytecode: Bytecode) -> InMemoryDB {
    let middle = Address::with_last_byte(0xCA);
    let buster = Address::with_last_byte(0xDB);
    let mut db = db_with_contract(call_into_bytecode(middle, 15_000_000));
    insert_contract(&mut db, middle, call_into_bytecode(buster, 14_000_000));
    insert_contract(&mut db, buster, buster_bytecode);
    insert_contract(&mut db, cheap_target, simple_arithmetic_bytecode());
    db
}

/// Loops `KECCAK256` over a fixed ~42 KiB span so every iteration charges just under 250k zk
/// gas. The zk budget is exhausted long before the forwarded EVM gas.
fn quarter_million_keccak_loop_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH2,
        0xA7,
        0x60, // size: 42,848 bytes
        opcode::PUSH1,
        0x00,             // offset
        opcode::JUMPDEST, // pc = 5
        opcode::KECCAK256,
        opcode::POP,
        opcode::PUSH2,
        0xA7,
        0x60,
        opcode::PUSH1,
        0x00,
        opcode::PUSH1,
        0x05,
        opcode::JUMP,
    ]))
}

fn insert_contract(db: &mut InMemoryDB, address: Address, bytecode: Bytecode) {
    db.insert_account_info(&address, AccountInfo::default().with_nonce(1).with_code(bytecode));
}

/// A 100k-gas call from `BENCH_CALLER` to `target`.
fn cheap_tx_env(target: Address) -> RecoveredTxEnvelope {
    call_tx(target, 100_000)
}

fn half_limit_keccak_bytecode() -> Bytecode {
    // Same shape as `limit_exceeding_keccak_bytecode`, sized down so the memory expansion stops
    // near 1 MiB: one metered run costs ~68M zk gas — under the 100M Unzen block limit — while
    // two accumulated runs would bust it.
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x20,
        opcode::PUSH3,
        0x10,
        0x00,
        0x00,
        opcode::KECCAK256,
        opcode::STOP,
    ]))
}

fn simple_arithmetic_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x01,
        opcode::PUSH1,
        0x02,
        opcode::ADD,
        opcode::STOP,
    ]))
}

/// `ADD` with nothing on the stack: halts with a stack underflow after its static gas charge.
fn stack_underflow_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![opcode::ADD]))
}

#[test]
fn high_range_precompile_collision_resolves_to_failsafe_not_canonical() {
    // An `L1Sload`-style address whose low byte (0x01) collides with `ecrecover` but whose upper
    // bytes differ. Under the old low-byte keying this was charged `ecrecover`'s multiplier; with
    // full-address keying it must fall back to the fail-safe, since no such precompile exists in
    // the Unzen fork.
    let collider = address!("0x1670000000000000000000000000000000010001");
    let ecrecover = Address::with_last_byte(0x01);

    assert_eq!(
        UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&ecrecover),
        47,
        "canonical ecrecover should keep its multiplier"
    );
    assert_eq!(
        UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&collider),
        FAILSAFE_MULTIPLIER,
        "high-range collider should resolve to the fail-safe, not ecrecover's multiplier"
    );

    // A second collider on a different low byte (identity, 0x04) — confirms the fix is not a
    // one-off carve-out for 0x01: every canonical precompile had a potential high-range collider.
    let identity_collider = address!("0x1670000000000000000000000000000000010004");
    assert_eq!(
        UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&identity_collider),
        FAILSAFE_MULTIPLIER,
        "identity collider should resolve to the fail-safe"
    );
}

#[test]
fn full_address_lookup_preserves_canonical_precompile_multipliers() {
    // The non-BLS precompiles (0x01..=0x0a) keep their pre-fix multipliers; the BLS12 precompiles
    // keep the same values but now sit at their canonical Osaka addresses (0x0b..=0x11), so the
    // stale draft keys 0x12/0x13 fall back to the fail-safe.
    let default_expected: [(u8, u16); 17] = [
        (0x01, 47),
        (0x02, 10),
        (0x03, 4),
        (0x04, 6),
        (0x05, 154),
        (0x06, 19),
        (0x07, 58),
        (0x08, 54),
        (0x09, 166),
        (0x0a, 859),
        (0x0b, 201),
        (0x0c, 93),
        (0x0d, 230),
        (0x0e, 71),
        (0x0f, 365),
        (0x10, 246),
        (0x11, 208),
    ];
    for (byte, multiplier) in default_expected {
        assert_eq!(
            UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&Address::with_last_byte(byte)),
            multiplier,
            "default precompile {byte:#04x}"
        );
    }

    // The obsolete draft keys 0x12/0x13 are no longer listed — the spec moved the BLS12
    // precompiles down to their canonical Osaka addresses — and out-of-range bytes fall back to
    // the fail-safe.
    for byte in [0x12_u8, 0x13, 0x14] {
        assert_eq!(
            UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&Address::with_last_byte(byte)),
            FAILSAFE_MULTIPLIER,
            "default: unlisted byte {byte:#04x}"
        );
    }
}

#[test]
fn precompile_tables_have_no_duplicate_addresses() {
    let mut seen = std::collections::HashSet::new();
    for (addr, _) in UNZEN_ZK_GAS_SCHEDULE.precompile_multipliers {
        assert!(seen.insert(addr), "default precompile table has duplicate address {addr}");
    }
}

#[test]
fn unzen_schedule_meters_p256verify() {
    // p256verify (RIP-7212) lives at 0x0000…0100 — outside the canonical 0x..XX
    // precompile range. Osaka's precompile set (which Unzen maps to) makes it active, so
    // it must carry a real multiplier on the default schedule instead of the
    // fail-safe that would truncate any calling transaction.
    let p256verify = address!("0x0000000000000000000000000000000000000100");

    assert_eq!(
        UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&p256verify),
        163,
        "default Unzen schedule must meter p256verify at 163"
    );
}

#[test]
fn unzen_schedule_meters_clz() {
    // CLZ (EIP-7939) is added in Osaka at opcode 0x1e, which Unzen maps to. Without an explicit
    // entry the fail-safe multiplier (u16::MAX) would brick any block using the opcode, so the
    // default schedule must meter it at the spec value.
    assert_eq!(
        UNZEN_ZK_GAS_SCHEDULE.opcode_multipliers[0x1e], 14,
        "default Unzen schedule must meter clz at 14"
    );
}

#[test]
fn metered_paths_agree_on_wide_memory_length_charges() {
    let cases: &[(u8, usize, u64)] = &[
        (0x20, 1, 30),
        (0x37, 2, 3),
        (0x39, 2, 3),
        (0x3c, 3, 100),
        (0x5e, 2, 3),
        (0xa0, 1, 375),
        (0xa1, 1, 375),
        (0xa2, 1, 375),
        (0xa3, 1, 375),
        (0xa4, 1, 375),
    ];
    let lengths: &[(&[u8], bool)] = &[
        (&[0xff; 4], true),
        (&[1, 0, 0, 0, 0], true),
        (&[0xff; 8], true),
        (&[1, 0, 0, 0, 0, 0, 0, 0, 0], false),
    ];
    for &(op, zero_args, static_gas) in cases {
        for &(length, spends_all) in lengths {
            let mut code = vec![opcode::PUSH1 + length.len() as u8 - 1];
            code.extend_from_slice(length);
            code.extend(std::iter::repeat_n(opcode::PUSH0, zero_args));
            code.push(op);
            let bytecode = Bytecode::new_raw(Bytes::from(code));
            let mut plain = TaikoEvmFactory
                .create_evm(db_with_contract(bytecode.clone()), evm_env(TaikoSpecId::UNZEN));
            let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
                db_with_contract(bytecode),
                evm_env(TaikoSpecId::UNZEN),
                StepGasProbeInspector::default(),
            );
            let plain_result = plain.transact(&tx_env(100_000)).map(ExecutedTx::detach).unwrap();
            let inspected_result =
                inspected.transact(&tx_env(100_000)).map(ExecutedTx::detach).unwrap();
            assert_eq!(plain_result, inspected_result, "opcode {op:#x}, length {length:?}");
            let step =
                inspected.inspector_mut::<StepGasProbeInspector>().unwrap().steps.last().unwrap();
            assert_eq!(step.opcode, op);
            // The tx starts with 79,000 execution gas; PUSHn costs 3 and each PUSH0 costs 2.
            let expected_raw =
                if spends_all { 79_000 - 3 - 2 * zero_args as u64 } else { static_gas };
            assert_eq!(step.raw_gas, expected_raw, "opcode {op:#x}, length {length:?}");
            assert_eq!(
                plain.meter().unwrap().tx_zk_gas_used(),
                inspected.meter().unwrap().tx_zk_gas_used(),
                "opcode {op:#x}, length {length:?}",
            );
        }
    }
}
