//! Prover helpers for executing derived candidate blocks.

#[cfg(feature = "unzen-guard")]
use alethia_reth_evm::zk_gas::{
    meter::ZkGasMeter,
    unzen_guard::{UnzenGuardError, UnzenGuardMode, UnzenGuardReserves},
};
use alloy_consensus::transaction::Recovered;
use reth_ethereum_primitives::{Block, Receipt, TransactionSigned};
use reth_evm::{
    ConfigureEvm,
    block::BlockExecutionError,
    execute::{BlockAssembler, BlockAssemblerInput},
};
use reth_execution_types::BlockExecutionResult;
use reth_primitives_traits::{RecoveredBlock, SealedHeader};
use reth_revm::{
    Database, State,
    db::states::{BundleState, bundle_state::BundleRetention},
};
use reth_storage_api::noop::NoopProvider;
use reth_trie_common::{HashedPostState, KeccakKeyHasher};

use crate::{
    config::{MissingBaseFee, TaikoEvmConfig, TaikoNextBlockEnvAttributes},
    executor::TaikoBlockExecutor,
    factory::TaikoBlockExecutorFactory,
};

/// Execution artifacts produced by prover-mode derived block execution.
#[derive(Debug)]
pub struct DerivedBlockExecutionOutcome {
    /// Transactions that were actually committed by block execution.
    pub committed_transactions: Vec<Recovered<TransactionSigned>>,
    /// Execution result for the committed transactions.
    pub execution_result: BlockExecutionResult<Receipt>,
    /// Hashed post-state derived from the execution bundle.
    ///
    /// Built with [`HashedPostState::from_bundle_state`], so it carries only the slots execution
    /// wrote. The parent storage of a destroyed pre-existing account is not conveyed: reth has no
    /// storage wipe marker since v2.6, and zeroing those slots needs parent-state access this
    /// executor does not have. Such a destroy is only reachable before Unzen, since EIP-6780
    /// limits SELFDESTRUCT to accounts created in the same transaction.
    pub hashed_state: HashedPostState,
    /// Finalized zk gas accumulated by committed transactions, or legacy zero without a meter.
    pub finalized_block_zk_gas: u64,
    /// Raw observations for accepted transactions, paired with the finalized fork meter total.
    #[cfg(feature = "unzen-guard")]
    pub unzen_guard_reserves: Option<Result<UnzenGuardReserves, UnzenGuardError>>,
    /// Separate diagnostics for all EVM attempts, including rejected transactions.
    #[cfg(feature = "unzen-guard")]
    pub attempted_unzen_guard_reserves: Option<Result<UnzenGuardReserves, UnzenGuardError>>,
    /// Number of transactions entering the EVM scope before validation.
    #[cfg(feature = "unzen-guard")]
    pub attempted_transaction_count: Option<u64>,
}

/// Derives next-block environment attributes from a candidate derived block header.
fn attributes_from_derived_block(
    derived_block: &RecoveredBlock<Block>,
) -> Result<TaikoNextBlockEnvAttributes, BlockExecutionError> {
    let header = derived_block.header();
    let base_fee_per_gas = header.base_fee_per_gas.ok_or_else(|| {
        BlockExecutionError::other(MissingBaseFee { block_number: header.number })
    })?;

    Ok(TaikoNextBlockEnvAttributes {
        timestamp: header.timestamp,
        suggested_fee_recipient: header.beneficiary,
        prev_randao: header.mix_hash,
        gas_limit: header.gas_limit,
        extra_data: header.extra_data.clone(),
        base_fee_per_gas,
        parent_beacon_block_root: header.parent_beacon_block_root,
    })
}

/// Executes a candidate derived block in prover mode.
pub fn execute_derived_block<DB>(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    db: DB,
) -> Result<DerivedBlockExecutionOutcome, BlockExecutionError>
where
    DB: Database + std::fmt::Debug,
{
    execute_derived_block_inner(
        evm_config,
        parent_header,
        derived_block,
        db,
        #[cfg(feature = "unzen-guard")]
        UnzenGuardMode::Disabled,
        #[cfg(feature = "unzen-guard")]
        |_| Ok(()),
    )
}

