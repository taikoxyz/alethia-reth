//! Prover helpers for executing derived candidate blocks.

use alethia_reth_chainspec::spec::TaikoChainSpec;
use alloy_consensus::transaction::Recovered;
use alloy_eips::eip7928::bal::Bal;
use alloy_primitives::B256;
use reth_ethereum_primitives::{Block, EthPrimitives, Receipt, TransactionSigned};
use reth_evm::{
    BlockExecutionError, BlockExecutor, BundleState, ConfigureEvm, Database,
    execute::{BlockAssembler, BlockAssemblerInput},
};
use reth_execution_types::BlockExecutionResult;
use reth_primitives_traits::{RecoveredBlock, SealedHeader};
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
    /// EIP-7928 commitment recomputed from the retained transactions and system calls.
    pub block_access_list_hash: Option<B256>,
    /// Finalized zk gas accumulated by committed transactions.
    pub finalized_block_zk_gas: u64,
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
///
/// Invalid non-anchor transactions are dropped and zk gas exhaustion stops the list. This does not
/// validate a committed Etna block, whose transactions all execute unfiltered: use reth's
/// `Executor::execute` for that.
pub fn execute_derived_block<DB>(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    db: DB,
) -> Result<DerivedBlockExecutionOutcome, BlockExecutionError>
where
    DB: Database + std::fmt::Debug,
{
    let attributes = attributes_from_derived_block(derived_block)?;
    let evm_env =
        evm_config.next_evm_env(parent_header, &attributes).map_err(BlockExecutionError::other)?;
    let is_etna = evm_env.spec == alethia_reth_evm::spec::TaikoSpecId::ETNA;
    let evm = evm_config.evm_factory().create_evm(evm2::evm::Db::new(db), evm_env);
    let execution_ctx = evm_config
        .context_for_next_block(parent_header, attributes)
        .map_err(BlockExecutionError::other)?;
    let finalized_zk_gas = execution_ctx.finalized_block_zk_gas.clone();
    let mut executor = TaikoBlockExecutor::new(
        evm,
        execution_ctx,
        evm_config.executor_factory.spec().clone(),
        *evm_config.executor_factory.receipt_builder(),
    );

    if is_etna {
        executor.enable_block_access_list_builder();
    }
    let execution_outcome = executor
        .execute_block_with_committed_transactions(derived_block.transactions_recovered())?;
    let bundle_state = execution_outcome.state;
    let hashed_state = HashedPostState::from_bundle_state::<KeccakKeyHasher>(bundle_state.state());

    let block_access_list_hash = if let Some(bal) = execution_outcome.block_access_list {
        let bal = Bal::from(bal);
        bal.validate_gas_limit(derived_block.header().gas_limit)
            .map_err(BlockExecutionError::other)?;
        Some(bal.compute_hash())
    } else {
        None
    };

    Ok(DerivedBlockExecutionOutcome {
        committed_transactions: execution_outcome.committed_transactions,
        execution_result: execution_outcome.execution_result,
        hashed_state,
        block_access_list_hash,
        finalized_block_zk_gas: finalized_zk_gas.load(std::sync::atomic::Ordering::Relaxed),
    })
}

