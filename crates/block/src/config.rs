//! Taiko block and EVM configuration used by node and payload services.
use std::sync::Arc;

use alethia_reth_evm::evm::TaikoEvmTypes;
use alloy_consensus::{BlockHeader, Header};
#[cfg(feature = "net")]
use alloy_eips::Decodable2718;
use alloy_hardforks::EthereumHardforks;
use alloy_primitives::{Address, B256, Bytes, U256};
use evm2::env::BlockEnv;
use reth_chainspec::EthChainSpec;
use reth_ethereum_forks::Hardforks;
use reth_ethereum_primitives::EthPrimitives;
#[cfg(feature = "net")]
use reth_ethereum_primitives::TransactionSigned;
#[cfg(any(feature = "net", feature = "prover", not(feature = "std")))]
use reth_evm::BlockExecutionError;
#[cfg(feature = "net")]
use reth_evm::ConfigureEngineEvm;
use reth_evm::{ConfigureEvm, EvmEnvFor};
#[cfg(any(feature = "prover", not(feature = "std")))]
use reth_evm::{Database, Executor};
#[cfg(feature = "net")]
use reth_evm::{ExecutableTxIterator, ExecutionCtxFor, SenderRecoveryCache};
#[cfg(feature = "net")]
use reth_payload_primitives::ExecutionPayload;
use reth_primitives_traits::{BlockTy, SealedBlock, SealedHeader};
#[cfg(feature = "net")]
use reth_primitives_traits::{SignedTransaction, transaction::signed::RecoveryError};
#[cfg(feature = "net")]
use reth_rpc_eth_api::helpers::pending_block::BuildPendingEnv;
use reth_storage_errors::any::AnyError;

#[cfg(feature = "reth-std")]
use crate::assembler::TaikoBlockAssembler;
use crate::factory::{TaikoBlockExecutionCtx, TaikoBlockExecutorFactory};
use alethia_reth_chainspec::{
    hardfork::{TaikoHardfork, TaikoHardforks},
    spec::TaikoChainSpec,
};
use alethia_reth_evm::{factory::TaikoEvmFactory, spec::TaikoSpecId};
#[cfg(feature = "net")]
use alethia_reth_primitives::engine::types::TaikoExecutionData;

/// Error when base fee is missing from a block header.
#[derive(Debug, thiserror::Error)]
#[error("missing base_fee_per_gas in block {block_number}")]
pub struct MissingBaseFee {
    /// The block number where base fee was missing.
    pub block_number: u64,
}

/// A complete configuration of EVM for Taiko network.
#[derive(Debug, Clone)]
pub struct TaikoEvmConfig {
    /// Block executor factory configured for Taiko execution rules.
    pub executor_factory: TaikoBlockExecutorFactory,
    /// Senders that transaction ingress, block building and import share, or `None` to recover
    /// every signature.
    #[cfg(feature = "net")]
    pub sender_recovery_cache: Option<SenderRecoveryCache>,
}

impl TaikoEvmConfig {
    /// Creates the EVM configuration for the given chain spec.
    pub fn new(chain_spec: Arc<TaikoChainSpec>) -> Self {
        Self {
            executor_factory: TaikoBlockExecutorFactory::new(chain_spec),
            #[cfg(feature = "net")]
            sender_recovery_cache: None,
        }
    }

    /// Returns the sender of `tx`, from the cache if it is there. Fails if the signature is
    /// invalid, which the cache never holds.
    #[cfg(feature = "net")]
    pub fn recover_signer(&self, tx: &TransactionSigned) -> Result<Address, RecoveryError> {
        match &self.sender_recovery_cache {
            Some(cache) => cache.recover(tx),
            None => tx.try_recover(),
        }
    }

    /// Returns the chain spec associated with this configuration.
    pub const fn chain_spec(&self) -> &Arc<TaikoChainSpec> {
        self.executor_factory.spec()
    }
}

/// Taiko always has zero excess blob gas, so Cancun's minimum blob fee applies from Unzen.
fn blob_basefee(spec: TaikoSpecId) -> U256 {
    U256::from(spec >= TaikoSpecId::UNZEN)
}

