//! Tests for the Unzen zk gas schedule, the meter and both metered execution paths.

use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U256, address};
use evm2::{
    AccountInfo, Inspector,
    bytecode::Bytecode,
    env::BlockEnvExt,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    evm::InMemoryDB,
    interpreter::{InstrStop, Interpreter, Message, MessageResult, op as opcode},
};

use crate::{
    evm::{TaikoEvm, TaikoEvmTypes},
    factory::TaikoEvmFactory,
    spec::TaikoSpecId,
};

use super::{
    adapter::ZkGasLimitExceeded,
    meter::{ZkGasMeter, ZkGasOutcome},
    schedule::{FAILSAFE_MULTIPLIER, ZkGasSchedule, schedule_for},
    unzen::UNZEN_ZK_GAS_SCHEDULE,
};

const BENCH_CALLER: Address = Address::repeat_byte(0xee);
const BENCH_TARGET: Address = Address::repeat_byte(0xff);
/// Contract called by [`BENCH_TARGET`]. Its address fits one `PUSH1`.
const CHILD: Address = Address::with_last_byte(0xBB);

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
fn unzen_schedule_uses_the_spec_constants() {
    let schedule = &UNZEN_ZK_GAS_SCHEDULE;
    assert_eq!(schedule.block_limit, 100_000_000);
    assert_eq!(schedule.tx_intrinsic_zk_gas, 243_000);

    assert_eq!(schedule.spawn_estimates.call, 12_500);
    assert_eq!(schedule.spawn_estimates.callcode, 12_500);
    assert_eq!(schedule.spawn_estimates.delegatecall, 3_500);
    assert_eq!(schedule.spawn_estimates.staticcall, 3_500);
    assert_eq!(schedule.spawn_estimates.create, 37_000);
    assert_eq!(schedule.spawn_estimates.create2, 44_500);

    assert_eq!(schedule.opcode_multipliers[0x20], 31); // keccak256
    assert_eq!(schedule.opcode_multipliers[0xf1], 20); // call
    assert_eq!(schedule.opcode_multipliers[0x1e], 14); // clz, active since Osaka
    assert_eq!(schedule.opcode_multipliers[0xfe], 0); // invalid (terminal)
    assert_eq!(schedule.opcode_multipliers[0xac], FAILSAFE_MULTIPLIER); // unlisted
}

