use super::*;
use crate::zk_gas::unzen_guard::{
    EthereumUnzenObserver, UnzenGuardError, UnzenGuardInput, UnzenGuardProfile,
};
use alloy_evm::eth::EthEvmFactory;
use reth_revm::{DatabaseCommit, primitives::hardfork::SpecId};

fn ethereum_env() -> EvmEnv {
    let taiko = evm_env(TaikoSpecId::UNZEN);
    EvmEnv::new(taiko.cfg_env.with_spec_and_mainnet_gas_params(SpecId::OSAKA), taiko.block_env)
}

/// Compare full canonical Ethereum output, then compare both observations on equivalent work.
fn ethereum_observer_parity(db: InMemoryDB, tx: TxEnv) -> UnzenGuardInput {
    let mut plain = EthEvmFactory::default().create_evm(db.clone(), ethereum_env());
    let expected = plain.transact(tx.clone()).unwrap();
    let mut observed = EthEvmFactory::default().create_evm_with_inspector(
        db.clone(),
        ethereum_env(),
        EthereumUnzenObserver::default(),
    );
    let prepared = EthereumUnzenObserver::prepare(&tx, observed.ctx());
    observed.inspector_mut().start(prepared);
    let result = observed.transact(tx.clone()).unwrap();
    assert_eq!(result, expected);
    observed.inspector_mut().finish(&result.state);
    observed.db_mut().commit(result.state);
    observed.inspector_mut().commit();
    let input = observed.inspector().report().unwrap();

    let env = ethereum_env();
    let env = EvmEnv::new(
        env.cfg_env.with_spec_and_mainnet_gas_params(TaikoSpecId::UNZEN),
        env.block_env,
    );
    let mut taiko = TaikoEvmFactory.create_evm(db, env);
    taiko.set_per_transact_zk_gas_reset_enabled(false);
    taiko.set_unzen_guard_mode(UnzenGuardMode::Shadow);
    taiko.charge_tx_intrinsic_zk_gas().unwrap();
    let equivalent = taiko.transact(tx).unwrap();
    assert_eq!(expected.result, equivalent.result);
    let other = UnzenGuardInput {
        raw_unzen: taiko.commit_transaction_zk_gas().unwrap().unwrap(),
        reserves: taiko.unzen_guard_reserves().unwrap().unwrap(),
    };
    assert_eq!(input, other);
    for profile in [UnzenGuardProfile::LinearKey, UnzenGuardProfile::PairAware] {
        assert_eq!(profile.quote_block(input).unwrap(), profile.quote_block(other).unwrap());
    }
    input
}

#[test]
fn ethereum_observer_intrinsic_and_spawn_parity() {
    let stop = Bytecode::new_raw(Bytes::from_static(&[opcode::STOP]));
    let result = ethereum_observer_parity(db_with_contract(stop), tx_env(100_000));
    assert_eq!(result.raw_unzen, TX_INTRINSIC_ZK_GAS);
    for family in SpawnFamily::ALL {
        ethereum_observer_parity(
            spawn_case_db(family, Address::with_last_byte(0xd1)),
            tx_env(500_000),
        );
        let failed = Bytecode::new_raw(Bytes::from(vec![family.opcode()]));
        ethereum_observer_parity(db_with_contract(failed), tx_env(100_000));
    }
}

#[test]
fn ethereum_observer_storage_access_list_and_nested_revert_parity() {
    use alloy_primitives::B256;
    use reth_revm::context_interface::transaction::{AccessList, AccessListItem};
    let child = Address::with_last_byte(0xd1);
    let mut db = spawn_case_db(SpawnFamily::Call, child);
    // Slot zero is warm from the access list. Slot two starts cold. Revert the child writes.
    insert_contract(
        &mut db,
        child,
        Bytecode::new_raw(Bytes::from_static(&[
            opcode::PUSH1,
            1,
            opcode::PUSH0,
            opcode::SSTORE,
            opcode::PUSH0,
            opcode::SLOAD,
            opcode::PUSH1,
            2,
            opcode::SLOAD,
            opcode::PUSH1,
            3,
            opcode::PUSH0,
            opcode::TSTORE,
            opcode::PUSH0,
            opcode::TLOAD,
            opcode::PUSH0,
            opcode::PUSH0,
            opcode::REVERT,
        ])),
    );
    let mut tx = tx_env(500_000);
    tx.tx_type = 2;
    tx.access_list = AccessList(vec![
        AccessListItem {
            address: child,
            storage_keys: vec![B256::ZERO, B256::ZERO, B256::with_last_byte(1)],
        },
        AccessListItem { address: child, storage_keys: vec![] },
    ]);
    let r = ethereum_observer_parity(db, tx).reserves;
    assert_eq!(
        (
            r.access_list_same_low32_pairs,
            r.access_list_other_key_pairs,
            r.access_list_address_pairs
        ),
        (1, 2, 1)
    );
    assert!(r.storage_journal_work_units > 0);
}

