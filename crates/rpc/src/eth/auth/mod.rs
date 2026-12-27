#![allow(clippy::too_many_arguments)]

use alloy_consensus::BlockHeader as _;
use alloy_eips::{BlockId, BlockNumberOrTag};
use alloy_json_rpc::RpcObject;
use alloy_primitives::{Address, Bytes, U256};
use jsonrpsee::{core::RpcResult, proc_macros::rpc};
use reth::transaction_pool::{PoolConsensusTx, PoolTransaction, TransactionPool};
use reth_db_api::transaction::{DbTx, DbTxMut};
use reth_ethereum::TransactionSigned;
use reth_evm::{
    ConfigureEvm,
    database::StateProviderDatabase,
    execute::{BlockBuilder, BlockExecutionError},
};
use reth_node_api::NodePrimitives;
use reth_provider::{
    BlockReaderIdExt, ChainSpecProvider, DBProvider, DatabaseProviderFactory, StateProvider,
    StateProviderFactory,
};
use reth_rpc_eth_api::{RpcConvert, RpcTransaction};
use reth_rpc_eth_types::EthApiError;
use serde::{Deserialize, Serialize};
use tracing::info;

use crate::eth::error::internal_eth_error;
use alethia_reth_block::{
    config::{TaikoEvmConfig, TaikoNextBlockEnvAttributes},
    executor::TaikoBlockExecutor,
    tx_selection::{
        DEFAULT_DA_ZLIB_GUARD_BYTES, SelectionOutcome, TxSelectionConfig, ZkOverflowMemory,
        select_and_execute_pool_transactions, selection_state_seed,
    },
};
use alethia_reth_chainspec::spec::TaikoExecutorSpec as _;
use alethia_reth_db::model::{
    BatchToLastBlock, STORED_L1_HEAD_ORIGIN_KEY, StoredL1HeadOriginTable, StoredL1OriginTable,
};
use alethia_reth_primitives::payload::attributes::RpcL1Origin;

mod lookup;

/// A pre-built transaction list that contains the mempool content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreBuiltTxList<T> {
    /// Selected transactions encoded for RPC response delivery.
    pub tx_list: Vec<T>,
    /// Estimated gas used by all transactions in `tx_list`.
    pub estimated_gas_used: u64,
    /// Total transaction-list byte length used for DA constraints.
    pub bytes_length: u64,
}

/// Conservative zk gas reserved for the mandatory anchor during tx-pool preselection.
///
/// Recent mainnet anchor-only blocks used 1,160,754 zk gas. The 2M reservation leaves modest
/// headroom for anchor execution changes while retaining 98% of the Unzen block budget for user
/// transactions. Revisit this value if the anchor implementation changes substantially.
const TX_POOL_ANCHOR_ZK_GAS_RESERVE: u64 = 2_000_000;

/// Applies the anchor zk gas safety margin before tx-pool transaction simulation.
fn reserve_anchor_zk_gas_for_tx_pool_selection(
    executor: &mut TaikoBlockExecutor<'_>,
) -> Result<(), BlockExecutionError> {
    executor.reserve_block_zk_gas(TX_POOL_ANCHOR_ZK_GAS_RESERVE)
}

#[cfg(test)]
pub(crate) mod tests;

/// Computes the combined gas budget across all requested candidate tx lists, rejecting
/// parameter combinations whose product does not fit in a `u64`.
fn combined_tx_lists_gas_limit(
    block_max_gas_limit: u64,
    max_transactions_lists: u64,
) -> Result<u64, EthApiError> {
    block_max_gas_limit.checked_mul(max_transactions_lists).ok_or_else(|| {
        EthApiError::InvalidParams(
            "`blockMaxGasLimit` * `maxTransactionsLists` overflows u64".to_string(),
        )
    })
}