#[test]
fn precompile_multipliers_are_keyed_by_full_address() {
    let multiplier = |address| UNZEN_ZK_GAS_SCHEDULE.precompile_multiplier(&address);
    let canonical = [47, 10, 4, 6, 154, 19, 58, 54, 166, 859, 201, 93, 230, 71, 365, 246, 208];
    for (byte, expected) in (0x01..).zip(canonical) {
        assert_eq!(multiplier(Address::with_last_byte(byte)), expected, "{byte:#04x}");
    }
    // Osaka activates p256verify outside the one-byte range.
    assert_eq!(multiplier(address!("0x0000000000000000000000000000000000000100")), 163);
    // The low byte matches ecrecover, but no such precompile exists.
    let collider = address!("0x1670000000000000000000000000000000010001");
    for unlisted in [Address::with_last_byte(0x12), Address::with_last_byte(0x13), collider] {
        assert_eq!(multiplier(unlisted), FAILSAFE_MULTIPLIER, "{unlisted}");
    }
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
fn meter_treats_overflow_and_an_unaffordable_intrinsic_as_limit_exceeded() {
    let schedule = &UNZEN_ZK_GAS_SCHEDULE;
    let mut meter = ZkGasMeter::new(schedule);
    let ecrecover = Address::with_last_byte(0x01);

    // The multipliers of ADD and ecrecover are 19 and 47.
    assert_eq!(meter.charge_opcode(0x01, u64::MAX / 19 + 1), Err(ZkGasOutcome::LimitExceeded));
    assert_eq!(
        meter.charge_precompile(&ecrecover, u64::MAX / 47 + 1),
        Err(ZkGasOutcome::LimitExceeded)
    );

    let reserved = schedule.block_limit - schedule.tx_intrinsic_zk_gas + 1;
    meter.reserve_block_budget(reserved).unwrap();
    assert_eq!(meter.charge_tx_intrinsic(), Err(ZkGasOutcome::LimitExceeded));
}

#[test]
fn meter_allows_exactly_remaining_block_budget() {
    let schedule = schedule_for(TaikoSpecId::UNZEN).expect("Unzen schedule");
    let mut meter = ZkGasMeter::new(schedule);

    meter.charge_opcode(0xf0, schedule.block_limit - 1).expect("prefill");
    meter.commit_transaction().expect("commit");

    assert_eq!(meter.block_zk_gas_used(), schedule.block_limit - 1);

    assert_eq!(meter.charge_opcode(0xf0, 2), Err(ZkGasOutcome::LimitExceeded));
    meter.charge_opcode(0xf0, 1).expect("remaining budget");
    meter.commit_transaction().expect("commit");

    assert_eq!(meter.block_zk_gas_used(), schedule.block_limit);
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

/// Records the opcode and EVM gas cost of every step, and whether a step ran a child.
#[derive(Default)]
struct StepGasProbe {
    steps: Vec<(u8, u64)>,
    spawned: bool,
}

impl Inspector<TaikoEvmTypes> for StepGasProbe {
    fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        self.steps.push((interp.opcode(), interp.gas().remaining()));
    }

    fn step_end(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        let (_, gas) = self.steps.last_mut().unwrap();
        *gas = gas.saturating_sub(interp.gas().remaining());
    }

    fn call(
        &mut self,
        _interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        _inputs: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        self.spawned = !self.steps.is_empty();
        None
    }

    fn create(
        &mut self,
        interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
        inputs: &mut Message<TaikoEvmTypes>,
    ) -> Option<MessageResult<TaikoEvmTypes>> {
        self.call(interp, inputs)
    }
}

#[test]
fn precompile_dispatch_pays_the_estimate_and_the_native_gas() {
    for inspected in [false, true] {
        let mut evm = unzen_evm(db_with_contract(call_code(opcode::STATICCALL, 4)), inspected);
        assert!(evm.call_tx(&tx_env(100_000)).unwrap().is_success());
        // Four PUSH0s, PUSH1, PUSH2, the STATICCALL estimate and 15 gas of the identity precompile.
        assert_eq!(tx_zk_gas(&evm), 4 * 26 + 27 + 24 + 3_500 * 23 + 15 * 6, "{inspected}");
    }
}

#[test]
fn precompile_metering_snapshots_gas_before_inner_call_end_mutation() {
    #[derive(Default)]
    struct SpendAllPrecompileGas {
        observed_precompile: bool,
    }

    impl Inspector<TaikoEvmTypes> for SpendAllPrecompileGas {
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

    let mut evm = unzen_evm(db_with_contract(call_code(opcode::STATICCALL, 4)), false);
    evm.set_inspector(SpendAllPrecompileGas::default());
    assert!(evm.call_tx(&tx_env(100_000)).unwrap().is_success());
    assert!(evm.inspector_mut::<SpendAllPrecompileGas>().unwrap().observed_precompile);
    assert_eq!(tx_zk_gas(&evm), 4 * 26 + 27 + 24 + 3_500 * 23 + 15 * 6);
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

    let mut evm = unzen_evm(db_with_contract(call_code(opcode::STATICCALL, 4)), false);
    evm.set_inspector(OverrideIdentity);
    assert!(evm.call_tx(&tx_env(100_000)).unwrap().is_success());
    // The override spent no native gas.
    assert_eq!(tx_zk_gas(&evm), 4 * 26 + 27 + 24 + 3_500 * 23);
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

            let expected_stop = match length {
                0 | 33 => InstrStop::Stop,
                0x1_0000_0000_0000_0000 => InstrStop::InvalidOperandOOG,
                _ => InstrStop::OutOfGas,
            };

            for inspected in [false, true] {
                let mut evm = unzen_evm(db_with_contract(code.clone()), inspected);
                let result = evm.call_tx(&tx_env(100_000)).expect("length operand tx executes");
                let label = format!("opcode {op:#x}, length {length}, inspected {inspected}");
                assert_eq!(result.stop, expected_stop, "{label}");
                assert_eq!(tx_zk_gas(&evm), expected_zk_gas, "{label}");
                if let Some(probe) = evm.inspector_mut::<StepGasProbe>() {
                    let step = probe.steps.iter().find(|(opcode, _)| *opcode == op).unwrap();
                    assert_eq!(step.1, step_gas, "{label}");
                }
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
        assert_eq!(
            halting_zk_gas(&[opcode::PUSH5, 1, 0, 0, 0, 0, op], 100_000, InstrStop::StackUnderflow),
            27 + static_zk_gas,
            "opcode {op:#x}",
        );
    }

    // LOG4 checks its length before popping topics, so missing topics do not mask dynamic OOG.
    let log = [opcode::PUSH5, 1, 0, 0, 0, 0, opcode::PUSH0, opcode::LOG4];
    assert_eq!(
        halting_zk_gas(&log, 100_000, InstrStop::OutOfGas),
        158_043, // 27 + 26 + (79_000 - 5) * 2
    );

    // In a static child the same LOG4 must fail before converting its length or reading topics.
    for inspected in [false, true] {
        let mut db = db_with_contract(call_code(opcode::STATICCALL, 0xBB));
        insert_contract(&mut db, CHILD, log);
        let mut evm = unzen_evm(db, inspected);
        assert!(evm.call_tx(&tx_env(100_000)).expect("static call executes").is_success());
        // Parent pushes: 155; STATICCALL: 3_500 * 23; child pushes: 53; static LOG4: 375 * 2.
        assert_eq!(tx_zk_gas(&evm), 81_458);
    }
}

#[test]
fn spawn_opcodes_pay_the_estimate_before_the_child_runs() {
    // zk gas of the pushes before the opcode, of its estimate, and of the bare opcode on an empty
    // stack, which only pays its static gas. The child runs one PUSH0 for 26 zk gas.
    for (op, prefix, estimate, empty_stack) in [
        (opcode::CALL, 5 * 26 + 27 + 24, 250_000, 2_000),
        (opcode::CALLCODE, 5 * 26 + 27 + 24, 250_000, 2_000),
        (opcode::DELEGATECALL, 4 * 26 + 27 + 24, 59_500, 1_700),
        (opcode::STATICCALL, 4 * 26 + 27 + 24, 80_500, 2_300),
        (opcode::CREATE, 3 * 26 + 2 * 27 + 60, 37_000, 0),
        (opcode::CREATE2, 4 * 26 + 2 * 27 + 60, 44_500, 0),
    ] {
        for inspected in [false, true] {
            let label = format!("opcode {op:#x}, inspected {inspected}");
            let total = prefix + estimate + 26;
            let mut evm = spawning_evm(op, total, inspected);
            assert!(evm.call_tx(&tx_env(500_000)).unwrap().is_success(), "{label}");
            assert_eq!(tx_zk_gas(&evm), total, "{label}");
            if let Some(probe) = evm.inspector_mut::<StepGasProbe>() {
                assert!(probe.spawned, "{label}");
            }

            // One zk gas short of the estimate: no child work is charged or shown to a tracer.
            let mut evm = spawning_evm(op, prefix + estimate - 1, inspected);
            let err = evm.call_tx(&tx_env(500_000)).unwrap_err();
            assert!(ZkGasLimitExceeded::matches(&err), "{label}: {err}");
            assert_eq!(tx_zk_gas(&evm), prefix, "{label}");
            if let Some(probe) = evm.inspector_mut::<StepGasProbe>() {
                assert!(!probe.spawned, "{label}");
            }
        }
        assert_eq!(halting_zk_gas(&[op], 100_000, InstrStop::StackUnderflow), empty_stack);
    }
}

#[test]
fn transact_meters_each_run_from_zero_on_a_reused_evm() {
    // RPC helpers like `eth_estimateGas` build one EVM and re-run the same transaction many
    // times. Hashing 1 MiB of zero memory costs about 74M zk gas, so two accumulated runs would
    // pass the 100M block limit.
    let code = [opcode::PUSH1, 0x20, opcode::PUSH3, 0x10, 0, 0, opcode::KECCAK256, opcode::STOP];
    for inspected in [false, true] {
        let mut evm = unzen_evm(db_with_contract(code), inspected);
        assert!(evm.call_tx(&tx_env(5_000_000)).unwrap().is_success());
        let first_run = tx_zk_gas(&evm);
        assert!(evm.call_tx(&tx_env(5_000_000)).unwrap().is_success());
        assert_eq!(tx_zk_gas(&evm), first_run);
    }
}

#[test]
fn limit_abort_in_a_child_leaves_no_charge_for_the_next_transaction() {
    for inspected in [false, true] {
        // The budget ends one zk gas before the child's PUSH0.
        let mut evm = spawning_evm(opcode::CALL, 181 + 250_000 + 25, inspected);
        let err = evm.call_tx(&tx_env(500_000)).unwrap_err();
        assert!(ZkGasLimitExceeded::matches(&err), "{err}");
        assert_eq!(tx_zk_gas(&evm), 181 + 250_000);

        assert!(evm.call_tx(&call_tx(CHILD, 100_000)).unwrap().is_success());
        assert_eq!(tx_zk_gas(&evm), 26);
    }
}

#[test]
fn oog_step_pays_for_the_gas_it_forfeits() {
    // ADD has 1 gas left for its static charge of 3 and forfeits it. The total feeds the Unzen
    // header difficulty.
    let code = [opcode::PUSH1, 1, opcode::PUSH1, 2, opcode::ADD];
    assert_eq!(halting_zk_gas(&code, 21_000 + 7, InstrStop::OutOfGas), 2 * 27 + 19);
}

/// Runs `code` on the plain and the inspected path. Both must halt with `stop` and charge the
/// returned zk gas.
fn halting_zk_gas(code: &[u8], gas_limit: u64, stop: InstrStop) -> u64 {
    let [plain, inspected] = [false, true].map(|inspected| {
        let mut evm = unzen_evm(db_with_contract(code.to_vec()), inspected);
        assert_eq!(evm.call_tx(&tx_env(gas_limit)).unwrap().stop, stop, "inspected {inspected}");
        tx_zk_gas(&evm)
    });
    assert_eq!(plain, inspected);
    plain
}

/// An Unzen EVM over `db`, with a [`StepGasProbe`] installed when `inspected`.
fn unzen_evm(db: InMemoryDB, inspected: bool) -> TaikoEvm<'static> {
    let block = BlockEnvExt { gas_limit: U256::from(30_000_000), ..Default::default() };
    let env = TaikoEvmFactory.evm_env(TaikoSpecId::UNZEN, block, 167);
    let mut evm = TaikoEvmFactory.create_evm(db, env);
    if inspected {
        evm.set_inspector(StepGasProbe::default());
    }
    evm
}

/// An Unzen EVM with `budget` zk gas left, whose [`BENCH_TARGET`] uses `op` to run a child that
/// executes one PUSH0.
fn spawning_evm(op: u8, budget: u64, inspected: bool) -> TaikoEvm<'static> {
    let code = match op {
        // Store the init code in memory, then create with an empty salt and value.
        opcode::CREATE | opcode::CREATE2 => {
            let mut code = vec![opcode::PUSH1, opcode::PUSH0, opcode::PUSH0, opcode::MSTORE8];
            code.extend((op == opcode::CREATE2).then_some(opcode::PUSH0));
            code.extend([opcode::PUSH1, 1, opcode::PUSH0, opcode::PUSH0, op, opcode::STOP]);
            code
        }
        _ => call_code(op, 0xBB),
    };
    let mut db = db_with_contract(code);
    insert_contract(&mut db, CHILD, [opcode::PUSH0, opcode::STOP]);
    let mut evm = unzen_evm(db, inspected);
    let reserved = UNZEN_ZK_GAS_SCHEDULE.block_limit - budget;
    evm.meter_mut().unwrap().reserve_block_budget(reserved).unwrap();
    evm
}

fn tx_zk_gas(evm: &TaikoEvm<'_>) -> u64 {
    evm.meter().expect("Unzen should install a meter").tx_zk_gas_used()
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

fn db_with_contract(code: impl Into<Bytes>) -> InMemoryDB {
    let mut db = InMemoryDB::default();
    insert_contract(&mut db, BENCH_TARGET, code);
    db
}

fn insert_contract(db: &mut InMemoryDB, address: Address, code: impl Into<Bytes>) {
    let account = AccountInfo::default().with_nonce(1).with_code(Bytecode::new_raw(code.into()));
    db.insert_account_info(&address, account);
}

/// Calls the one-byte address `target` with 65,535 gas, no input and no value, then stops.
fn call_code(op: u8, target: u8) -> Vec<u8> {
    let zero_args = if matches!(op, opcode::CALL | opcode::CALLCODE) { 5 } else { 4 };
    let mut code = vec![opcode::PUSH0; zero_args];
    code.extend([opcode::PUSH1, target, opcode::PUSH2, 0xff, 0xff, op, opcode::STOP]);
    code
}