#[test]
fn ethereum_observer_successful_and_failed_precompile_parity() {
    let mut tx = tx_env(150_000);
    tx.data = Bytes::from(ecmul_i0_input(U256::from(1), U256::from(2), U256::from(2)));
    for (allowance, units) in [(6_000, 3), (5_999, 0)] {
        let mut code = ecmul_i0_call_bytecode(allowance).original_bytes().to_vec();
        *code.last_mut().unwrap() = opcode::REVERT;
        let nested =
            ethereum_observer_parity(db_with_contract(Bytecode::new_raw(code.into())), tx.clone());
        assert_eq!(nested.reserves.successful_ecmul_work_units, units);
    }
    tx.kind = TxKind::Call(Address::with_last_byte(7));
    for (x, units) in [(1, 3), (2, 0)] {
        tx.data = Bytes::from(ecmul_i0_input(U256::from(x), U256::from(2), U256::from(2)));
        let top = ethereum_observer_parity(db_with_contract(Bytecode::default()), tx.clone());
        assert_eq!(top.reserves.successful_ecmul_work_units, units);
    }
}

#[test]
fn ethereum_observer_arithmetic_failure_preserves_result_and_stays_unavailable() {
    let db = db_with_contract(simple_arithmetic_bytecode());
    let mut plain = EthEvmFactory::default().create_evm(db.clone(), ethereum_env());
    let observer = EthereumUnzenObserver::with_raw_usage_for_tests(u64::MAX - TX_INTRINSIC_ZK_GAS);
    let mut observed =
        EthEvmFactory::default().create_evm_with_inspector(db, ethereum_env(), observer);
    for nonce in 0..2 {
        let mut tx = tx_env(100_000);
        tx.nonce = nonce;
        let prepared = EthereumUnzenObserver::prepare(&tx, observed.ctx());
        observed.inspector_mut().start(prepared);
        let expected = plain.transact(tx.clone()).unwrap();
        let actual = observed.transact(tx).unwrap();
        assert_eq!(expected, actual);
        observed.inspector_mut().finish(&actual.state);
        observed.db_mut().commit(actual.state);
        plain.db_mut().commit(expected.state);
        observed.inspector_mut().commit();
        assert_eq!(observed.inspector().report(), Err(UnzenGuardError::ArithmeticOverflow));
    }
}

#[test]
fn ethereum_observer_charges_every_included_transaction_beyond_taiko_limit() {
    let mut db = db_with_contract(Bytecode::new_raw(Bytes::from_static(&[opcode::STOP])));
    let system_contract = Address::with_last_byte(0xd1);
    insert_contract(&mut db, system_contract, simple_arithmetic_bytecode());
    let mut observed = EthEvmFactory::default().create_evm_with_inspector(
        db,
        ethereum_env(),
        EthereumUnzenObserver::default(),
    );
    for nonce in 0..412 {
        let mut tx = tx_env(100_000);
        tx.nonce = nonce;
        let prepared = EthereumUnzenObserver::prepare(&tx, observed.ctx());
        observed.inspector_mut().start(prepared);
        let result = observed.transact(tx).unwrap();
        observed.inspector_mut().finish(&result.state);
        observed.db_mut().commit(result.state);
        observed.inspector_mut().commit();
    }
    let input = observed.inspector().report().unwrap();
    assert_eq!(input.raw_unzen, 412 * TX_INTRINSIC_ZK_GAS);
    assert!(input.raw_unzen > UNZEN_ZK_GAS_SCHEDULE.block_limit);
    observed
        .transact_system_call(Address::with_last_byte(0xff), system_contract, Bytes::new())
        .unwrap();
    assert_eq!(observed.inspector().report(), Ok(input));
}

#[test]
fn ethereum_observer_requires_complete_transaction_brackets() {
    let mut evm = EthEvmFactory::default().create_evm_with_inspector(
        db_with_contract(Bytecode::default()),
        ethereum_env(),
        EthereumUnzenObserver::default(),
    );
    let tx = tx_env(100_000);
    let prepared = EthereumUnzenObserver::prepare(&tx, evm.ctx());
    evm.inspector_mut().start(prepared);
    let error = Err(UnzenGuardError::InvalidInput("unfinished_transaction"));
    assert_eq!(evm.inspector().report(), error);
    let prepared = EthereumUnzenObserver::prepare(&tx, evm.ctx());
    evm.inspector_mut().start(prepared);
    let result = evm.transact(tx).unwrap();
    evm.inspector_mut().finish(&result.state);
    evm.inspector_mut().commit();
    assert_eq!(evm.inspector().report(), error);
}

#[test]
fn ethereum_observer_missing_execution_callbacks_make_score_unavailable() {
    let mut evm = EthEvmFactory::default().create_evm_with_inspector(
        db_with_contract(simple_arithmetic_bytecode()),
        ethereum_env(),
        EthereumUnzenObserver::default(),
    );
    let tx = tx_env(100_000);
    let prepared = EthereumUnzenObserver::prepare(&tx, evm.ctx());
    evm.inspector_mut().start(prepared);
    evm.set_inspector_enabled(false);
    let result = evm.transact(tx).unwrap();
    assert!(result.result.is_success());
    evm.inspector_mut().finish(&result.state);
    evm.inspector_mut().commit();
    assert_eq!(
        evm.inspector().report(),
        Err(UnzenGuardError::InvalidInput("missing_execution_callbacks"))
    );
}
