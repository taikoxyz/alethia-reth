//! Taiko header, block, and anchor transaction validation logic.
use std::{fmt::Debug, sync::Arc};

use alloy_consensus::{
    BlockHeader as AlloyBlockHeader, EMPTY_OMMER_ROOT_HASH,
    constants::{EMPTY_WITHDRAWALS, MAXIMUM_EXTRA_DATA_SIZE},
};
use alloy_eips::eip7685::EMPTY_REQUESTS_HASH;
use alloy_hardforks::EthereumHardforks;
use alloy_primitives::B256;
use reth_consensus::{Consensus, ConsensusError, FullConsensus, HeaderValidator, ReceiptRootBloom};
use reth_consensus_common::validation::{
    MAX_RLP_BLOCK_SIZE, validate_against_parent_hash_number, validate_body_against_header,
    validate_header_base_fee, validate_header_extra_data, validate_header_gas,
};
use reth_ethereum_consensus::validate_block_post_execution;
use reth_execution_types::BlockExecutionResult;
use reth_primitives_traits::{
    Block, BlockBody, BlockHeader, GotExpected, NodePrimitives, RecoveredBlock, SealedBlock,
    SealedHeader, SignedTransaction,
};

use crate::eip4396::{
    MAINNET_MIN_BASE_FEE, MIN_BASE_FEE, SHASTA_INITIAL_BASE_FEE, block_time_target,
    calculate_next_block_eip4396_base_fee,
};
use alethia_reth_chainspec::{TAIKO_MAINNET, hardfork::TaikoHardforks, spec::TaikoChainSpec};
use alethia_reth_primitives::{
    SHASTA_EXTRA_DATA_LEN,
    etna::{validate_etna_extra_data, validate_etna_root},
    transaction::is_allowed_tx_type,
};

/// Anchor transaction selectors, gas rules, and validation functions.
mod anchor;

pub use anchor::{
    ANCHOR_V1_SELECTOR, ANCHOR_V1_V2_GAS_LIMIT, ANCHOR_V2_SELECTOR, ANCHOR_V3_SELECTOR,
    ANCHOR_V3_V4_GAS_LIMIT, ANCHOR_V4_SELECTOR, AnchorValidationContext,
    validate_anchor_transaction, validate_anchor_transaction_in_block,
};

#[cfg(test)]
mod tests;

/// Minimal block reader interface used by Taiko consensus.
pub trait TaikoBlockReader: Send + Sync + Debug {
    /// Returns the timestamp of the block referenced by the given hash, if present.
    fn block_timestamp_by_hash(&self, hash: B256) -> Option<u64>;
}

/// Taiko consensus implementation.
///
/// Provides basic checks as outlined in the execution specs.
#[derive(Debug, Clone)]
pub struct TaikoBeaconConsensus {
    /// Chain spec used for hardfork and chain-id dependent rules.
    chain_spec: Arc<TaikoChainSpec>,
    /// Block reader used to resolve grandparent timestamps.
    block_reader: Arc<dyn TaikoBlockReader>,
}

impl TaikoBeaconConsensus {
    /// Create a new instance of [`TaikoBeaconConsensus`]
    pub fn new(chain_spec: Arc<TaikoChainSpec>, block_reader: Arc<dyn TaikoBlockReader>) -> Self {
        Self { chain_spec, block_reader }
    }
}

impl<N> FullConsensus<N> for TaikoBeaconConsensus
where
    N: NodePrimitives,
{
    /// Validate a block with regard to execution results:
    ///
    /// - Compares the receipts root in the block header to the block body
    /// - Compares the gas used in the block header to the actual gas usage after execution
    fn validate_block_post_execution(
        &self,
        block: &RecoveredBlock<N::Block>,
        result: &BlockExecutionResult<N::Receipt>,
        receipt_root_bloom: Option<ReceiptRootBloom>,
        block_access_list_hash: Option<B256>,
    ) -> Result<(), ConsensusError> {
        validate_block_post_execution(
            block,
            &self.chain_spec,
            result,
            receipt_root_bloom,
            block_access_list_hash,
        )?;
        validate_zk_gas_post_execution(block, self.chain_spec.as_ref(), &result.receipts)?;
        validate_anchor_transaction_in_block::<<N as NodePrimitives>::Block>(
            block,
            &self.chain_spec,
        )
    }
}