#[rpc(server, namespace = "taikoAuth")]
/// Authenticated `taikoAuth` methods for origin storage, batch lookups and pool selection.
pub trait TaikoAuthExtApi<T: RpcObject> {
    /// Stores the current L1 head origin block id.
    #[method(name = "setHeadL1Origin")]
    async fn set_head_l1_origin(&self, id: U256) -> RpcResult<U256>;
    /// Upserts the given L1 origin entry.
    #[method(name = "updateL1Origin")]
    async fn update_l1_origin(&self, l1_origin: RpcL1Origin) -> RpcResult<Option<RpcL1Origin>>;
    /// Stores a signature for an existing L1 origin entry.
    #[method(name = "setL1OriginSignature")]
    async fn set_l1_origin_signature(&self, id: U256, signature: Bytes) -> RpcResult<RpcL1Origin>;
    /// Stores an explicit batch-to-last-block mapping.
    #[method(name = "setBatchToLastBlock")]
    async fn set_batch_to_last_block(&self, batch_id: U256, block_number: U256) -> RpcResult<U256>;
    /// Returns the last L1 origin for a given batch ID.
    #[method(name = "lastL1OriginByBatchID")]
    async fn last_l1_origin_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<RpcL1Origin>>;
    /// Returns the last block ID for a given batch ID.
    #[method(name = "lastBlockIDByBatchID")]
    async fn last_block_id_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<U256>>;
    /// Returns the cached last block ID for a given batch ID without scanning the chain.
    #[method(name = "lastCertainBlockIDByBatchID")]
    async fn last_certain_block_id_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<U256>>;
    /// Returns the cached L1 origin for a given batch ID without scanning the chain.
    #[method(name = "lastCertainL1OriginByBatchID")]
    async fn last_certain_l1_origin_by_batch_id(
        &self,
        batch_id: U256,
    ) -> RpcResult<Option<RpcL1Origin>>;
    /// Returns candidate transaction lists using a minimum tip threshold.
    #[method(name = "txPoolContentWithMinTip")]
    async fn tx_pool_content_with_min_tip(
        &self,
        beneficiary: Address,
        base_fee: u64,
        block_max_gas_limit: u64,
        max_bytes_per_tx_list: u64,
        locals: Option<Vec<Address>>,
        max_transactions_lists: u64,
        min_tip: u64,
    ) -> RpcResult<Vec<PreBuiltTxList<T>>>;

    /// Returns candidate transaction lists without enforcing a tip threshold.
    #[method(name = "txPoolContent")]
    async fn tx_pool_content(
        &self,
        beneficiary: Address,
        base_fee: u64,
        block_max_gas_limit: u64,
        max_bytes_per_tx_list: u64,
        locals: Option<Vec<Address>>,
        max_transactions_lists: u64,
    ) -> RpcResult<Vec<PreBuiltTxList<T>>>;

    /// Returns the built-in `EtnaStaking` proxy address every Etna block-start call targets, or
    /// `null` on a chain without one. Drivers compare it with the address their config hash
    /// commits.
    #[method(name = "etnaStakingAddress")]
    async fn etna_staking_address(&self) -> RpcResult<Option<Address>>;
}

/// A concrete implementation of the `TaikoAuthExtApi` trait.
pub struct TaikoAuthExt<Pool, Eth, Provider: DatabaseProviderFactory> {
    /// Provider used for block lookups and database access.
    provider: Provider,
    /// Transaction pool used during candidate-list selection.
    pool: Pool,
    /// RPC transaction converter used for pending tx formatting.
    tx_resp_builder: Eth,
    /// EVM configuration used to construct candidate payload environments.
    evm_config: TaikoEvmConfig,
    /// Zk gas overflows remembered across candidate-list selections.
    zk_overflows: ZkOverflowMemory,
}

impl<Pool, Eth, Provider: DatabaseProviderFactory> TaikoAuthExt<Pool, Eth, Provider> {
    /// Creates a new instance of `TaikoAuthExt` with the given provider and an empty zk gas
    /// overflow memory.
    pub fn new(
        provider: Provider,
        pool: Pool,
        tx_resp_builder: Eth,
        evm_config: TaikoEvmConfig,
    ) -> Self {
        Self { provider, pool, tx_resp_builder, evm_config, zk_overflows: Default::default() }
    }

    /// Stores the mapping from batch ID to its last block number.
    fn store_batch_to_last_block(&self, batch_id: U256, block_number: U256) -> RpcResult<U256> {
        let tx = self.provider.database_provider_rw().map_err(internal_eth_error)?.into_tx();
        tx.put::<BatchToLastBlock>(batch_id.to(), block_number.to()).map_err(internal_eth_error)?;
        tx.commit().map_err(internal_eth_error)?;
        Ok(batch_id)
    }
}

impl<Pool, Eth, Provider> TaikoAuthExtApiServer<RpcTransaction<Eth::Network>>
    for TaikoAuthExt<Pool, Eth, Provider>
