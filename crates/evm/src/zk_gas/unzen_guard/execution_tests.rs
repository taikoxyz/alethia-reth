use super::*;
use crate::zk_gas::unzen_guard::{self, UnzenGuardMode, UnzenGuardReserves};
use alloy_primitives::U256;
fn ecmul_i0_order() -> U256 {
    U256::from_be_bytes(alloy_primitives::hex!(
        "30644e72e131a029b85045b68181585d2833e84879b9709143e1f593f0000001"
    ))
}

fn ecmul_i0_input(x: U256, y: U256, scalar: U256) -> Vec<u8> {
    [x.to_be_bytes::<32>(), y.to_be_bytes::<32>(), scalar.to_be_bytes::<32>()].concat()
}

#[test]
fn zk_gas_ecmul_i0_selector_padding_truncation_and_reduction() {
    let order = ecmul_i0_order();
    // Golden values computed with unbounded integer subtraction of the group order,
    // followed by the reduced scalar's bit length and population count.
    let lengths = [0, 1, 63, 64, 65, 95, 96, 97, 128];
    for (scalar, expected) in [
        (U256::ZERO, [0; 9]),
        (order, [0, 0, 0, 0, 256, 354, 0, 0, 0]),
        (order + U256::from(1), [0, 0, 0, 0, 256, 354, 2, 2, 2]),
        (order + U256::from(2), [0, 0, 0, 0, 256, 354, 3, 3, 3]),
        (U256::MAX, [0, 0, 0, 0, 397, 396, 396, 396, 396]),
    ] {
        let mut input = ecmul_i0_input(U256::from(1), U256::from(2), scalar);
        input.extend_from_slice(&[0xff; 32]);
        for (length, work) in lengths.into_iter().zip(expected) {
            assert_eq!(
                unzen_guard::bn254_work_units(&input[..length]),
                work,
                "scalar={scalar}, length={length}"
            );
        }
    }
}

fn ecmul_i0_call_bytecode(allowance: u64) -> Bytecode {
    let mut code = vec![opcode::CALLDATASIZE, opcode::PUSH0, opcode::PUSH0, opcode::CALLDATACOPY];
    for (offset, poison) in [(128, 0xa5), (160, 0x5a)] {
        code.push(opcode::PUSH32);
        code.extend_from_slice(&[poison; 32]);
        code.extend(push_u64(offset));
        code.push(opcode::MSTORE);
    }
    // Return output64, child status32 and RETURNDATASIZE32 to the test caller.
    code.extend(push_u64(64));
    code.extend(push_u64(128));
    code.extend([opcode::CALLDATASIZE, opcode::PUSH0, opcode::PUSH1, 7]);
    code.extend(push_u64(allowance));
    code.push(opcode::STATICCALL);
    code.extend(push_u64(192));
    code.extend([opcode::MSTORE, opcode::RETURNDATASIZE]);
    code.extend(push_u64(224));
    code.push(opcode::MSTORE);
    code.extend(push_u64(128));
    code.extend(push_u64(128));
    code.push(opcode::RETURN);
    Bytecode::new_raw(Bytes::from(code))
}

struct EcmulResultRewritingInspector;

impl<CTX> Inspector<CTX, EthInterpreter> for EcmulResultRewritingInspector {
    fn call_end(&mut self, _context: &mut CTX, inputs: &CallInputs, outcome: &mut CallOutcome) {
        if inputs.bytecode_address == Address::with_last_byte(7) {
            use reth_revm::interpreter::InstructionResult;
            outcome.result.result = if outcome.result.result.is_ok() {
                InstructionResult::Revert
            } else {
                InstructionResult::Return
            };
        }
    }
}

#[test]
fn unzen_guard_seals_ecmul_success_before_inspector_rewrites_result() {
    for (allowance, expected) in [(6_000, 3), (5_999, 0)] {
        let mut evm = TaikoEvmFactory.create_evm_with_inspector(
            db_with_contract(ecmul_i0_call_bytecode(allowance)),
            evm_env(TaikoSpecId::SHASTA),
            EcmulResultRewritingInspector,
        );
        evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
        let mut tx = tx_env(1_000_000);
        tx.data = Bytes::from(ecmul_i0_input(U256::from(1), U256::from(2), U256::from(2)));
        let execution = evm.transact(tx).unwrap();
        let output = execution.result.output().unwrap();
        assert_eq!(output[95], u8::from(expected == 0), "parent sees rewritten child status");
        evm.commit_transaction_zk_gas().unwrap();
        assert_eq!(
            evm.unzen_guard_reserves().unwrap().unwrap().successful_ecmul_work_units,
            expected,
        );
    }
}