/// Assembles the filtered block produced by derived block execution.
pub fn assemble_filtered_block(
    evm_config: &TaikoEvmConfig,
    parent_header: &SealedHeader,
    derived_block: &RecoveredBlock<Block>,
    outcome: DerivedBlockExecutionOutcome,
    state_root: B256,
) -> Result<RecoveredBlock<Block>, BlockExecutionError> {
    let attributes = attributes_from_derived_block(derived_block)?;
    let evm_env =
        evm_config.next_evm_env(parent_header, &attributes).map_err(BlockExecutionError::other)?;
    let execution_ctx = evm_config
        .context_for_next_block(parent_header, attributes)
        .map_err(BlockExecutionError::other)?;
    let DerivedBlockExecutionOutcome {
        committed_transactions,
        execution_result,
        finalized_block_zk_gas,
        block_access_list_hash,
        ..
    } = outcome;
    execution_ctx.set_finalized_block_zk_gas(finalized_block_zk_gas);
    let bundle_state = BundleState::default();
    // `NoopProvider::default()` builds the Ethereum mainnet chain spec, parsing its genesis and
    // hashing its state, which a zkVM guest would pay for on every proof.
    let state_provider =
        NoopProvider::<TaikoChainSpec, EthPrimitives>::new(evm_config.chain_spec().clone());

    let senders = committed_transactions.iter().map(Recovered::signer).collect();
    let transactions = committed_transactions.into_iter().map(Recovered::into_inner).collect();

    let block = evm_config.block_assembler.assemble_block(BlockAssemblerInput::<
        TaikoBlockExecutorFactory,
    >::new(
        evm_env,
        execution_ctx,
        parent_header,
        transactions,
        &execution_result,
        &bundle_state,
        &state_provider,
        state_root,
        block_access_list_hash,
    ))?;

    Ok(RecoveredBlock::new_unhashed(block, senders))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use alloy_consensus::{Header, Signed, TxEip4844, transaction::Recovered};
    use alloy_primitives::{Address, B256, Bytes, Signature, U256};
    use reth_ethereum_primitives::{Block, BlockBody};

    use super::*;
    use crate::{
        config::TaikoEvmConfig,
        testutil::{
            BENCH_SMALL_LIMIT_TARGET, BENCH_SUCCESS_TARGET, db_with_contracts, legacy_recovered_tx,
            unzen_chain_spec,
        },
    };

    const TEST_CALLER: Address = Address::with_last_byte(0x30);

    fn test_transaction(chain_id: u64, nonce: u64) -> Recovered<TransactionSigned> {
        legacy_recovered_tx(TEST_CALLER, BENCH_SUCCESS_TARGET, nonce, 1, chain_id, Bytes::new())
    }

    fn blob_transaction(chain_id: u64, nonce: u64, count: usize) -> Recovered<TransactionSigned> {
        let blob = TxEip4844 {
            chain_id,
            nonce,
            to: BENCH_SUCCESS_TARGET,
            gas_limit: 100_000,
            max_fee_per_gas: 1,
            max_fee_per_blob_gas: 1,
            blob_versioned_hashes: vec![B256::repeat_byte(1); count],
            ..Default::default()
        };
        Recovered::new_unchecked(
            Signed::new_unchecked(
                blob,
                Signature::new(U256::from(1), U256::from(2), false),
                B256::ZERO,
            )
            .into(),
            TEST_CALLER,
        )
    }

    #[test]
    fn unzen_state_hook_matches_derived_block_filtering() {
        use reth_evm::Executor;

        let config = TaikoEvmConfig::new(Arc::new(unzen_chain_spec()));
        let chain_id = config.chain_spec().inner.chain().id();
        let parent = SealedHeader::seal_slow(Header::default());
        let db = || db_with_contracts(&[(TEST_CALLER, 0)]);
        let tx = |nonce| test_transaction(chain_id, nonce);
        let overflow = legacy_recovered_tx(
            TEST_CALLER,
            BENCH_SMALL_LIMIT_TARGET,
            2,
            1,
            chain_id,
            Bytes::new(),
        );

        let unzen_block = |txs: Vec<Recovered<TransactionSigned>>| {
            let (transactions, senders) = txs.into_iter().map(Recovered::into_parts).unzip();
            RecoveredBlock::new_unhashed(
                Block {
                    header: Header {
                        number: 1,
                        timestamp: 1,
                        gas_limit: 30_000_000,
                        base_fee_per_gas: Some(0),
                        parent_beacon_block_root: Some(B256::ZERO),
                        difficulty: U256::from(486_222), // Two successful calls.
                        ..Default::default()
                    },
                    body: BlockBody { transactions, ..Default::default() },
                },
                senders,
            )
        };

        // A discarded blob must leave the nonce available, even at and above Osaka's cap.
        // Skip invalid nonces but stop at zk gas exhaustion, even if the next tx would fit.
        for txs in [
            vec![tx(0), tx(1), overflow, tx(2)],
            vec![tx(0), tx(99), tx(1)],
            vec![tx(0), blob_transaction(chain_id, 1, 1), tx(1)],
            vec![tx(0), blob_transaction(chain_id, 1, 6), tx(1)],
            vec![tx(0), blob_transaction(chain_id, 1, 7), tx(1)],
        ] {
            let block = unzen_block(txs);
            let outcome = execute_derived_block(&config, &parent, &block, db()).unwrap();
            assert_eq!(outcome.committed_transactions, [tx(0), tx(1)]);
            assert!(config.executor(db()).execute_one(&block).is_err());

            let (sender, updates) = std::sync::mpsc::channel();
            let mut executor = config.executor(db());
            let result = executor
                .execute_one_with_state_hook(&block, move |update| sender.send(update).unwrap())
                .unwrap();
            assert_eq!(result, outcome.execution_result);
            assert_eq!(
                HashedPostState::from_bundle_state::<KeccakKeyHasher>(
                    executor.into_state().state()
                ),
                outcome.hashed_state
            );
            let nonces: Vec<_> = updates
                .into_iter()
                .filter_map(|update| Some(update.account(&TEST_CALLER)?.current.as_ref()?.nonce))
                .collect();
            assert_eq!(nonces, [1, 2]);
            let filtered = assemble_filtered_block(&config, &parent, &block, outcome, B256::ZERO)
                .expect("filtered block should assemble");
            assert_eq!(filtered.body().transactions().count(), 2);
        }

        // The mandatory anchor cannot be silently replaced by the next transaction.
        let block = unzen_block(vec![blob_transaction(chain_id, 0, 1), tx(0), tx(1)]);
        assert!(execute_derived_block(&config, &parent, &block, db()).is_err());
        assert!(config.executor(db()).execute_one_with_state_hook(&block, |_| {}).is_err());
    }

    #[test]
    fn etna_candidate_lists_filter_but_committed_blocks_fail_closed() {
        use crate::testutil::etna_chain_spec;
        use reth_evm::Executor;
        let config = TaikoEvmConfig::new(Arc::new(etna_chain_spec()));
        let parent = SealedHeader::seal_slow(Header::default());
        let chain_id = config.chain_spec().inner.chain().id();
        let valid = test_transaction(chain_id, 0);
        let invalid_nonce = test_transaction(chain_id, 99);
        let invalid_signature = Recovered::new_unchecked(valid.clone_inner(), Address::ZERO);
        let blob = blob_transaction(chain_id, 0, 1);
        let etna_block = |txs: &[Recovered<TransactionSigned>]| {
            RecoveredBlock::new_unhashed(
                Block {
                    header: Header {
                        number: 1,
                        timestamp: 1,
                        gas_limit: 30_000_000,
                        base_fee_per_gas: Some(0),
                        extra_data: vec![
                            100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                            0, 0, 0, 0, 0, 0,
                        ]
                        .into(),
                        parent_beacon_block_root: Some(B256::with_last_byte(7)),
                        ..Default::default()
                    },
                    body: BlockBody {
                        transactions: txs.iter().map(|t| t.clone_inner()).collect(),
                        ..Default::default()
                    },
                },
                txs.iter().map(|t| t.signer()).collect(),
            )
        };
        // A committed Etna block must not filter or truncate, on either execution path. The zero
        // address is funded so only the signer check rejects that case.
        let accounts = [(TEST_CALLER, 0), (Address::ZERO, 0)];
        let execute_committed = |block: &RecoveredBlock<Block>| {
            let state = db_with_contracts(&accounts);
            let ctx = config.context_for_block(block.sealed_block()).unwrap();
            let evm = config.evm_with_env(state, config.evm_env(block.header()).unwrap());
            TaikoBlockExecutor::new(
                evm,
                ctx,
                config.chain_spec().clone(),
                *config.executor_factory.receipt_builder(),
            )
            .execute_block(block.transactions_recovered())
        };
        let assert_fails = |block: &RecoveredBlock<Block>, name: &str, expected: &str| {
            let via_executor = config.executor(db_with_contracts(&accounts)).execute(block);
            let via_hook = config
                .executor(db_with_contracts(&accounts))
                .execute_one_with_state_hook(block, |_| {});
            for (path, result) in [
                ("execute_block", execute_committed(block).err()),
                ("execute", via_executor.err()),
                ("execute_one_with_state_hook", via_hook.err()),
            ] {
                let error = result.unwrap_or_else(|| panic!("{path} {name} must fail closed"));
                assert!(error.to_string().contains(expected), "{path} {name}: {error}");
            }
        };
        let valid_only = execute_derived_block(
            &config,
            &parent,
            &etna_block(std::slice::from_ref(&valid)),
            db_with_contracts(&[(TEST_CALLER, 0)]),
        )
        .unwrap();
        let expected_hash = valid_only.block_access_list_hash.unwrap();
        // Every failing first transaction is left out and the valid one still runs.
        for (name, first, error_text) in [
            ("duplicate", valid.clone(), "nonce"),
            ("nonce", invalid_nonce, "nonce"),
            ("signature", invalid_signature, "no recoverable signer"),
            ("type", blob.clone(), "blob transaction"),
        ] {
            let block = etna_block(&[first, valid.clone()]);
            let outcome = execute_derived_block(
                &config,
                &parent,
                &block,
                db_with_contracts(&[(TEST_CALLER, 0)]),
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            let expected = vec![valid.clone()];
            assert_eq!(outcome.committed_transactions, expected, "{name}");
            assert_eq!(outcome.execution_result.receipts.len(), expected.len(), "{name}");
            let filtered =
                assemble_filtered_block(&config, &parent, &block, outcome, B256::ZERO).unwrap();
            assert_eq!(
                filtered.body().transactions,
                expected.iter().map(|t| t.clone_inner()).collect::<Vec<_>>(),
                "{name}"
            );
            assert_eq!(filtered.header().slot_number, Some(1));
            assert_eq!(filtered.header().block_access_list_hash, Some(expected_hash), "{name}");
            assert_fails(&block, name, error_text);
        }
        // The executor would run a lone well-formed blob transaction; only the type check fails it.
        assert_fails(&etna_block(&[blob]), "lone blob", "blob transaction");
        // The prover helper writes a zero Etna difficulty whatever zk gas it is handed, and
        // direct execution rejects any other.
        let block = etna_block(std::slice::from_ref(&valid));
        let outcome =
            execute_derived_block(&config, &parent, &block, db_with_contracts(&accounts)).unwrap();
        let filtered = assemble_filtered_block(
            &config,
            &parent,
            &block,
            DerivedBlockExecutionOutcome { finalized_block_zk_gas: 1, ..outcome },
            B256::ZERO,
        )
        .unwrap();
        assert_eq!(filtered.header().difficulty, U256::ZERO);
        let mut executor = config.batch_executor(db_with_contracts(&accounts));
        let committed = executor.execute_one(&filtered).expect("committed Etna block");
        assert_eq!(committed.receipts.len(), 1);
        assert_eq!(
            Bal::from(executor.take_bal().unwrap()).compute_hash(),
            filtered.header().block_access_list_hash.unwrap()
        );
        let (mut next, senders) = etna_block(&[test_transaction(chain_id, 1)]).split();
        next.header.number = 2;
        next.header.timestamp = 2;
        next.header.slot_number = Some(2);
        next.header.parent_hash = filtered.hash();
        let next = RecoveredBlock::new_unhashed(next, senders);
        let (sender, updates) = std::sync::mpsc::channel();
        let output = executor
            .execute_with_state_hook(&next, move |update| sender.send(update).unwrap())
            .unwrap();
        assert_eq!(output.state.account(&TEST_CALLER).unwrap().info.as_ref().unwrap().nonce, 2);
        assert!(updates.into_iter().any(|update| update.account(&TEST_CALLER).is_some()));
        let (mut nonzero, senders) = block.split();
        nonzero.header.difficulty = U256::from(1);
        assert_fails(&RecoveredBlock::new_unhashed(nonzero, senders), "difficulty", "difficulty");
        let committed = execute_committed(&etna_block(&[valid])).expect("valid committed block");
        assert_eq!(committed.receipts.len(), 1);
    }
}