impl<B: Block> Consensus<B> for TaikoBeaconConsensus {
    /// Ensures the block response data matches the header.
    ///
    /// This ensures the body response items match the header's hashes:
    ///   - ommer hash
    ///   - transaction root
    ///   - withdrawals root
    fn validate_body_against_header(
        &self,
        body: &B::Body,
        header: &SealedHeader<B::Header>,
    ) -> Result<(), ConsensusError> {
        validate_body_against_header(body, header.header())
    }

    /// Validate a block without regard for state:
    ///
    /// - Compares the ommer hash in the block header to the block body
    /// - Compares the transactions root in the block header to the block body
    /// - Rejects blob transactions, and withdrawals in Etna block bodies
    /// - Enforces the Osaka encoded block size limit
    fn validate_block_pre_execution(&self, block: &SealedBlock<B>) -> Result<(), ConsensusError> {
        let ommers_hash = block.ommers_hash();

        // In Taiko network, ommer hash is always empty.
        if ommers_hash != EMPTY_OMMER_ROOT_HASH {
            return Err(ConsensusError::BodyOmmersHashDiff(
                GotExpected { got: ommers_hash, expected: EMPTY_OMMER_ROOT_HASH }.into(),
            ));
        }

        let body_ommers_hash =
            block.body().calculate_ommers_root().unwrap_or(EMPTY_OMMER_ROOT_HASH);
        if body_ommers_hash != EMPTY_OMMER_ROOT_HASH {
            return Err(ConsensusError::BodyOmmersHashDiff(
                GotExpected { got: body_ommers_hash, expected: EMPTY_OMMER_ROOT_HASH }.into(),
            ));
        }

        if self.chain_spec.is_osaka_active_at_timestamp(block.timestamp()) {
            let rlp_length = block.rlp_length();
            if rlp_length > MAX_RLP_BLOCK_SIZE {
                return Err(ConsensusError::BlockTooLarge {
                    rlp_length,
                    max_rlp_length: MAX_RLP_BLOCK_SIZE,
                });
            }
        }

        if let Err(error) = block.ensure_transaction_root_valid() {
            return Err(ConsensusError::BodyTransactionRootDiff(error.into()));
        }
        validate_no_blob_transactions(block.body().transactions())?;

        // Etna execution never applies body withdrawals, so a body carrying them would otherwise
        // import unchanged on paths that skip `newPayloadV4` conversion.
        if self.chain_spec.is_etna_active(block.header().timestamp()) &&
            block.body().withdrawals().is_some_and(|withdrawals| !withdrawals.is_empty())
        {
            return Err(ConsensusError::msg("Etna block body must not contain withdrawals"));
        }

        Ok(())
    }
}

