use std::sync::Arc;

use alloy_primitives::U256;
use reth_basic_payload_builder::{
    BuildArguments, BuildOutcome, MissingPayloadBehaviour, PayloadBuilder, PayloadConfig,
};
use reth_errors::RethError;
use reth_ethereum::{Block, TransactionSigned, chainspec::EthereumHardforks};
use reth_evm::{
    BlockExecutor, ConfigureEvm, EvmEnv, OnStateHook,
    database::StateProviderDatabase,
    execute::{BlockBuilder, BlockBuilderOutcome},
};
use reth_execution_cache::{CachedStateMetrics, CachedStateMetricsSource, CachedStateProvider};
use reth_payload_builder::EthBuiltPayload;
use reth_payload_builder_primitives::PayloadBuilderError;
use reth_primitives_traits::SealedBlock;
use reth_provider::{ChainSpecProvider, EvmStateProvider, StateProvider, StateProviderFactory};
use reth_transaction_pool::{PoolTransaction, TransactionPool};
use tracing::{debug, warn};

use alethia_reth_block::{
    assembler::etna_header_length_bound,
    config::{TaikoEvmConfig, TaikoNextBlockEnvAttributes},
    tx_selection::{ZkOverflowMemory, selection_state_seed},
};
use alethia_reth_chainspec::{hardfork::TaikoHardforks, spec::TaikoChainSpec};
use alethia_reth_consensus::validation::ANCHOR_V3_V4_GAS_LIMIT;
use alethia_reth_primitives::{
    etna::{ETNA_MAX_BLOCK_BYTES, execution_block_length, max_txs_payload_len},
    payload::{
        attributes::TaikoPayloadAttributes,
        builder::{TaikoPayloadBuilderAttributes, recover_transactions},
    },
};

use self::execution::{
    ExecutionOutcome, PoolExecutionContext, execute_pool_transactions,
    execute_provided_transactions,
};

mod execution;
#[cfg(test)]
mod zk_gas_vectors;

/// Taiko payload builder.
#[derive(Debug, Clone)]
pub struct TaikoPayloadBuilder<Client, Pool> {
    /// Client providing access to node state.
    client: Client,
    /// Transaction pool for selecting transactions.
    pool: Pool,
    /// EVM configuration for payload building.
    evm_config: TaikoEvmConfig,
    /// Zk gas overflows remembered across mempool selections; clones share the same memory.
    zk_overflows: Arc<ZkOverflowMemory>,
}

impl<Client, Pool> TaikoPayloadBuilder<Client, Pool> {
    /// Creates a new payload builder with the given client, pool, and EVM config, and an empty
    /// zk gas overflow memory.
    pub fn new(client: Client, pool: Pool, evm_config: TaikoEvmConfig) -> Self {
        Self { client, pool, evm_config, zk_overflows: Arc::default() }
    }
}