/// Executes the ordinary derived block pipeline while optionally collecting guard receipts.
/// Shadow receipts fail explicitly without a fork meter, while execution remains unchanged.
#[cfg(feature = "unzen-guard")]
pub fn execute_derived_block_with_unzen_guard<DB>(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    db: DB,
    mode: UnzenGuardMode,
) -> Result<DerivedBlockExecutionOutcome, BlockExecutionError>
where
    DB: Database + std::fmt::Debug,
{
    execute_derived_block_with_unzen_guard_and_meter(
        evm_config,
        parent_header,
        derived_block,
        db,
        mode,
        |_| Ok(()),
    )
}

/// Runs the prover helper with an explicit fresh-meter configuration callback.
///
/// The callback runs once before system calls or transactions. A custom schedule can change
/// candidate selection; callers using one must identify that execution profile in their reports.
#[cfg(feature = "unzen-guard")]
pub fn execute_derived_block_with_unzen_guard_and_meter<DB>(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    db: DB,
    mode: UnzenGuardMode,
    configure_meter: impl FnOnce(Option<&mut ZkGasMeter<'static>>) -> Result<(), BlockExecutionError>,
) -> Result<DerivedBlockExecutionOutcome, BlockExecutionError>
where
    DB: Database + std::fmt::Debug,
{
    execute_derived_block_inner(evm_config, parent_header, derived_block, db, mode, configure_meter)
}

/// Runs the shared derived-block execution and constructs its post-state artifacts.
fn execute_derived_block_inner<DB>(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    db: DB,
    #[cfg(feature = "unzen-guard")] mode: UnzenGuardMode,
    #[cfg(feature = "unzen-guard")] configure_meter: impl FnOnce(
        Option<&mut ZkGasMeter<'static>>,
    ) -> Result<(), BlockExecutionError>,
) -> Result<DerivedBlockExecutionOutcome, BlockExecutionError>
where
    DB: Database + std::fmt::Debug,
{
    let mut state = State::builder().with_database(db).with_bundle_update().build();
    let attributes = attributes_from_derived_block(derived_block)?;
    let evm_env =
        evm_config.next_evm_env(parent_header, &attributes).map_err(BlockExecutionError::other)?;
    let evm = evm_config.evm_with_env(&mut state, evm_env);
    #[cfg(feature = "unzen-guard")]
    let evm = {
        let mut evm = evm;
        configure_meter(evm.meter_mut())?;
        evm
    };
    let execution_ctx = evm_config
        .context_for_next_block(parent_header, attributes)
        .map_err(BlockExecutionError::other)?;
    let finalized_zk_gas = execution_ctx.finalized_block_zk_gas.clone();
    let spec = evm_config.executor_factory.spec().clone();
    let receipt_builder = evm_config.executor_factory.receipt_builder();
    #[cfg(not(feature = "unzen-guard"))]
    let executor = TaikoBlockExecutor::new(evm, execution_ctx, spec, receipt_builder);
    #[cfg(feature = "unzen-guard")]
    let executor =
        TaikoBlockExecutor::new_with_unzen_guard(evm, execution_ctx, spec, receipt_builder, mode);

    let execution_outcome = executor
        .execute_block_with_committed_transactions(derived_block.transactions_recovered())?;
    state.merge_transitions(BundleRetention::Reverts);

    let bundle_state = state.take_bundle();
    let hashed_state = HashedPostState::from_bundle_state::<KeccakKeyHasher>(bundle_state.state());

    Ok(DerivedBlockExecutionOutcome {
        committed_transactions: execution_outcome.committed_transactions,
        execution_result: execution_outcome.execution_result,
        hashed_state,
        #[cfg(feature = "unzen-guard")]
        unzen_guard_reserves: execution_outcome.unzen_guard_reserves,
        #[cfg(feature = "unzen-guard")]
        attempted_unzen_guard_reserves: execution_outcome.attempted_unzen_guard_reserves,
        #[cfg(feature = "unzen-guard")]
        attempted_transaction_count: execution_outcome.attempted_transaction_count,
        finalized_block_zk_gas: finalized_zk_gas.load(std::sync::atomic::Ordering::Relaxed),
    })
}