/// Normalizes the parent beacon block root for Unzen/Cancun execution contexts.
///
/// Unzen activates Cancun semantics, which require a parent beacon block root for block execution.
fn normalize_parent_beacon_block_root(
    is_unzen_active: bool,
    parent_beacon_block_root: Option<B256>,
) -> Option<B256> {
    if is_unzen_active { parent_beacon_block_root.or(Some(B256::ZERO)) } else { None }
}

impl ConfigureEvm for TaikoEvmConfig {
    /// The primitives type used by the EVM.
    type Primitives = EthPrimitives;
    /// The error type that is returned by [`Self::next_evm_env`].
    type Error = AnyError;
    /// Context required for configuring next block environment.
    type NextBlockEnvCtx = TaikoNextBlockEnvAttributes;
    /// Configured [`reth_evm::BlockExecutorFactory`], contains [`TaikoEvmFactory`] internally.
    type BlockExecutorFactory = TaikoBlockExecutorFactory;
    /// The assembler to build a Taiko block.
    #[cfg(feature = "reth-std")]
    type BlockAssembler = TaikoBlockAssembler;

    /// Returns reference to the configured [`reth_evm::BlockExecutorFactory`].
    #[cfg(feature = "reth-std")]
    fn block_executor_factory(&self) -> &Self::BlockExecutorFactory {
        &self.executor_factory
    }

    /// Returns reference to the configured [`TaikoBlockAssembler`].
    #[cfg(feature = "reth-std")]
    fn block_assembler(&self) -> &Self::BlockAssembler {
        &TaikoBlockAssembler
    }

    /// Prover hosts run the executor the guest runs, which cannot use reth's standard one.
    #[cfg(any(feature = "prover", not(feature = "std")))]
    fn executor<DB: Database>(
        &self,
        db: DB,
    ) -> impl Executor<DB, Primitives = EthPrimitives, Error = BlockExecutionError> {
        crate::guest_executor::GuestExecutor::new(self, db)
    }

    /// Same executor for several blocks. Without `std`, reth's default supports no execution.
    #[cfg(any(feature = "prover", not(feature = "std")))]
    fn batch_executor<DB: Database>(
        &self,
        db: DB,
    ) -> impl Executor<DB, Primitives = EthPrimitives, Error = BlockExecutionError> {
        self.executor(db)
    }

    /// Creates a new [`reth_evm_ethereum::EthEvmEnv`] for the given header.
    fn evm_env(&self, header: &Header) -> Result<EvmEnvFor<Self>, Self::Error> {
        let spec = taiko_spec_by_timestamp_and_block_number(
            self.chain_spec(),
            header.timestamp,
            header.number,
        );
        let basefee: u64 = header
            .base_fee_per_gas()
            .ok_or_else(|| AnyError::new(MissingBaseFee { block_number: header.number() }))?;
        let block_env = BlockEnv::<TaikoEvmTypes> {
            number: U256::from(header.number()),
            beneficiary: header.beneficiary(),
            timestamp: U256::from(header.timestamp()),
            difficulty: U256::ZERO,
            prevrandao: header.mix_hash.into(),
            gas_limit: U256::from(header.gas_limit()),
            basefee: U256::from(basefee),
            blob_basefee: blob_basefee(spec),
            slot_num: U256::from(header.slot_number.unwrap_or_default()),
            ..Default::default()
        };

        Ok(TaikoEvmFactory.evm_env(spec, block_env, self.chain_spec().chain().id()))
    }

    /// Returns the configured [`reth_evm_ethereum::EthEvmEnv`] for `parent + 1` block.
    fn next_evm_env(
        &self,
        parent: &Header,
        attributes: &Self::NextBlockEnvCtx,
    ) -> Result<EvmEnvFor<Self>, Self::Error> {
        let number = parent.number + 1;
        self.evm_env(&Header {
            number,
            beneficiary: attributes.suggested_fee_recipient,
            timestamp: attributes.timestamp,
            mix_hash: attributes.prev_randao,
            gas_limit: attributes.gas_limit,
            base_fee_per_gas: Some(attributes.base_fee_per_gas),
            slot_number: self.chain_spec().is_etna_active(attributes.timestamp).then_some(number),
            ..Default::default()
        })
    }