impl<Client, Pool> PayloadBuilder for TaikoPayloadBuilder<Client, Pool>
where
    Client: StateProviderFactory + ChainSpecProvider<ChainSpec = TaikoChainSpec> + Clone,
    Pool: TransactionPool<Transaction: PoolTransaction<Consensus = TransactionSigned>>,
{
    /// The payload attributes type to accept for building.
    type Attributes = TaikoPayloadAttributes;
    /// The type of the built payload.
    type BuiltPayload = EthBuiltPayload;

    /// Builds one Taiko payload from the given transaction list, or from the pool without one.
    fn try_build(
        &self,
        args: BuildArguments<TaikoPayloadAttributes, EthBuiltPayload>,
    ) -> Result<BuildOutcome<EthBuiltPayload>, PayloadBuilderError> {
        let Self { client, pool, evm_config, zk_overflows } = self;
        let BuildArguments {
            mut cached_reads,
            execution_cache,
            mut state_root_handle,
            config,
            cancel,
            best_payload: _,
        } = args;
        let chain_spec = client.chain_spec();
        let TaikoPayloadBuilderAttributes { transactions, anchor_transaction } =
            normalize_payload_config(&config, chain_spec.as_ref())?;
        let transactions =
            transactions.map(|txs| recover_transactions(txs, |tx| evm_config.recover_signer(tx)));
        let PayloadConfig { parent_header, attributes, payload_id, .. } = config;
        let timestamp = attributes.payload_attributes.timestamp;

        // Etna blocks are bounded in bytes. The header is sealed after execution, so the
        // transaction byte budget leaves room for a bound on its length.
        let is_etna = chain_spec.is_etna_active(timestamp);
        let env_attributes = next_block_env_attributes(&attributes);
        let tx_bytes_budget = is_etna.then(|| {
            let header_reserve = etna_header_length_bound(&parent_header, &env_attributes);
            max_txs_payload_len(header_reserve, ETNA_MAX_BLOCK_BYTES)
                .expect("the Etna header bound fits ETNA_MAX_BLOCK_BYTES")
        });

        // Execution reads go through the execution cache when one is supplied; `finish` roots the
        // block through the uncached provider, since the cache only serves EVM reads.
        let state_provider = client.state_by_block_hash(parent_header.hash())?;
        let evm_state_provider = (&state_provider).into_evm_state_provider();
        let cached_state_provider = execution_cache.map(|execution_cache| {
            CachedStateProvider::new(
                &evm_state_provider,
                execution_cache.cache().clone(),
                Some(CachedStateMetrics::zeroed(CachedStateMetricsSource::Builder)),
            )
        });
        let state = StateProviderDatabase::new(
            cached_state_provider
                .as_ref()
                .map(|provider| provider as &dyn EvmStateProvider)
                .unwrap_or(&evm_state_provider),
        );
        let db = cached_reads.as_db_mut(state);

        debug!(target: "payload_builder", id=%payload_id, parent_hash=?parent_header.hash(), parent_number=parent_header.number, "building new payload");

        let block_state_seed = selection_state_seed(parent_header.hash(), &env_attributes);
        let mut builder = evm_config
            .builder_for_next_block(db, &parent_header, env_attributes)
            .map_err(PayloadBuilderError::other)?;

        if is_etna {
            builder.executor_mut().enable_block_access_list_builder();
        }
        // Stream committed changes, including system calls, to the sparse trie task.
        let use_state_root_task = if let Some(task) = state_root_handle.as_mut() {
            let mut hook = task.take_state_hook();
            builder.set_state_hook(move |update| hook.on_state(update))
        } else {
            false
        };

        builder.apply_pre_execution_changes().map_err(PayloadBuilderError::other)?;

        let base_fee = builder.evm_env().block_base_fee();

        let execution = match &transactions {
            Some(transactions) => {
                debug!(target: "payload_builder", id=%payload_id, tx_count=transactions.len(), "using provided transaction list");
                execute_provided_transactions(
                    &mut builder,
                    transactions,
                    base_fee,
                    tx_bytes_budget,
                    &cancel,
                )?
            }
            None => {
                debug!(target: "payload_builder", id=%payload_id, "selecting transactions from mempool");
                let gas_limit = pool_gas_limit(
                    chain_spec.as_ref(),
                    timestamp,
                    attributes.block_metadata.gas_limit,
                );

                let ctx = PoolExecutionContext {
                    anchor_tx: anchor_transaction.as_ref(),
                    parent_header: &parent_header,
                    block_state_seed,
                    block_timestamp: timestamp,
                    payload_id: payload_id.to_string(),
                    base_fee,
                    gas_limit,
                    zk_overflows,
                    tx_bytes_budget,
                };

                execute_pool_transactions(&mut builder, pool, &chain_spec, &ctx, &cancel)?
            }
        };
        let ExecutionOutcome::Completed(mut total_fees) = execution else {
            return Ok(BuildOutcome::Cancelled);
        };

        // Finishing the executor drops its hook before the callback waits for the trie task.
        let outcome = builder.finish_with_state_root(state_provider.as_ref(), |_| {
            let Some(mut handle) = state_root_handle.filter(|_| use_state_root_task) else {
                return Ok(None);
            };
            match handle.state_root() {
                Ok(outcome) => {
                    debug!(target: "payload_builder", id=%payload_id, state_root=?outcome.state_root, "received state root from sparse trie");
                    Ok(Some((outcome.state_root, Arc::unwrap_or_clone(outcome.trie_updates))))
                }
                Err(err) => {
                    warn!(target: "payload_builder", id=%payload_id, %err, "sparse trie failed, falling back to sync state root");
                    Ok(None)
                }
            }
        })?;

        let BlockBuilderOutcome { execution_result, block, block_access_list, .. } = outcome;
        // Only pool builds check the item bound. A given list is the caller's block, and import
        // judges it.
        if transactions.is_none() &&
            let Some(bal) = &block_access_list
        {
            bal.as_bal().validate_gas_limit(block.gas_limit).map_err(PayloadBuilderError::other)?;
        }

        debug!(target: "payload_builder", id=%payload_id, sealed_block_header = ?block.sealed_header(), "sealed built block");

        if is_etna {
            ensure_within_max_block_bytes(block.sealed_block(), ETNA_MAX_BLOCK_BYTES)?;
            // Etna pays the beneficiary all base fees. Only receipts measure what senders paid.
            if let Some(last) = execution_result.receipts.last() {
                total_fees += U256::from(base_fee) * U256::from(last.cumulative_gas_used);
            }
        }

        Ok(BuildOutcome::Freeze(EthBuiltPayload::new(
            Arc::new(block),
            total_fees,
            None,
            block_access_list.map(|bal| bal.split().1),
        )))
    }

    /// Invoked when the payload job is being resolved and there is no payload yet.
    ///
    /// This can happen if the CL requests a payload before the first payload has been built.
    fn on_missing_payload(
        &self,
        _args: BuildArguments<Self::Attributes, Self::BuiltPayload>,
    ) -> MissingPayloadBehaviour<Self::BuiltPayload> {
        MissingPayloadBehaviour::AwaitInProgress
    }

    /// Always fails with `MissingPayload`: Taiko builds no empty payloads.
    fn build_empty_payload(
        &self,
        _config: PayloadConfig<TaikoPayloadAttributes>,
    ) -> Result<EthBuiltPayload, PayloadBuilderError> {
        Err(PayloadBuilderError::MissingPayload)
    }
}