fn push_u64(value: u64) -> Vec<u8> {
    if value == 0 {
        return vec![opcode::PUSH0];
    }
    let bytes = value.to_be_bytes();
    let first = bytes.iter().position(|byte| *byte != 0).expect("nonzero value");
    let significant = &bytes[first..];
    let mut output = Vec::with_capacity(significant.len() + 1);
    output.push(0x5f + significant.len() as u8);
    output.extend_from_slice(significant);
    output
}

struct SyntheticEcmulInspector;

impl<CTX> Inspector<CTX, EthInterpreter> for SyntheticEcmulInspector {
    fn call(&mut self, _context: &mut CTX, inputs: &mut CallInputs) -> Option<CallOutcome> {
        if inputs.bytecode_address != Address::with_last_byte(7) {
            return None;
        }
        // Return a tagged success while skipping the provider altogether.
        let mut outcome =
            CallOutcome::new_oog(inputs.gas_limit, inputs.return_memory_offset.clone(), 0);
        outcome.result.result = reth_revm::interpreter::InstructionResult::Return;
        outcome.was_precompile_called = true;
        Some(outcome)
    }
}

#[test]
fn synthetic_precompile_success_contributes_no_work() {
    let mut evm = TaikoEvmFactory.create_evm_with_inspector(
        db_with_contract(ecmul_i0_call_bytecode(6_000)),
        evm_env(TaikoSpecId::SHASTA),
        SyntheticEcmulInspector,
    );
    evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
    let mut tx = tx_env(1_000_000);
    tx.data = Bytes::from(ecmul_i0_input(U256::from(1), U256::from(2), U256::from(2)));
    let execution = evm.transact(tx).unwrap();
    assert_eq!(execution.result.output().unwrap()[95], 1);
    evm.commit_transaction_zk_gas().unwrap();
    assert_eq!(evm.unzen_guard_reserves().unwrap().unwrap().successful_ecmul_work_units, 0);
}

#[test]
fn nested_revert_discard_and_system_call_keep_independent_prefixes() {
    use alloy_primitives::B256;
    use reth_revm::context_interface::transaction::{AccessList, AccessListItem};
    let mut code = ecmul_i0_call_bytecode(6_000).original_bytes().to_vec();
    *code.last_mut().unwrap() = opcode::REVERT;
    let mut expected = None;
    for inspected in [false, true] {
        let db = db_with_contract(Bytecode::new_raw(Bytes::from(code.clone())));
        let mut evm = if inspected {
            TaikoEvmFactory.create_evm_with_inspector(
                db,
                evm_env(TaikoSpecId::UNZEN),
                NoOpInspector,
            )
        } else {
            TaikoEvmFactory.create_evm(db, evm_env(TaikoSpecId::UNZEN))
        };
        evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
        let mut tx = tx_env(1_000_000);
        tx.data = Bytes::from(ecmul_i0_input(U256::from(1), U256::from(2), U256::from(2)));
        tx.tx_type = 2;
        tx.access_list = AccessList(vec![
            AccessListItem {
                address: BENCH_TARGET,
                storage_keys: vec![
                    B256::ZERO,
                    B256::from((U256::from(1) << 32_u32).to_be_bytes::<32>()),
                ],
            },
            AccessListItem { address: BENCH_TARGET, storage_keys: vec![B256::with_last_byte(1)] },
        ]);
        let output = evm.transact(tx.clone()).unwrap();
        assert!(matches!(output.result, ExecutionResult::Revert { .. }));
        evm.reset_transaction_zk_gas();
        assert_eq!(evm.unzen_guard_reserves().unwrap().unwrap(), Default::default());
        let (attempted, count) = evm.attempted_unzen_guard_reserves().unwrap();
        assert_eq!(count, 1);
        assert_eq!(attempted.unwrap().successful_ecmul_work_units, 3);
        assert_eq!(evm.transact(tx).unwrap(), output);
        let before = evm.attempted_unzen_guard_reserves();
        let _ = evm.transact_system_call(BENCH_CALLER, BENCH_TARGET, Bytes::new()).unwrap();
        assert_eq!(evm.attempted_unzen_guard_reserves(), before);
        evm.commit_transaction_zk_gas().unwrap();
        let r = evm.unzen_guard_reserves().unwrap().unwrap();
        assert_eq!(r.successful_ecmul_work_units, 3);
        assert_eq!(
            (
                r.effective_access_list_items,
                r.raw_access_list_storage_keys,
                r.access_list_same_low32_pairs,
                r.access_list_other_key_pairs,
                r.access_list_address_pairs
            ),
            (2, 3, 1, 2, 1)
        );
        // STATICCALL: Q=32, N=4, M=2, C=ceil((4+4*2)/5)=3.
        assert_eq!(r.account_journal_work_units, 108);
        assert_eq!(r.account_cache_work_units, 24);
        if let Some(other) = expected {
            assert_eq!(other, r)
        }
        expected = Some(r);
        evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
        assert_eq!(evm.attempted_unzen_guard_reserves(), Some((Ok(Default::default()), 0)));
    }
}