    /// Returns the configured [`reth_evm::BlockExecutorFactory::ExecutionCtx`] for a given block.
    fn context_for_block<'a>(
        &self,
        block: &'a SealedBlock<BlockTy<Self::Primitives>>,
    ) -> Result<reth_evm::ExecutionCtxFor<'a, Self>, Self::Error>
    where
        Self: 'a,
    {
        let is_unzen_active = self.chain_spec().is_unzen_active(block.header().timestamp);
        Ok(TaikoBlockExecutionCtx {
            parent_hash: block.header().parent_hash,
            parent_beacon_block_root: block.header().parent_beacon_block_root,
            extra_data: block.header().extra_data.clone(),
            expected_difficulty: is_unzen_active.then_some(block.header().difficulty),
            finalized_block_zk_gas: Default::default(),
        })
    }

    /// Returns the configured [`reth_evm::BlockExecutorFactory::ExecutionCtx`] for `parent + 1`
    /// block.
    fn context_for_next_block(
        &self,
        parent: &SealedHeader,
        ctx: Self::NextBlockEnvCtx,
    ) -> Result<reth_evm::ExecutionCtxFor<'_, Self>, Self::Error> {
        let is_unzen_active = self.chain_spec().is_unzen_active(ctx.timestamp);
        Ok(TaikoBlockExecutionCtx {
            parent_hash: parent.hash(),
            parent_beacon_block_root: normalize_parent_beacon_block_root(
                is_unzen_active,
                ctx.parent_beacon_block_root,
            ),
            extra_data: ctx.extra_data,
            expected_difficulty: None,
            finalized_block_zk_gas: Default::default(),
        })
    }
}

#[cfg(feature = "net")]
impl ConfigureEngineEvm<TaikoExecutionData> for TaikoEvmConfig {
    /// Returns an [`EvmEnvFor`] for the given payload.
    fn evm_env_for_payload(
        &self,
        payload: &TaikoExecutionData,
    ) -> Result<EvmEnvFor<Self>, Self::Error> {
        self.evm_env(&Header {
            number: payload.block_number(),
            beneficiary: payload.execution_payload.fee_recipient,
            timestamp: payload.timestamp(),
            mix_hash: payload.execution_payload.prev_randao,
            gas_limit: payload.execution_payload.gas_limit,
            base_fee_per_gas: Some(payload.execution_payload.base_fee_per_gas.saturating_to()),
            slot_number: payload.slot_number(),
            ..Default::default()
        })
    }

    /// Returns an [`ExecutionCtxFor`] for the given payload.
    fn context_for_payload<'a>(
        &self,
        payload: &'a TaikoExecutionData,
    ) -> Result<ExecutionCtxFor<'a, Self>, Self::Error> {
        let is_unzen_active = self.chain_spec().is_unzen_active(payload.timestamp());
        let is_etna_active = self.chain_spec().is_etna_active(payload.timestamp());
        // Unzen commits the finalized block zk gas into the header difficulty, so payload
        // execution must validate it against the sidecar value the same way block re-execution
        // does. Requiring the sidecar value keeps `engine_newPayload` fail-closed instead of
        // silently skipping the check.
        let expected_difficulty =
            if self.chain_spec().commits_zk_gas_to_difficulty(payload.timestamp()) {
                Some(payload.taiko_sidecar.header_difficulty.ok_or_else(|| {
                    AnyError::new(BlockExecutionError::msg("missing header difficulty"))
                })?)
            } else {
                None
            };
        Ok(TaikoBlockExecutionCtx {
            parent_hash: payload.parent_hash(),
            parent_beacon_block_root: normalize_parent_beacon_block_root(
                is_unzen_active,
                // Etna executes the sidecar root. Legacy conversion commits the Unzen zero root,
                // independently of sidecar data.
                if is_etna_active { payload.parent_beacon_block_root() } else { None },
            ),
            extra_data: payload.execution_payload.extra_data.clone(),
            expected_difficulty,
            finalized_block_zk_gas: Default::default(),
        })
    }

    /// Returns an [`ExecutableTxIterator`] for the given payload.
    fn tx_iterator_for_payload(
        &self,
        payload: &TaikoExecutionData,
    ) -> Result<impl ExecutableTxIterator<Self>, Self::Error> {
        let txs = payload.execution_payload.transactions.clone().unwrap_or_default();
        let config = self.clone();
        let convert = move |tx: Bytes| {
            let tx = TransactionSigned::decode_2718_exact(tx.as_ref()).map_err(AnyError::new)?;
            let signer = config.recover_signer(&tx).map_err(AnyError::new)?;
            Ok::<_, AnyError>(reth_evm_ethereum::ExecutableRecoveredTx::new(tx.with_signer(signer)))
        };

        Ok((txs, convert))
    }
}