where
    Pool: TransactionPool<Transaction: PoolTransaction<Consensus = TransactionSigned>> + 'static,
    Eth: RpcConvert<Primitives: NodePrimitives<SignedTx = PoolConsensusTx<Pool>>> + 'static,
    Provider: DatabaseProviderFactory
        + BlockReaderIdExt<Header = alloy_consensus::Header>
        + ChainSpecProvider<ChainSpec: reth::chainspec::Hardforks>
        + StateProviderFactory
        + 'static,
{
    /// Sets the L1 head origin in the database.
    async fn set_head_l1_origin(&self, id: U256) -> RpcResult<U256> {
        let tx = self.provider.database_provider_rw().map_err(internal_eth_error)?.into_tx();

        tx.put::<StoredL1HeadOriginTable>(STORED_L1_HEAD_ORIGIN_KEY, id.to::<u64>())
            .map_err(internal_eth_error)?;

        tx.commit().map_err(internal_eth_error)?;

        Ok(id)
    }

    /// Sets the L1 origin signature in the database.
    async fn set_l1_origin_signature(&self, id: U256, signature: Bytes) -> RpcResult<RpcL1Origin> {
        let tx = self.provider.database_provider_rw().map_err(internal_eth_error)?.into_tx();

        let mut l1_origin = tx
            .get::<StoredL1OriginTable>(id.to())
            .map_err(internal_eth_error)?
            .ok_or(crate::eth::error::TaikoApiError::GethNotFound)?;

        l1_origin.signature = <[u8; 65]>::try_from(signature.as_ref()).map_err(|_| {
            EthApiError::InvalidParams("Signature must be a 65-byte array".to_string())
        })?;

        tx.put::<StoredL1OriginTable>(l1_origin.block_id.to(), l1_origin.clone())
            .map_err(internal_eth_error)?;

        tx.commit().map_err(internal_eth_error)?;

        Ok(l1_origin.into_rpc())
    }

    /// Sets the mapping from batch ID to its last block number in the database.
    async fn set_batch_to_last_block(&self, batch_id: U256, block_number: U256) -> RpcResult<U256> {
        self.store_batch_to_last_block(batch_id, block_number)
    }

    /// Updates the L1 origin in the database.
    async fn update_l1_origin(&self, l1_origin: RpcL1Origin) -> RpcResult<Option<RpcL1Origin>> {
        let tx = self.provider.database_provider_rw().map_err(internal_eth_error)?.into_tx();

        tx.put::<StoredL1OriginTable>(l1_origin.block_id.to(), (&l1_origin).into())
            .map_err(internal_eth_error)?;

        tx.commit().map_err(internal_eth_error)?;

        Ok(Some(l1_origin))
    }

    /// Retrieves the last L1 origin for the given batch ID.
    async fn last_l1_origin_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<RpcL1Origin>> {
        let Some(block_id) = self.last_block_id_by_batch_id(batch_id).await? else {
            return Ok(None);
        };
        self.read_l1_origin_by_block_id(block_id)
    }

    /// Retrieves the last block ID for the given batch ID.
    async fn last_block_id_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<U256>> {
        Ok(self.filter_batch_lookup_block_number(Some(
            self.resolve_last_block_number_by_batch_id(batch_id)?,
        )))
    }

    /// Retrieves the cached last block ID for the given batch ID without fallback scanning.
    async fn last_certain_block_id_by_batch_id(&self, batch_id: U256) -> RpcResult<Option<U256>> {
        Ok(self.filter_batch_lookup_block_number(
            self.read_cached_last_block_number_by_batch_id(batch_id)?,
        ))
    }

    /// Retrieves the cached L1 origin for the given batch ID without fallback scanning.
    async fn last_certain_l1_origin_by_batch_id(
        &self,
        batch_id: U256,
    ) -> RpcResult<Option<RpcL1Origin>> {
        let Some(block_id) = self.last_certain_block_id_by_batch_id(batch_id).await? else {
            return Ok(None);
        };
        self.read_l1_origin_by_block_id(block_id)
    }

    /// Retrieves the transaction pool content with the given limits.
    async fn tx_pool_content(
        &self,
        beneficiary: Address,
        base_fee: u64,
        block_max_gas_limit: u64,
        max_bytes_per_tx_list: u64,
        locals: Option<Vec<Address>>,
        max_transactions_lists: u64,
    ) -> RpcResult<Vec<PreBuiltTxList<RpcTransaction<Eth::Network>>>> {
        self.tx_pool_content_with_min_tip(
            beneficiary,
            base_fee,
            block_max_gas_limit,
            max_bytes_per_tx_list,
            locals,
            max_transactions_lists,
            0,
        )
        .await
    }

    /// Retrieves the transaction pool content with the given limits and minimum tip.
    async fn tx_pool_content_with_min_tip(
        &self,
        beneficiary: Address,
        base_fee: u64,
        block_max_gas_limit: u64,
        max_bytes_per_tx_list: u64,
        locals: Option<Vec<Address>>,
        max_transactions_lists: u64,
        min_tip: u64,
    ) -> RpcResult<Vec<PreBuiltTxList<RpcTransaction<Eth::Network>>>> {
        if max_transactions_lists == 0 {
            return Err(EthApiError::InvalidParams(
                "`maxTransactionsLists` must not be `0`".to_string(),
            )
            .into());
        }
        let combined_gas_limit =
            combined_tx_lists_gas_limit(block_max_gas_limit, max_transactions_lists)?;

        let parent = &self
            .provider
            .latest_header()
            .map_err(internal_eth_error)?
            .ok_or(EthApiError::HeaderNotFound(BlockId::Number(BlockNumberOrTag::Latest)))?;

        let state_provider =
            self.provider.state_by_block_hash(parent.hash()).map_err(internal_eth_error)?;
        let mut db = StateProviderDatabase::new((&state_provider).into_evm_state_provider());

        info!(target: "taiko_rpc_payload_builder", ?parent, "Building prebuilt transaction based on the parent block");

        let env_attributes = TaikoNextBlockEnvAttributes {
            timestamp: parent.timestamp(),
            suggested_fee_recipient: beneficiary,
            prev_randao: parent.mix_hash().unwrap_or_default(),
            gas_limit: combined_gas_limit,
            extra_data: parent.extra_data().clone(),
            base_fee_per_gas: base_fee,
            parent_beacon_block_root: None,
        };
        let state_seed = selection_state_seed(parent.hash(), &env_attributes, &[]);
        let mut builder = self
            .evm_config
            .builder_for_next_block(&mut db, parent, env_attributes)
            .map_err(internal_eth_error)?;

        reserve_anchor_zk_gas_for_tx_pool_selection(builder.executor_mut())
            .map_err(|err| EthApiError::Internal(err.into()))?;

        info!(target: "taiko_rpc_payload_builder", ?base_fee, ?block_max_gas_limit, ?max_bytes_per_tx_list, ?locals, ?max_transactions_lists, "Building prebuilt transaction lists from the pool");

        let config = TxSelectionConfig {
            base_fee,
            gas_limit_per_list: block_max_gas_limit,
            max_da_bytes_per_list: max_bytes_per_tx_list,
            da_size_zlib_guard_bytes: DEFAULT_DA_ZLIB_GUARD_BYTES,
            max_lists: max_transactions_lists as usize,
            min_tip,
            locals: locals.unwrap_or_default(),
            state_seed,
            max_tx_bytes_per_list: None,
        };

        match select_and_execute_pool_transactions(
            &mut builder,
            &self.pool,
            &config,
            &self.zk_overflows,
            || false,
        ) {
            Ok(SelectionOutcome::Completed(lists)) => lists
                .into_iter()
                .map(|list| {
                    let tx_list = list
                        .transactions
                        .into_iter()
                        .map(|etx| {
                            self.tx_resp_builder
                                .fill_pending(etx.tx)
                                .map_err(|e| EthApiError::Other(Box::new(e.into())))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(PreBuiltTxList {
                        tx_list,
                        estimated_gas_used: list.gas.used(),
                        bytes_length: list.total_da_bytes,
                    })
                })
                .collect::<Result<Vec<_>, EthApiError>>()
                .map_err(Into::into),
            Ok(SelectionOutcome::Cancelled) => {
                // Should never happen since we pass || false
                unreachable!("tx selection should never be cancelled")
            }
            Err(err) => Err(EthApiError::Internal(err.into()).into()),
        }
    }

    /// Returns the block executor spec's built-in `EtnaStaking` proxy address.
    async fn etna_staking_address(&self) -> RpcResult<Option<Address>> {
        Ok(self.evm_config.block_executor_factory().spec().etna_staking_address())
    }
}