impl<H> HeaderValidator<H> for TaikoBeaconConsensus
where
    H: BlockHeader,
{
    /// Validate if header is correct and follows consensus specification.
    ///
    /// This is called on standalone header to check if all hashes are correct.
    fn validate_header(&self, header: &SealedHeader<H>) -> Result<(), ConsensusError> {
        let header = header.header();
        let is_etna_active = self.chain_spec.is_etna_active(header.timestamp());
        validate_etna_root(is_etna_active, header.number(), header.parent_beacon_block_root())
            .map_err(ConsensusError::msg)?;
        if is_etna_active && header.number() != 0 {
            validate_etna_withdrawals_root(header)?;
        }

        let is_unzen = self.chain_spec.is_unzen_active(header.timestamp());
        if !is_unzen && !header.difficulty().is_zero() {
            return Err(ConsensusError::TheMergeDifficultyIsNotZero);
        }

        if !header.nonce().is_some_and(|nonce| nonce.is_zero()) {
            return Err(ConsensusError::TheMergeNonceIsNotZero);
        }

        if header.ommers_hash() != EMPTY_OMMER_ROOT_HASH {
            return Err(ConsensusError::TheMergeOmmerRootIsNotEmpty);
        }

        validate_header_extra_data(header, MAXIMUM_EXTRA_DATA_SIZE)?;

        // Non-genesis Etna headers use the 29-byte
        // [100 | generation(6) | anchorBlockNumber(6) | missBitmap(16)] layout, and Shasta/Unzen
        // headers the 7-byte [pctg | proposalId(6)] layout — the only shapes the drivers produce.
        // Reject anything else at import so a misbehaving block producer fails loudly here instead
        // of minting headers whose fields consumers cannot decode.
        if is_etna_active {
            validate_etna_extra_data(true, header.number(), header.extra_data())
                .map_err(ConsensusError::msg)?;
        } else if self.chain_spec.is_shasta_active(header.timestamp()) &&
            header.extra_data().len() != SHASTA_EXTRA_DATA_LEN
        {
            return Err(ConsensusError::msg(format!(
                "invalid Shasta extra-data length: have {}, want {SHASTA_EXTRA_DATA_LEN}",
                header.extra_data().len()
            )));
        }

        // Taiko schedules no Amsterdam fork — Unzen, the latest fork, activates Osaka-level
        // execution rules only — so nothing in this client builds or verifies EIP-7928 block
        // access lists, and reth's post-execution validation skips the access-list comparison
        // whenever the executor supplies no computed hash (always, here). Import is otherwise
        // fail-open where payload building already fails closed (`ensure_amsterdam_inactive`),
        // so reject the fork at the chokepoint every import path routes through: the engine
        // `newPayload` flow and staged sync both call `validate_header`.
        if self.chain_spec.is_amsterdam_active_at_timestamp(header.timestamp()) {
            return Err(ConsensusError::msg(
                "cannot validate a Taiko header with the Amsterdam fork active: EIP-7928 block access lists are unsupported",
            ));
        }

        // Upstream `EthBeaconConsensus` parity: pre-Amsterdam headers must not carry the
        // EIP-7928 header fields.
        if header.block_access_list_hash().is_some() {
            return Err(ConsensusError::BlockAccessListHashUnexpected);
        }
        if header.slot_number().is_some() {
            return Err(ConsensusError::SlotNumberUnexpected);
        }

        if is_unzen || is_etna_active {
            validate_unzen_header_fields(header, is_etna_active)?;
        }
        validate_header_gas(header)?;
        validate_header_base_fee(header, &self.chain_spec)
    }

    /// Validate that the header information regarding parent are correct.
    fn validate_header_against_parent(
        &self,
        header: &SealedHeader<H>,
        parent: &SealedHeader<H>,
    ) -> Result<(), ConsensusError> {
        validate_against_parent_hash_number(header.header(), parent)?;

        let header_base_fee =
            { header.header().base_fee_per_gas().ok_or(ConsensusError::BaseFeeMissing)? };

        if self.chain_spec.is_shasta_active(header.timestamp()) {
            // Shasta hardfork introduces stricter timestamp validation:
            // timestamps must strictly increase (no equal timestamps allowed)
            if header.timestamp() <= parent.timestamp() {
                return Err(ConsensusError::TimestampIsInPast {
                    parent_timestamp: parent.timestamp(),
                    timestamp: header.timestamp(),
                });
            }
            let min_base_fee_to_clamp = min_base_fee_to_clamp(self.chain_spec.as_ref());
            // The target follows this header's fork, so the first Etna block already uses 4 s
            // although its parent and grandparent are Unzen blocks.
            let block_time_target =
                block_time_target(self.chain_spec.is_etna_active(header.timestamp()));

            // Calculate the expected base fee using EIP-4396 rules. For the first post-genesis
            // block there is no grandparent timestamp, so reuse the default Shasta base fee.
            let expected_base_fee = if parent.number() == 0 {
                SHASTA_INITIAL_BASE_FEE
            } else {
                let parent_base_fee =
                    parent.header().base_fee_per_gas().ok_or(ConsensusError::BaseFeeMissing)?;
                parent_block_time(self.block_reader.as_ref(), parent)
                    .map(|block_time| {
                        calculate_next_block_eip4396_base_fee(
                            parent.header(),
                            block_time,
                            block_time_target,
                            parent_base_fee,
                            min_base_fee_to_clamp,
                        )
                    })
                    // If we cannot retrieve the grandparent timestamp (e.g. when running without a
                    // fully wired block reader), fall back to the header's base fee to avoid
                    // rejecting the block outright.
                    .unwrap_or(header_base_fee)
            };

            // Verify the block's base fee matches the expected value.
            if header_base_fee != expected_base_fee {
                return Err(ConsensusError::BaseFeeDiff(GotExpected {
                    got: header_base_fee,
                    expected: expected_base_fee,
                }));
            }
        } else {
            // For blocks before Shasta, the timestamp must be greater than or equal to the parent's
            // timestamp.
            if header.timestamp() < parent.timestamp() {
                return Err(ConsensusError::TimestampIsInPast {
                    parent_timestamp: parent.timestamp(),
                    timestamp: header.timestamp(),
                });
            }
        }

        Ok(())
    }
}