/// Checks a payload job's attributes against its fork and decodes their transactions.
fn normalize_payload_config(
    config: &PayloadConfig<TaikoPayloadAttributes>,
    chain_spec: &TaikoChainSpec,
) -> Result<TaikoPayloadBuilderAttributes, PayloadBuilderError> {
    let timestamp = config.attributes.payload_attributes.timestamp;
    let is_etna_active = chain_spec.is_etna_active(timestamp);
    // Import rejects such a block. Only a custom genesis can split the two forks.
    if chain_spec.is_amsterdam_active_at_timestamp(timestamp) != is_etna_active {
        return Err(PayloadBuilderError::Internal(RethError::msg(
            "Amsterdam and Etna must activate together",
        )));
    }
    TaikoPayloadBuilderAttributes::try_new_for_fork(&config.attributes, is_etna_active)
        .map_err(PayloadBuilderError::other)
}

/// Returns the gas available to pool transactions: the full block limit from Etna on, and the
/// limit minus the legacy anchor reservation before it.
fn pool_gas_limit(chain_spec: &TaikoChainSpec, timestamp: u64, gas_limit: u64) -> u64 {
    if chain_spec.is_etna_active(timestamp) {
        gas_limit
    } else {
        gas_limit.saturating_sub(ANCHOR_V3_V4_GAS_LIMIT)
    }
}

/// Returns the block environment the payload job executes in, derived from its attributes. They
/// must have passed [`normalize_payload_config`], which checks that the base fee fits `u64`.
fn next_block_env_attributes(attributes: &TaikoPayloadAttributes) -> TaikoNextBlockEnvAttributes {
    let TaikoPayloadAttributes { payload_attributes, block_metadata, base_fee_per_gas, .. } =
        attributes;
    TaikoNextBlockEnvAttributes {
        timestamp: payload_attributes.timestamp,
        suggested_fee_recipient: block_metadata.beneficiary,
        prev_randao: payload_attributes.prev_randao,
        gas_limit: block_metadata.gas_limit,
        extra_data: block_metadata.extra_data.clone(),
        base_fee_per_gas: base_fee_per_gas.to(),
        parent_beacon_block_root: payload_attributes.parent_beacon_block_root,
    }
}