/// Context relevant for execution of a next block w.r.t Taiko.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaikoNextBlockEnvAttributes {
    /// The timestamp of the next block.
    pub timestamp: u64,
    /// The suggested fee recipient for the next block.
    pub suggested_fee_recipient: Address,
    /// The randomness value for the next block.
    pub prev_randao: B256,
    /// Block gas limit.
    pub gas_limit: u64,
    /// Encoded base fee share pctg parameters to include into block's `extra_data` field.
    pub extra_data: Bytes,
    /// The base fee per gas for the next block.
    pub base_fee_per_gas: u64,
    /// Parent beacon block root used by the EIP-4788 system call.
    pub parent_beacon_block_root: Option<B256>,
}

/// Map the latest active hardfork at the given timestamp or block number to a [`TaikoSpecId`].
pub fn taiko_spec_by_timestamp_and_block_number<C>(
    chain_spec: &C,
    timestamp: u64,
    block_number: u64,
) -> TaikoSpecId
where
    C: EthereumHardforks + EthChainSpec + Hardforks,
{
    if chain_spec.fork(TaikoHardfork::Etna).active_at_timestamp(timestamp) {
        TaikoSpecId::ETNA
    } else if chain_spec.fork(TaikoHardfork::Unzen).active_at_timestamp(timestamp) {
        TaikoSpecId::UNZEN
    } else if chain_spec.fork(TaikoHardfork::Shasta).active_at_timestamp(timestamp) {
        TaikoSpecId::SHASTA
    } else if chain_spec
        .fork(TaikoHardfork::Pacaya)
        .active_at_timestamp_or_number(timestamp, block_number)
    {
        TaikoSpecId::PACAYA
    } else if chain_spec
        .fork(TaikoHardfork::Ontake)
        .active_at_timestamp_or_number(timestamp, block_number)
    {
        TaikoSpecId::ONTAKE
    } else {
        TaikoSpecId::GENESIS
    }
}