#[test]
fn storage_receipts_measure_real_work_on_plain_and_inspected_paths() {
    let code = Bytecode::new_raw(Bytes::from_static(&[
        opcode::PUSH1,
        1,
        opcode::PUSH0,
        opcode::SSTORE,
        opcode::PUSH0,
        opcode::SLOAD,
        opcode::POP,
        opcode::PUSH1,
        1,
        opcode::PUSH0,
        opcode::TSTORE,
        opcode::PUSH0,
        opcode::TLOAD,
        opcode::POP,
        opcode::STOP,
    ]));
    let mut expected = None;
    for inspected in [false, true] {
        for mode in [UnzenGuardMode::Disabled, UnzenGuardMode::Shadow] {
            let db = db_with_contract(code.clone());
            let mut evm = if inspected {
                TaikoEvmFactory.create_evm_with_inspector(
                    db,
                    evm_env(TaikoSpecId::UNZEN),
                    NoOpInspector,
                )
            } else {
                TaikoEvmFactory.create_evm(db, evm_env(TaikoSpecId::UNZEN))
            };
            evm.set_unzen_guard_mode(mode);
            let result = evm.transact(tx_env(1_000_000)).unwrap();
            assert!(result.result.is_success());
            let raw = evm.commit_transaction_zk_gas().unwrap().unwrap();
            if let Some((other_result, other_raw)) = expected.as_ref() {
                assert_eq!(other_result, &result);
                assert_eq!(*other_raw, raw);
            }
            expected = Some((result, raw));
            if mode == UnzenGuardMode::Shadow {
                let reserves = evm.unzen_guard_reserves().unwrap().unwrap();
                assert_eq!(reserves.storage_journal_work_units, 9);
                assert_eq!(reserves.storage_transition_work_units, 3);
                // SSTORE+SLOAD: Q=8, N=3, M=1, C=ceil((3+4)/5)=2.
                assert_eq!(reserves.account_journal_work_units, 22);
                // Each account budgets two queries, plus one persistent materialization.
                assert_eq!(reserves.account_cache_work_units, 14);
                assert_eq!(evm.attempted_unzen_guard_reserves(), Some((Ok(reserves), 1)));
            } else {
                assert_eq!(evm.unzen_guard_reserves(), None);
            }
        }
    }
}

#[test]
fn guard_observation_error_never_halts_ordinary_execution() {
    let db = db_with_contract(Bytecode::new_raw(Bytes::from_static(&[opcode::STOP])));
    let mut evm = TaikoEvmFactory.create_evm(db, evm_env(TaikoSpecId::UNZEN));
    evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
    // A missing receipt invalidates both diagnostic prefixes, as in the frozen reference.
    assert_eq!(evm.commit_transaction_zk_gas().unwrap(), Some(0));
    let error = Err(unzen_guard::UnzenGuardError::InvalidInput("missing_transaction"));
    assert_eq!(evm.unzen_guard_reserves(), Some(error));
    assert!(evm.transact(tx_env(1_000_000)).unwrap().result.is_success());
    evm.commit_transaction_zk_gas().unwrap();
    assert_eq!(evm.unzen_guard_reserves(), Some(error));
    assert_eq!(evm.attempted_unzen_guard_reserves(), Some((error, 1)));
}

