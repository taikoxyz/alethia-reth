use std::sync::Arc;

use alethia_reth_block::{
    config::TaikoEvmConfig,
    executor::TaikoBlockExecutor,
    testutil::{
        BENCH_SUCCESS_TARGET, db_with_contracts, recovered_tx, unzen_chain_spec, unzen_evm_env,
        unzen_execution_ctx,
    },
};
use alethia_reth_evm::{alloy::TaikoZkGasEvm, zk_gas::unzen_guard::UnzenGuardMode};
use reth_evm::{ConfigureEvm, Evm, block::BlockExecutor};
use reth_revm::State;

#[test]
fn ordinary_block_drops_an_inherited_unzen_guard_scope() {
    let caller = "0x0000000000000000000000000000000000000031".parse().unwrap();
    let spec = Arc::new(unzen_chain_spec());
    let config = TaikoEvmConfig::new(spec.clone());
    let mut state = State::builder()
        .with_database(db_with_contracts(&[(caller, 0)]))
        .with_bundle_update()
        .build();
    let mut evm = config.evm_with_env(&mut state, unzen_evm_env());
    evm.set_unzen_guard_mode(UnzenGuardMode::Shadow);
    let result = evm.transact_commit(recovered_tx(caller, BENCH_SUCCESS_TARGET, 0, 1)).unwrap();
    assert!(result.is_success());
    let initial_zk_gas = evm.commit_transaction_zk_gas().unwrap().unwrap();
    let committed = evm.unzen_guard_reserves().unwrap().unwrap();
    assert!(committed.account_journal_work_units > 0);
    assert_eq!(evm.attempted_unzen_guard_reserves(), Some((Ok(committed), 1)));

    let mut executor = TaikoBlockExecutor::new(
        evm,
        unzen_execution_ctx(),
        spec,
        config.executor_factory.receipt_builder(),
    );
    assert_eq!(executor.evm().unzen_guard_reserves(), None);
    assert_eq!(executor.evm().attempted_unzen_guard_reserves(), None);
    assert_eq!(executor.evm().block_zk_gas_used(), Some(initial_zk_gas));

    executor.execute_transaction(recovered_tx(caller, BENCH_SUCCESS_TARGET, 1, 1)).unwrap();
    let (evm, outcome) = executor.finish().unwrap();
    assert_eq!(outcome.receipts.len(), 1);
    assert!(evm.block_zk_gas_used().unwrap() > initial_zk_gas);
    assert_eq!(evm.unzen_guard_reserves(), None);
    assert_eq!(evm.attempted_unzen_guard_reserves(), None);
}