/// Requires zero blob gas and empty requests from Unzen onward. Before Etna, the beacon
/// root must also be zero. Etna's beacon root is checked separately by [`validate_etna_root`].
fn validate_unzen_header_fields(
    header: &impl BlockHeader,
    is_etna_active: bool,
) -> Result<(), ConsensusError> {
    if !is_etna_active && header.parent_beacon_block_root() != Some(B256::ZERO) {
        return Err(ConsensusError::msg("Noncanonical Taiko parent beacon block root"));
    }
    if header.blob_gas_used() != Some(0) {
        return Err(ConsensusError::msg("Noncanonical Taiko blob gas used"));
    }
    if header.excess_blob_gas() != Some(0) {
        return Err(ConsensusError::msg("Noncanonical Taiko excess blob gas"));
    }
    if header.requests_hash() != Some(EMPTY_REQUESTS_HASH) {
        return Err(ConsensusError::msg("Noncanonical Taiko requests hash"));
    }
    Ok(())
}

/// Validates zk-gas-specific post-execution rules that depend on both the canonical body and the
/// committed execution result.
fn validate_zk_gas_post_execution<B, R>(
    block: &RecoveredBlock<B>,
    chain_spec: &TaikoChainSpec,
    receipts: &[R],
) -> Result<(), ConsensusError>
where
    B: Block,
{
    if !chain_spec.is_unzen_active(block.header().timestamp()) {
        return Ok(());
    }

    let body_transaction_count = block.body().transactions().len();
    let committed_receipt_count = receipts.len();
    // Imported Unzen-or-later blocks are only valid when the canonical body ends exactly at the
    // last transaction that execution committed. If zk gas truncated execution earlier, the
    // offending transaction and all later transactions must be absent from the body as well.
    if body_transaction_count == committed_receipt_count {
        return Ok(());
    }

    Err(ConsensusError::msg(format!(
        "Unzen block body extends past zk gas truncation point: body has {body_transaction_count} transactions but execution committed {committed_receipt_count}"
    )))
}

/// Requires a non-genesis Etna header to commit to empty withdrawals.
///
/// Execution ignores withdrawals, so this applies `engine_newPayloadV4`'s rejection to P2P,
/// backfill and staged-sync imports, which skip that conversion.
fn validate_etna_withdrawals_root(header: &impl BlockHeader) -> Result<(), ConsensusError> {
    if header.withdrawals_root() != Some(EMPTY_WITHDRAWALS) {
        return Err(ConsensusError::msg(format!(
            "Etna block must commit to empty withdrawals: have withdrawals root {:?}",
            header.withdrawals_root()
        )));
    }
    Ok(())
}

/// Validates that the header has a base fee set (required after EIP-4396).
#[inline]
pub fn validate_against_parent_eip4396_base_fee<H: BlockHeader>(
    header: &H,
) -> Result<(), ConsensusError> {
    if header.base_fee_per_gas().is_none() {
        return Err(ConsensusError::BaseFeeMissing);
    }

    Ok(())
}

/// Calculates the time difference between the parent and grandparent blocks.
fn parent_block_time<H>(
    block_reader: &dyn TaikoBlockReader,
    parent: &SealedHeader<H>,
) -> Result<u64, ConsensusError>
where
    H: BlockHeader,
{
    let grandparent_hash = parent.header().parent_hash();
    let grandparent_timestamp = block_reader
        .block_timestamp_by_hash(grandparent_hash)
        .ok_or(ConsensusError::ParentUnknown { hash: grandparent_hash })?;

    // Match taiko-geth's uint64 subtraction.
    Ok(parent.header().timestamp().wrapping_sub(grandparent_timestamp))
}

#[inline]
/// Returns the minimum base fee to clamp to based on the chain ID.
fn min_base_fee_to_clamp(chain_spec: &TaikoChainSpec) -> u64 {
    if chain_spec.inner.chain.id() == TAIKO_MAINNET.inner.chain.id() {
        MAINNET_MIN_BASE_FEE
    } else {
        MIN_BASE_FEE
    }
}

/// Validates that no blob transactions are included in the block.
fn validate_no_blob_transactions<Tx: SignedTransaction>(
    transactions: &[Tx],
) -> Result<(), ConsensusError> {
    if transactions.iter().any(|tx| !is_allowed_tx_type(tx)) {
        return Err(ConsensusError::msg("Blob transactions are not allowed"));
    }
    Ok(())
}