#[test]
fn ecmul_delegatecall_and_callcode_use_bytecode_address_on_both_forks_and_paths() {
    for spec in [TaikoSpecId::SHASTA, TaikoSpecId::UNZEN] {
        for inspected in [false, true] {
            for call_opcode in [opcode::DELEGATECALL, opcode::CALLCODE] {
                let mut code =
                    vec![opcode::CALLDATASIZE, opcode::PUSH0, opcode::PUSH0, opcode::CALLDATACOPY];
                // output size/offset, input size/offset, optional value, code address, gas.
                code.extend([
                    opcode::PUSH1,
                    64,
                    opcode::PUSH1,
                    128,
                    opcode::CALLDATASIZE,
                    opcode::PUSH0,
                ]);
                if call_opcode == opcode::CALLCODE {
                    code.push(opcode::PUSH0);
                }
                code.extend([opcode::PUSH1, 7, opcode::PUSH2, 0x17, 0x70, call_opcode]);
                code.extend([
                    opcode::PUSH0,
                    opcode::MSTORE,
                    opcode::PUSH1,
                    32,
                    opcode::PUSH0,
                    opcode::RETURN,
                ]);
                let db = db_with_contract(Bytecode::new_raw(Bytes::from(code)));
                let mut evm = if inspected {
                    TaikoEvmFactory.create_evm_with_inspector(db, evm_env(spec), NoOpInspector)
                } else {
                    TaikoEvmFactory.create_evm(db, evm_env(spec))
                };
                evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
                let mut tx = tx_env(1_000_000);
                tx.data = Bytes::from(ecmul_i0_input(U256::from(1), U256::from(2), U256::from(2)));
                let result = evm.transact(tx).unwrap();
                assert!(result.result.is_success());
                assert_eq!(result.result.output().unwrap()[31], 1, "child ECMUL succeeded");
                evm.commit_transaction_zk_gas().unwrap();
                let reserves = evm.unzen_guard_reserves().unwrap().unwrap();
                assert_eq!(
                    reserves.successful_ecmul_work_units, 3,
                    "{spec:?}, inspected={inspected}, opcode={call_opcode:#x}"
                );
                assert_eq!(evm.attempted_unzen_guard_reserves(), Some((Ok(reserves), 1)));
            }
        }
    }
}

#[test]
fn absent_zero_tstore_does_not_materialize_a_transient_slot() {
    // An absent zero store and read miss do potential work but create no physical keys.
    // The following nonzero store materializes exactly one distinct key.
    let code = Bytecode::new_raw(Bytes::from_static(&[
        opcode::PUSH0,
        opcode::PUSH1,
        7,
        opcode::TSTORE,
        opcode::PUSH1,
        7,
        opcode::TLOAD,
        opcode::POP,
        opcode::PUSH1,
        1,
        opcode::PUSH0,
        opcode::TSTORE,
        opcode::STOP,
    ]));
    for inspected in [false, true] {
        let db = db_with_contract(code.clone());
        let mut evm = if inspected {
            TaikoEvmFactory.create_evm_with_inspector(
                db,
                evm_env(TaikoSpecId::UNZEN),
                NoOpInspector,
            )
        } else {
            TaikoEvmFactory.create_evm(db, evm_env(TaikoSpecId::UNZEN))
        };
        evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
        assert!(evm.transact(tx_env(1_000_000)).unwrap().result.is_success());
        evm.commit_transaction_zk_gas().unwrap();
        let reserves = evm.unzen_guard_reserves().unwrap().unwrap();
        // C=1, A=3, N=1, J=2. Counting TSTORE0 as materialization would produce 14.
        assert_eq!(reserves.storage_journal_work_units, 6);
        assert_eq!(reserves.storage_transition_work_units, 0);
    }
}

#[test]
fn raw_shadow_reserves_remain_available_without_a_fork_meter() {
    for spec in [TaikoSpecId::PACAYA, TaikoSpecId::SHASTA] {
        for inspected in [false, true] {
            let mut baseline = None;
            for mode in [UnzenGuardMode::Disabled, UnzenGuardMode::Shadow] {
                let db = db_with_contract(Bytecode::new_raw(Bytes::from_static(&[opcode::STOP])));
                let mut evm = if inspected {
                    TaikoEvmFactory.create_evm_with_inspector(db, evm_env(spec), NoOpInspector)
                } else {
                    TaikoEvmFactory.create_evm(db, evm_env(spec))
                };
                evm.set_unzen_guard_mode(mode);
                assert!(evm.meter().is_none());
                let result = evm.transact(tx_env(1_000_000)).unwrap();
                assert!(result.result.is_success());
                assert_eq!(evm.commit_transaction_zk_gas().unwrap(), None);
                if let Some(expected) = &baseline {
                    assert_eq!(&result, expected);
                }
                baseline = Some(result);
                if mode == UnzenGuardMode::Shadow {
                    // Independent raw observations are useful even without a raw Unzen score.
                    // Three physical addresses have distinct network prefixes: N=3, M=1, C=2.
                    let reserves = UnzenGuardReserves {
                        account_journal_work_units: 6,
                        account_cache_work_units: 12,
                        ..Default::default()
                    };
                    assert_eq!(evm.unzen_guard_reserves(), Some(Ok(reserves)));
                    assert_eq!(evm.attempted_unzen_guard_reserves(), Some((Ok(reserves), 1)));
                } else {
                    assert_eq!(evm.unzen_guard_reserves(), None);
                    assert_eq!(evm.attempted_unzen_guard_reserves(), None);
                }
            }
        }
    }
}

#[path = "ethereum_observer_tests.rs"]
mod ethereum_observer_tests;
