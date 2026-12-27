//! Batch-to-last-block lookup helpers for `taikoAuth` RPC methods.

use alloy_consensus::{BlockHeader as _, Transaction as _};
use alloy_eips::BlockNumberOrTag;
use alloy_primitives::U256;
use jsonrpsee::core::RpcResult;
use reth::chainspec::{EthChainSpec, Hardforks};
use reth_db_api::transaction::DbTx;
use reth_node_api::Block;
use reth_primitives_traits::BlockBody as _;
use reth_provider::{BlockReaderIdExt, ChainSpecProvider, DBProvider, DatabaseProviderFactory};
use reth_rpc_eth_types::EthApiError;

use crate::eth::error::{TaikoApiError, internal_eth_error};
use alethia_reth_chainspec::{
    TAIKO_HOODI_CHAIN_ID, TAIKO_MAINNET_CHAIN_ID, hardfork::TaikoHardfork,
};
use alethia_reth_consensus::validation::ANCHOR_V4_SELECTOR;
use alethia_reth_db::model::{BatchToLastBlock, StoredL1OriginTable};
use alethia_reth_primitives::{decode_shasta_proposal_id, payload::attributes::RpcL1Origin};

use super::TaikoAuthExt;

/// Maximum number of blocks to scan backwards when resolving a batch ID, shortened in tests. Equals
/// taiko-geth's `maxBatchLookupBlocks`.
pub(super) const MAX_BACKWARD_SCAN_BLOCKS: u64 = if cfg!(test) { 64 } else { 768 * 21_600 };

/// Mainnet block number of the last Pacaya block accepted by batch lookup RPCs.
const TAIKO_MAINNET_LAST_PACAYA_BATCH_LOOKUP_BLOCK: u64 = 4_990_434;
/// Hoodi block number of the last Pacaya block accepted by batch lookup RPCs.
const TAIKO_HOODI_LAST_PACAYA_BATCH_LOOKUP_BLOCK: u64 = 3_951_005;

impl<Pool, Eth, Provider> TaikoAuthExt<Pool, Eth, Provider>
where
    Provider: DatabaseProviderFactory + BlockReaderIdExt + ChainSpecProvider<ChainSpec: Hardforks>,
{
    /// Reads the cached last block number for a batch ID from the database mapping only.
    pub(super) fn read_cached_last_block_number_by_batch_id(
        &self,
        batch_id: U256,
    ) -> RpcResult<Option<U256>> {
        let provider = self.provider.database_provider_ro().map_err(internal_eth_error)?;
        let block_number = provider
            .into_tx()
            .get::<BatchToLastBlock>(batch_id.to())
            .map_err(internal_eth_error)?;
        Ok(block_number.map(U256::from))
    }

    /// Removes resolved block numbers below this network's last Pacaya block threshold.
    pub(super) fn filter_batch_lookup_block_number(
        &self,
        block_number: Option<U256>,
    ) -> Option<U256> {
        let threshold = match self.provider.chain_spec().chain().id() {
            TAIKO_MAINNET_CHAIN_ID => TAIKO_MAINNET_LAST_PACAYA_BATCH_LOOKUP_BLOCK,
            TAIKO_HOODI_CHAIN_ID => TAIKO_HOODI_LAST_PACAYA_BATCH_LOOKUP_BLOCK,
            _ => 0,
        };
        block_number.filter(|block_number| *block_number >= U256::from(threshold))
    }

    /// Returns the parent of block `number`, or `None` at genesis.
    fn parent_block(&self, number: u64) -> Result<Option<Provider::Block>, EthApiError> {
        let Some(parent_number) = number.checked_sub(1) else {
            return Ok(None);
        };
        self.provider.block_by_number(parent_number).map_err(internal_eth_error)
    }

    /// Scans backwards to find the last block number for the provided batch ID.
    fn find_last_block_number_by_batch_id(&self, batch_id: U256) -> RpcResult<U256> {
        let latest_block = self
            .provider
            .block_by_number_or_tag(BlockNumberOrTag::Latest)
            .map_err(internal_eth_error)?;
        let Some(latest_block) = latest_block else {
            return Err(TaikoApiError::GethNotFound.into());
        };
        let head_number = latest_block.header().number();
        let db_provider = self.provider.database_provider_ro().map_err(internal_eth_error)?;
        let db_tx = db_provider.into_tx();

        let mut current_block = Some(latest_block);
        let mut scanned_blocks = 0u64;

        while let Some(block) = current_block {
            if scanned_blocks >= MAX_BACKWARD_SCAN_BLOCKS {
                return Err(TaikoApiError::ProposalLastBlockLookbackExceeded.into());
            }
            scanned_blocks += 1;
            let block_number = block.header().number();
            // Etna blocks have no anchor and no proposal ID in extraData. Skip them, by fork
            // schedule, so a lookup from an Etna head reaches the history below the fork.
            if self
                .provider
                .chain_spec()
                .fork(TaikoHardfork::Etna)
                .active_at_timestamp(block.header().timestamp())
            {
                current_block = self.parent_block(block_number)?;
                continue;
            }
            // Anchor transactions are expected to be first; bail if missing.
            let Some(first_tx) = block.body().transactions().first() else {
                break;
            };
            if !first_tx.input().starts_with(ANCHOR_V4_SELECTOR) {
                break;
            }

            let extra = block.header().extra_data();
            let Some(proposal_id) = decode_shasta_proposal_id(extra).map(U256::from) else {
                return Err(EthApiError::InvalidParams(format!(
                    "extraData too short for proposalId: {}",
                    extra.len()
                ))
                .into());
            };

            if proposal_id < batch_id {
                break;
            }
            if proposal_id > batch_id {
                current_block = self.parent_block(block_number)?;
                continue;
            }

            let l1_origin =
                db_tx.get::<StoredL1OriginTable>(block_number).map_err(internal_eth_error)?;
            // Skip preconfirmation blocks where L1 height is zero.
            if l1_origin.as_ref().is_some_and(|origin| origin.l1_block_height == U256::ZERO) {
                current_block = self.parent_block(block_number)?;
                continue;
            }

            // At the head, only a stored L1 origin confirms the match.
            if block_number == head_number && l1_origin.is_none() {
                return Err(TaikoApiError::ProposalLastBlockUncertain.into());
            }
            return Ok(U256::from(block_number));
        }

        Err(TaikoApiError::GethNotFound.into())
    }

    /// Resolves the last block number, preferring the DB cache before scanning.
    pub(super) fn resolve_last_block_number_by_batch_id(&self, batch_id: U256) -> RpcResult<U256> {
        if let Some(block_number) = self.read_cached_last_block_number_by_batch_id(batch_id)? {
            return Ok(block_number);
        }

        self.find_last_block_number_by_batch_id(batch_id)
    }

    /// Reads a stored L1 origin by resolved block ID.
    pub(super) fn read_l1_origin_by_block_id(
        &self,
        block_id: U256,
    ) -> RpcResult<Option<RpcL1Origin>> {
        let provider = self.provider.database_provider_ro().map_err(internal_eth_error)?;
        Ok(provider
            .into_tx()
            .get::<StoredL1OriginTable>(block_id.to())
            .map_err(internal_eth_error)?
            .map(|origin| origin.into_rpc()))
    }
}