#[cfg(feature = "net")]
impl BuildPendingEnv<Header> for TaikoNextBlockEnvAttributes {
    /// Builds a [`ConfigureEvm::NextBlockEnvCtx`] for a simulated or local pending block.
    ///
    /// Etna refuses a zero beacon root, so a simulated block without its own keeps the one of an
    /// Etna parent. A pending block, the only one without overrides, gets none and fails before it
    /// executes pool transactions.
    fn build_pending_env(
        parent: &SealedHeader<Header>,
        block_overrides: Option<&alloy_rpc_types_eth::BlockOverrides>,
    ) -> Self {
        // Only Etna headers commit to a block access list.
        let etna_root = parent.block_access_list_hash.and(parent.parent_beacon_block_root);
        Self {
            timestamp: parent.timestamp.saturating_add(12),
            suggested_fee_recipient: parent.beneficiary,
            prev_randao: B256::random(),
            gas_limit: parent.gas_limit,
            extra_data: parent.extra_data.clone(),
            base_fee_per_gas: parent.base_fee_per_gas.unwrap_or_default(),
            parent_beacon_block_root: block_overrides
                .and_then(|overrides| overrides.beacon_root.or(etna_root)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alethia_reth_chainspec::{TAIKO_DEVNET, hardfork::TaikoHardfork};
    use alloy_hardforks::ForkCondition;

    #[test]
    fn latest_active_fork_selects_the_spec() {
        let mut chain_spec = (*TAIKO_DEVNET).as_ref().clone();
        for (fork, condition) in [
            (TaikoHardfork::Ontake, ForkCondition::Block(1)),
            (TaikoHardfork::Pacaya, ForkCondition::Block(2)),
            (TaikoHardfork::Shasta, ForkCondition::Timestamp(4)),
            (TaikoHardfork::Unzen, ForkCondition::Timestamp(5)),
            (TaikoHardfork::Etna, ForkCondition::Timestamp(10)),
        ] {
            chain_spec.inner.hardforks.insert(fork, condition);
        }

        for (timestamp, block_number, expected) in [
            (3, 0, TaikoSpecId::GENESIS),
            (3, 1, TaikoSpecId::ONTAKE),
            (3, 2, TaikoSpecId::PACAYA),
            (4, 2, TaikoSpecId::SHASTA),
            (9, 2, TaikoSpecId::UNZEN),
            (10, 2, TaikoSpecId::ETNA),
        ] {
            let selected =
                taiko_spec_by_timestamp_and_block_number(&chain_spec, timestamp, block_number);
            assert_eq!(selected, expected, "timestamp {timestamp}, block {block_number}");
        }
    }

    #[test]
    fn unzen_evm_env_sets_minimum_blob_fee_and_osaka_tx_gas_cap() {
        let config = TaikoEvmConfig::new(TAIKO_DEVNET.clone());
        let header =
            Header { number: 1, timestamp: 0, base_fee_per_gas: Some(1), ..Header::default() };

        let env = config.evm_env(&header).expect("unzen env should build");
        assert_eq!(env.block.blob_basefee, U256::from(1));
        assert_eq!(env.version.tx_gas_limit_cap, alloy_eips::eip7825::MAX_TX_GAS_LIMIT_OSAKA);
    }

    #[test]
    fn pre_unzen_normalization_discards_supplied_parent_beacon_block_root() {
        assert_eq!(normalize_parent_beacon_block_root(false, Some(B256::repeat_byte(0x11))), None);
    }

    #[cfg(feature = "net")]
    #[test]
    fn pending_env_preserves_beacon_root_override_for_unzen_context() {
        let root = B256::repeat_byte(0x33);
        let parent = SealedHeader::seal_slow(Header {
            number: 1,
            timestamp: 1,
            gas_limit: 30_000_000,
            base_fee_per_gas: Some(1),
            ..Header::default()
        });
        let overrides =
            alloy_rpc_types_eth::BlockOverrides { beacon_root: Some(root), ..Default::default() };
        let attributes = TaikoNextBlockEnvAttributes::build_pending_env(&parent, Some(&overrides));
        let config = TaikoEvmConfig::new(TAIKO_DEVNET.clone());

        let ctx = config
            .context_for_next_block(&parent, attributes)
            .expect("pending Unzen context should build");

        assert_eq!(ctx.parent_beacon_block_root, Some(root));
    }

    /// Without a root the block fails before it executes pool transactions. It could not be
    /// assembled anyway, because reth's pending builder makes no block access list.
    #[cfg(feature = "net")]
    #[test]
    fn local_pending_env_takes_no_beacon_root_from_an_etna_parent() {
        let parent = SealedHeader::seal_slow(Header {
            parent_beacon_block_root: Some(B256::repeat_byte(0x33)),
            block_access_list_hash: Some(B256::repeat_byte(0x44)),
            ..Header::default()
        });
        let attributes = TaikoNextBlockEnvAttributes::build_pending_env(&parent, None);
        assert_eq!(attributes.parent_beacon_block_root, None);
    }

    #[cfg(feature = "net")]
    mod payload_ctx {
        use super::*;
        use alethia_reth_primitives::engine::types::{
            TaikoExecutionDataSidecar, TaikoExecutionPayloadV1,
        };
        use alloy_primitives::Bloom;

        fn sample_payload(header_difficulty: Option<U256>) -> TaikoExecutionData {
            TaikoExecutionData {
                execution_payload: TaikoExecutionPayloadV1 {
                    parent_hash: B256::ZERO,
                    fee_recipient: Address::ZERO,
                    state_root: B256::ZERO,
                    receipts_root: B256::ZERO,
                    logs_bloom: Bloom::ZERO,
                    prev_randao: B256::ZERO,
                    block_number: 1,
                    gas_limit: 30_000_000,
                    gas_used: 0,
                    timestamp: 1,
                    extra_data: Bytes::new(),
                    base_fee_per_gas: U256::from(1_u64),
                    block_hash: B256::ZERO,
                    transactions: Some(vec![]),
                },
                taiko_sidecar: TaikoExecutionDataSidecar {
                    tx_hash: B256::ZERO,
                    withdrawals_hash: None,
                    header_difficulty,
                    taiko_block: Some(true),
                    block_access_list: None,
                    slot_number: None,
                    parent_beacon_block_root: None,
                    withdrawals: None,
                },
            }
        }

        #[test]
        fn payload_root_follows_etna_activation_without_changing_legacy_execution() {
            let mut spec = (*TAIKO_DEVNET).as_ref().clone();
            spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(50));
            spec.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(100));
            let config = TaikoEvmConfig::new(Arc::new(spec));
            let root = B256::with_last_byte(7);
            let mut payload = sample_payload(Some(U256::ZERO));
            payload.taiko_sidecar.parent_beacon_block_root = Some(root);
            for (timestamp, expected) in
                [(49, None), (50, Some(B256::ZERO)), (99, Some(B256::ZERO)), (100, Some(root))]
            {
                payload.execution_payload.timestamp = timestamp;
                let context = config.context_for_payload(&payload).unwrap();
                assert_eq!(context.parent_beacon_block_root, expected, "timestamp {timestamp}");
            }
        }

        #[test]
        fn import_reads_and_fills_the_shared_sender_cache() {
            use crate::testutil::recovered_tx;
            use alloy_eips::Encodable2718;
            use reth_evm::{ConvertTx, ExecutableTxParts, ExecutableTxTuple, RecoveredTx};

            let raw = recovered_tx(Address::ZERO, Address::ZERO, 0, 0).encoded_2718();
            let tx = TransactionSigned::decode_2718_exact(&raw).unwrap();
            let mut payload = sample_payload(None);
            payload.execution_payload.transactions = Some(vec![raw.into()]);
            let sender = |config: &TaikoEvmConfig| {
                let (txs, convert) = config.tx_iterator_for_payload(&payload).unwrap().into_parts();
                let raw = txs.into_iter().next().unwrap();
                *convert.convert(raw).unwrap().into_parts().1.signer()
            };
            let signer = tx.try_recover().unwrap();
            let mut config = TaikoEvmConfig::new(TAIKO_DEVNET.clone());
            assert_eq!(sender(&config), signer);

            let cache = SenderRecoveryCache::new(16);
            config.sender_recovery_cache = Some(cache.clone());
            assert_eq!(sender(&config), signer);
            assert_eq!(cache.get(tx.tx_hash()), Some(signer));

            // Only a cache hit can give a sender that differs from the signature's.
            let cached = Address::repeat_byte(0xaa);
            let cache = SenderRecoveryCache::new(16);
            cache.recover_with(&tx, |_| Ok(cached)).unwrap();
            config.sender_recovery_cache = Some(cache);
            assert_eq!(sender(&config), cached);
        }

        #[test]
        fn unzen_payload_ctx_rejects_missing_header_difficulty() {
            let config = TaikoEvmConfig::new(TAIKO_DEVNET.clone());
            let payload = sample_payload(None);

            let err = config
                .context_for_payload(&payload)
                .expect_err("Unzen payload ctx must require the sidecar header difficulty");

            assert!(err.to_string().contains("missing header difficulty"));
        }

        #[test]
        fn payload_ctx_expects_the_sidecar_difficulty_only_in_unzen() {
            let mut spec = (*TAIKO_DEVNET).as_ref().clone();
            spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(50));
            spec.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(100));
            let config = TaikoEvmConfig::new(Arc::new(spec));
            let difficulty = Some(U256::from(42_u64));
            // An Etna payload carries no sidecar difficulty.
            for (timestamp, header_difficulty, expected) in
                [(49, difficulty, None), (50, difficulty, difficulty), (100, None, None)]
            {
                let mut payload = sample_payload(header_difficulty);
                payload.execution_payload.timestamp = timestamp;

                let ctx = config.context_for_payload(&payload).expect("payload ctx should build");

                assert_eq!(ctx.expected_difficulty, expected, "timestamp {timestamp}");
            }
        }
    }
}