/// Assembles the filtered block produced by derived block execution.
pub fn assemble_filtered_block(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    committed_transactions: Vec<Recovered<TransactionSigned>>,
    execution_result: &BlockExecutionResult<Receipt>,
    finalized_block_zk_gas: u64,
    state_root: alloy_primitives::B256,
) -> Result<RecoveredBlock<Block>, BlockExecutionError> {
    let attributes = attributes_from_derived_block(derived_block)?;
    let evm_env =
        evm_config.next_evm_env(parent_header, &attributes).map_err(BlockExecutionError::other)?;
    let execution_ctx = evm_config
        .context_for_next_block(parent_header, attributes)
        .map_err(BlockExecutionError::other)?;
    execution_ctx.set_finalized_block_zk_gas(finalized_block_zk_gas);
    let bundle_state = BundleState::default();
    let state_provider = NoopProvider::default();

    let senders = committed_transactions.iter().map(Recovered::signer).collect();
    let transactions = committed_transactions.into_iter().map(Recovered::into_inner).collect();

    let block = evm_config.block_assembler.assemble_block(BlockAssemblerInput::<
        TaikoBlockExecutorFactory,
    >::new(
        evm_env,
        execution_ctx,
        parent_header,
        transactions,
        execution_result,
        &bundle_state,
        &state_provider,
        state_root,
        None,
    ))?;

    Ok(RecoveredBlock::new_unhashed(block, senders))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use alethia_reth_chainspec::spec::TaikoChainSpec;
    use alloy_consensus::{Header, Signed, TxLegacy, transaction::Recovered};
    use alloy_primitives::{Address, B256, Bytes, ChainId, Signature, TxKind, U256};
    use reth_ethereum_primitives::{Block, BlockBody};

    use super::*;
    use crate::{
        config::TaikoEvmConfig,
        testutil::{BENCH_SUCCESS_TARGET, db_with_contracts},
    };

    const TEST_CALLER: Address = Address::with_last_byte(0x30);

    fn test_transaction(chain_id: u64, nonce: u64) -> Recovered<TransactionSigned> {
        let tx = TxLegacy {
            chain_id: Some(ChainId::from(chain_id)),
            nonce,
            gas_price: 1,
            gas_limit: 5_000_000,
            to: TxKind::Call(BENCH_SUCCESS_TARGET),
            value: U256::ZERO,
            input: Bytes::default(),
        };
        let signature = Signature::new(U256::from(1_u64), U256::from(2_u64), false);
        Recovered::new_unchecked(
            Signed::new_unchecked(tx, signature, B256::with_last_byte(TEST_CALLER.as_slice()[19]))
                .into(),
            TEST_CALLER,
        )
    }

    #[test]
    fn execute_derived_block_skips_invalid_nonce_transaction_and_records_committed_txs() {
        assert_invalid_nonce_filtered(TaikoChainSpec::default(), false);
    }

    #[test]
    fn execute_unzen_derived_block_uses_the_fork_meter() {
        assert_invalid_nonce_filtered(crate::testutil::unzen_chain_spec(), true);
    }

    #[test]
    #[cfg(feature = "unzen-guard")]
    fn empty_shadow_block_distinguishes_missing_meter_from_known_zero() {
        for (chain_spec, expect_meter) in
            [(TaikoChainSpec::default(), false), (crate::testutil::unzen_chain_spec(), true)]
        {
            let config = TaikoEvmConfig::new(Arc::new(chain_spec));
            let parent = SealedHeader::seal_slow(Header::default());
            let block = RecoveredBlock::new_unhashed(
                Block {
                    header: Header {
                        number: 1,
                        timestamp: 1,
                        gas_limit: 30_000_000,
                        base_fee_per_gas: Some(0),
                        parent_beacon_block_root: Some(B256::ZERO),
                        ..Default::default()
                    },
                    body: BlockBody::default(),
                },
                Vec::new(),
            );
            let outcome = execute_derived_block_with_unzen_guard(
                &config,
                &parent,
                &block,
                db_with_contracts(&[]),
                UnzenGuardMode::Shadow,
            )
            .unwrap();
            let expected = if expect_meter {
                Ok(UnzenGuardReserves::default())
            } else {
                Err(UnzenGuardError::InvalidInput("missing_zk_gas_meter"))
            };
            assert_eq!(outcome.finalized_block_zk_gas, 0);
            assert_eq!(outcome.unzen_guard_reserves, Some(expected));
            assert_eq!(outcome.attempted_unzen_guard_reserves, Some(expected));
            assert_eq!(outcome.attempted_transaction_count, Some(0));
        }
    }

    fn assert_invalid_nonce_filtered(chain_spec: TaikoChainSpec, expect_meter: bool) {
        let chain_spec = Arc::new(chain_spec);
        let chain_id = chain_spec.inner.chain().id();
        let config = TaikoEvmConfig::new(chain_spec);
        let parent_header = SealedHeader::seal_slow(Header::default());
        let anchor_transaction = test_transaction(chain_id, 0);
        let valid_transaction = test_transaction(chain_id, 1);
        let invalid_transaction = test_transaction(chain_id, 99);
        let transactions = vec![
            anchor_transaction.clone_inner(),
            valid_transaction.clone_inner(),
            invalid_transaction.clone_inner(),
        ];
        let senders = vec![
            anchor_transaction.signer(),
            valid_transaction.signer(),
            invalid_transaction.signer(),
        ];
        let derived_block = RecoveredBlock::new_unhashed(
            Block {
                header: Header {
                    number: 1,
                    timestamp: 1,
                    gas_limit: 30_000_000,
                    base_fee_per_gas: Some(0),
                    parent_beacon_block_root: Some(B256::ZERO),
                    ..Default::default()
                },
                body: BlockBody { transactions, ommers: Default::default(), withdrawals: None },
            },
            senders,
        );

        let outcome = execute_derived_block(
            &config,
            &parent_header,
            &derived_block,
            db_with_contracts(&[(TEST_CALLER, 0)]),
        )
        .expect("derived block execution should skip invalid nonce tx");

        assert_eq!(outcome.committed_transactions.len(), 2);
        assert_eq!(outcome.finalized_block_zk_gas > 0, expect_meter);

        #[cfg(feature = "unzen-guard")]
        {
            let mut configured = false;
            let shadow = execute_derived_block_with_unzen_guard_and_meter(
                &config,
                &parent_header,
                &derived_block,
                db_with_contracts(&[(TEST_CALLER, 0)]),
                UnzenGuardMode::Shadow,
                |meter| {
                    assert_eq!(meter.is_some(), expect_meter);
                    if let Some(meter) = meter {
                        assert_eq!(meter.block_zk_gas_used(), 0);
                        assert_eq!(meter.tx_zk_gas_used(), 0);
                    }
                    configured = true;
                    Ok(())
                },
            )
            .unwrap();
            assert!(configured);
            assert!(outcome.unzen_guard_reserves.is_none());
            assert!(outcome.attempted_unzen_guard_reserves.is_none());
            assert_eq!(outcome.attempted_transaction_count, None);
            assert_eq!(shadow.execution_result, outcome.execution_result);
            assert_eq!(shadow.hashed_state, outcome.hashed_state);
            assert_eq!(shadow.finalized_block_zk_gas, outcome.finalized_block_zk_gas);
            assert_eq!(shadow.committed_transactions, outcome.committed_transactions);
            assert_eq!(shadow.attempted_transaction_count, Some(3));
            if expect_meter {
                // The anchor attempt retains five accounts, then the ordinary call has four.
                // N=5/4, M=3, C=4: journal=4*5+4*4, progressive cache=4*(10+8).
                let committed = UnzenGuardReserves {
                    account_journal_work_units: 36,
                    account_cache_work_units: 72,
                    ..Default::default()
                };
                // Nonce validation loads only the sender before rejecting the third attempt.
                // Its journal C(1)*N(1)=1 and progressive cache C(5,3)*(2*N(1))=8.
                let attempted = UnzenGuardReserves {
                    account_journal_work_units: 37,
                    account_cache_work_units: 80,
                    ..Default::default()
                };
                assert_eq!(shadow.unzen_guard_reserves, Some(Ok(committed)));
                assert_eq!(shadow.attempted_unzen_guard_reserves, Some(Ok(attempted)));
            } else {
                let missing = Err(UnzenGuardError::InvalidInput("missing_zk_gas_meter"));
                assert_eq!(shadow.unzen_guard_reserves, Some(missing));
                assert_eq!(shadow.attempted_unzen_guard_reserves, Some(missing));
            }
        }

        let filtered_block = assemble_filtered_block(
            &config,
            &parent_header,
            &derived_block,
            outcome.committed_transactions,
            &outcome.execution_result,
            outcome.finalized_block_zk_gas,
            B256::ZERO,
        )
        .expect("filtered block should assemble");

        assert_eq!(filtered_block.body().transactions().count(), 2);
    }
}