/// Checks that the sealed block's [`execution_block_length`] is at most `max_block_bytes`.
fn ensure_within_max_block_bytes(
    block: &SealedBlock<Block>,
    max_block_bytes: u64,
) -> Result<(), PayloadBuilderError> {
    let len = execution_block_length(block.header(), &block.body().transactions);
    if len as u64 > max_block_bytes {
        return Err(PayloadBuilderError::Internal(RethError::msg(format!(
            "built Etna executionBlock is {len} bytes, above {max_block_bytes}"
        ))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use alethia_reth_block::{
        factory::TaikoBlockExecutorFactory,
        testutil::{etna_chain_spec, recovered_tx},
    };
    use alethia_reth_chainspec::TAIKO_DEVNET;
    use alethia_reth_primitives::payload::attributes::{RpcL1Origin, TaikoBlockMetadata};
    use alloy_consensus::Header;
    use alloy_primitives::{Address, B256, Bytes};
    use alloy_rlp::Encodable;
    use alloy_rpc_types_engine::{PayloadAttributes as EthPayloadAttributes, PayloadId};
    use evm2::block::BlockExecutionResult;
    use reth_ethereum::chainspec::{EthereumHardfork, ForkCondition};
    use reth_evm::{
        BundleState,
        execute::{BlockAssembler, BlockAssemblerInput},
    };
    use reth_primitives_traits::SealedHeader;
    use reth_storage_api::noop::NoopProvider;

    fn test_payload_config(tx_list: Option<Bytes>) -> PayloadConfig<TaikoPayloadAttributes> {
        let parent_header = Arc::new(SealedHeader::seal_slow(Header {
            number: 7,
            gas_limit: 30_000_000,
            ..Default::default()
        }));
        let payload_id = PayloadId::new([9; 8]);
        let attributes = TaikoPayloadAttributes {
            payload_attributes: EthPayloadAttributes {
                timestamp: 100,
                prev_randao: B256::repeat_byte(0x11),
                suggested_fee_recipient: Address::repeat_byte(0x22),
                withdrawals: Some(Vec::new()),
                parent_beacon_block_root: Some(B256::with_last_byte(1)),
                slot_number: None,
                target_gas_limit: None,
            },
            base_fee_per_gas: U256::from(1u64),
            block_metadata: TaikoBlockMetadata {
                beneficiary: Address::repeat_byte(0x44),
                gas_limit: 30_000_000,
                timestamp: U256::from(100),
                mix_hash: B256::repeat_byte(0x55),
                tx_list,
                extra_data: Bytes::from_static(&[
                    100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                    0, 0, 0,
                ]),
            },
            l1_origin: None,
            anchor_transaction: None,
        };

        PayloadConfig::new(parent_header, attributes, payload_id)
    }

    fn chain_spec_with_etna_at(timestamp: u64) -> TaikoChainSpec {
        TAIKO_DEVNET.clone_with_devnet_etna_timestamp(timestamp).unwrap()
    }

    /// Returns an Etna pool job (45M gas limit, 1 gwei base fee) and its parent.
    fn etna_job() -> (SealedHeader, TaikoPayloadAttributes) {
        let mut config = test_payload_config(None);
        config.attributes.base_fee_per_gas = U256::from(1_000_000_000_u64);
        config.attributes.block_metadata.gas_limit = 45_000_000;
        config.attributes.payload_attributes.slot_number = Some(config.parent_header.number + 1);
        config.attributes.payload_attributes.target_gas_limit = Some(45_000_000);
        normalize_payload_config(&config, &etna_chain_spec())
            .expect("the Etna job should normalize");
        (config.parent_header.as_ref().clone(), config.attributes)
    }

    /// Assembles, with the builder's block environment and the real assembler, the block an Etna
    /// job seals after one transaction and `gas_used` gas.
    fn assemble_etna_block(
        parent: &SealedHeader,
        attributes: &TaikoPayloadAttributes,
        gas_used: u64,
    ) -> reth_ethereum::Block {
        let evm_config = TaikoEvmConfig::new(Arc::new(etna_chain_spec()));
        let env_attributes = next_block_env_attributes(attributes);
        let evm_env =
            evm_config.next_evm_env(parent, &env_attributes).expect("the Etna block env builds");
        let ctx = evm_config
            .context_for_next_block(parent, env_attributes)
            .expect("the Etna execution context builds");
        let tx =
            recovered_tx(Address::ZERO, Address::repeat_byte(0x66), 0, 1_000_000_000).into_inner();
        let output = BlockExecutionResult { gas_used, ..Default::default() };
        evm_config
            .block_assembler()
            .assemble_block(BlockAssemblerInput::<TaikoBlockExecutorFactory>::new(
                evm_env,
                ctx,
                parent,
                vec![tx],
                &output,
                &BundleState::default(),
                &NoopProvider::default(),
                B256::repeat_byte(0xab),
                Some(B256::repeat_byte(0xcd)),
            ))
            .expect("the Etna block should assemble")
    }

    #[test]
    fn block_env_takes_the_fee_recipient_from_the_metadata_and_the_randao_from_the_attributes() {
        let (_, attributes) = etna_job();
        let env = next_block_env_attributes(&attributes);
        assert_eq!(env.suggested_fee_recipient, Address::repeat_byte(0x44));
        assert_eq!(env.prev_randao, B256::repeat_byte(0x11));
    }

    #[test]
    fn etna_header_reserve_bounds_a_maximal_assembled_header() {
        let (parent, attrs) = etna_job();
        let reserve = etna_header_length_bound(&parent, &next_block_env_attributes(&attrs));

        // The reserve is exactly the length of the largest header this job can seal: every
        // assembler field is covered and nothing is counted twice.
        let maximal = assemble_etna_block(&parent, &attrs, 45_000_000).header;
        assert_eq!(maximal.length(), reserve);
    }

    #[test]
    fn ensure_within_max_block_bytes_is_exact() {
        let (parent, attrs) = etna_job();
        let block = SealedBlock::seal_slow(assemble_etna_block(&parent, &attrs, 21_000));
        let exact = execution_block_length(block.header(), &block.body().transactions) as u64;

        assert!(ensure_within_max_block_bytes(&block, exact).is_ok());
        assert!(ensure_within_max_block_bytes(&block, exact - 1).is_err());
    }

    #[test]
    fn pool_gas_limit_keeps_the_anchor_reserve_only_before_etna() {
        let spec = chain_spec_with_etna_at(100);
        assert_eq!(pool_gas_limit(&spec, 99, 1_500_000), 500_000);
        assert_eq!(pool_gas_limit(&spec, 99, 999_999), 0);
        assert_eq!(pool_gas_limit(&spec, 100, 1_500_000), 1_500_000);
    }

    #[test]
    fn etna_and_amsterdam_must_activate_together() {
        let (parent, attributes) = etna_job();
        let config = PayloadConfig::new(Arc::new(parent), attributes, PayloadId::default());
        let mut spec = etna_chain_spec();
        spec.inner.hardforks.insert(EthereumHardfork::Amsterdam, ForkCondition::Timestamp(101));
        let err = normalize_payload_config(&config, &spec).unwrap_err();
        assert!(err.to_string().contains("activate together"), "unexpected error: {err}");
    }

    #[test]
    fn legacy_normalization_keeps_zero_root_and_anchor_compatibility() {
        let mut config = test_payload_config(None);
        config.attributes.payload_attributes.parent_beacon_block_root = Some(B256::ZERO);
        config.attributes.l1_origin = Some(RpcL1Origin {
            block_id: U256::ZERO,
            l2_block_hash: B256::ZERO,
            l1_block_height: None,
            l1_block_hash: None,
            build_payload_args_id: [0; 8],
            is_forced_inclusion: false,
            signature: [0; 65],
        });
        config.attributes.anchor_transaction = Some(Bytes::from_static(&[0x01]));

        let err = normalize_payload_config(&config, &chain_spec_with_etna_at(101))
            .expect_err("legacy malformed anchor bytes should still reach anchor decoding");
        assert!(err.to_string().contains("anchor"), "unexpected error: {err}");
    }
}
