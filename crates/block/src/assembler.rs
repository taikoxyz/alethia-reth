//! Block assembler implementation for Taiko headers and block bodies.
use alethia_reth_evm::{spec::TaikoSpecId, zk_gas::schedule::schedule_for};
use alloy_consensus::{
    BlockBody, EMPTY_OMMER_ROOT_HASH, Header, TxReceipt, constants::EMPTY_WITHDRAWALS, proofs,
};
use alloy_eips::{eip7685::EMPTY_REQUESTS_HASH, merge::BEACON_NONCE};
use alloy_primitives::{B256, Bloom, U256};
use alloy_rlp::Encodable;
use alloy_rpc_types_eth::Withdrawals;
use reth_ethereum_primitives::Block;
use reth_evm::{
    BlockExecutionError,
    execute::{BlockAssembler, BlockAssemblerInput},
};
use reth_execution_types::BlockExecutionResult;
use reth_primitives_traits::{SealedHeader, logs_bloom};

use crate::{config::TaikoNextBlockEnvAttributes, factory::TaikoBlockExecutorFactory};

/// Stateless block assembler for Taiko headers and bodies.
#[derive(Clone, Copy, Debug, Default)]
pub struct TaikoBlockAssembler;

impl BlockAssembler<TaikoBlockExecutorFactory> for TaikoBlockAssembler {
    /// The block type produced by the assembler.
    type Block = Block;

    /// Builds a Taiko network block.
    fn assemble_block(
        &self,
        input: BlockAssemblerInput<'_, '_, TaikoBlockExecutorFactory>,
    ) -> Result<Self::Block, BlockExecutionError> {
        let BlockAssemblerInput {
            evm_env,
            execution_ctx: ctx,
            parent: _,
            transactions,
            output: BlockExecutionResult { receipts, requests: _, gas_used, blob_gas_used: _ },
            state_root,
            block_access_list_hash,
            ..
        } = input;

        let block_env = &evm_env.block;

        let transactions_root = proofs::calculate_transaction_root(&transactions);
        let receipts_root = proofs::calculate_receipt_root(
            &receipts.iter().map(TxReceipt::with_bloom_ref).collect::<Vec<_>>(),
        );
        let logs_bloom = logs_bloom(receipts.iter().flat_map(|r| r.logs()));

        let withdrawals = Some(Withdrawals::default());
        let withdrawals_root = Some(EMPTY_WITHDRAWALS);
        let is_unzen = evm_env.spec.is_enabled_in(TaikoSpecId::UNZEN);
        let requests_hash = is_unzen.then_some(EMPTY_REQUESTS_HASH);
        // Only a fork that meters zk gas (Unzen) commits it to the difficulty.
        let difficulty = if schedule_for(evm_env.spec).is_some() {
            U256::from(ctx.finalized_block_zk_gas())
        } else {
            U256::ZERO
        };

        let is_etna = evm_env.spec == TaikoSpecId::ETNA;
        if is_etna != block_access_list_hash.is_some() {
            return Err(BlockExecutionError::msg(
                "block access list presence does not match the Etna fork",
            ));
        }
        let header = Header {
            parent_hash: ctx.parent_hash,
            ommers_hash: EMPTY_OMMER_ROOT_HASH,
            beneficiary: block_env.beneficiary,
            state_root,
            transactions_root,
            receipts_root,
            withdrawals_root,
            logs_bloom,
            timestamp: block_env.timestamp.to(),
            mix_hash: block_env.prevrandao.into(),
            nonce: BEACON_NONCE.into(),
            base_fee_per_gas: Some(block_env.basefee.to()),
            number: block_env.number.to(),
            gas_limit: block_env.gas_limit.to(),
            difficulty,
            gas_used: *gas_used,
            extra_data: ctx.extra_data,
            parent_beacon_block_root: ctx.parent_beacon_block_root,
            blob_gas_used: is_unzen.then_some(0),
            excess_blob_gas: is_unzen.then_some(0),
            requests_hash,
            block_access_list_hash,
            slot_number: is_etna.then_some(block_env.slot_num.to()),
        };

        Ok(Block {
            header,
            body: BlockBody { transactions, ommers: Default::default(), withdrawals },
        })
    }
}

/// Returns an upper bound on the RLP length of every Etna header [`TaikoBlockAssembler`] can
/// assemble on `parent` with `attributes`: the header [`TaikoBlockAssembler::assemble_block`]
/// builds, with `gasUsed` at the gas limit and the zero difficulty. The two must change together.
pub fn etna_header_length_bound(
    parent: &SealedHeader,
    attributes: &TaikoNextBlockEnvAttributes,
) -> usize {
    Header {
        parent_hash: parent.hash(),
        ommers_hash: EMPTY_OMMER_ROOT_HASH,
        beneficiary: attributes.suggested_fee_recipient,
        state_root: B256::ZERO,
        transactions_root: B256::ZERO,
        receipts_root: B256::ZERO,
        logs_bloom: Bloom::ZERO,
        difficulty: U256::ZERO,
        number: parent.number + 1,
        gas_limit: attributes.gas_limit,
        gas_used: attributes.gas_limit,
        timestamp: attributes.timestamp,
        extra_data: attributes.extra_data.clone(),
        mix_hash: attributes.prev_randao,
        nonce: BEACON_NONCE.into(),
        base_fee_per_gas: Some(attributes.base_fee_per_gas),
        withdrawals_root: Some(EMPTY_WITHDRAWALS),
        blob_gas_used: Some(0),
        excess_blob_gas: Some(0),
        parent_beacon_block_root: Some(attributes.parent_beacon_block_root.unwrap_or_default()),
        requests_hash: Some(EMPTY_REQUESTS_HASH),
        block_access_list_hash: Some(B256::ZERO),
        slot_number: Some(parent.number + 1),
    }
    .length()
}

#[cfg(test)]
mod test {
    use reth_ethereum_primitives::Receipt;
    use reth_evm::BundleState;
    use reth_storage_api::noop::NoopProvider;

    use super::*;
    use crate::testutil::{unzen_evm_env, unzen_execution_ctx};

    #[test]
    fn assembled_unzen_block_uses_final_zk_gas_and_empty_blob_and_request_fields() {
        let assembler = TaikoBlockAssembler;
        let mut evm_env = unzen_evm_env();
        evm_env.block.difficulty = U256::from(999_u64);

        let ctx = unzen_execution_ctx();
        ctx.set_finalized_block_zk_gas(42);

        let parent = SealedHeader::seal_slow(Header::default());
        let output = BlockExecutionResult::<Receipt>::default();
        let bundle_state = BundleState::default();
        let state_provider = NoopProvider::default();

        let block = assembler
            .assemble_block(BlockAssemblerInput::<TaikoBlockExecutorFactory>::new(
                evm_env,
                ctx,
                &parent,
                vec![],
                &output,
                &bundle_state,
                &state_provider,
                B256::ZERO,
                None,
            ))
            .expect("Unzen block should assemble");

        assert_eq!(block.header.difficulty, U256::from(42_u64));
        assert_eq!(block.header.requests_hash, Some(EMPTY_REQUESTS_HASH));
        assert_eq!(block.header.blob_gas_used, Some(0));
        assert_eq!(block.header.excess_blob_gas, Some(0));
    }
}
