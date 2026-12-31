//! Engine API type adapters for Taiko execution payloads.
use alloy_primitives::Bytes;
use alloy_rpc_types_engine::{
    ExecutionPayloadEnvelopeV2, ExecutionPayloadEnvelopeV3, ExecutionPayloadEnvelopeV4,
    ExecutionPayloadEnvelopeV5, ExecutionPayloadEnvelopeV6, ExecutionPayloadV1,
};
use reth_engine_primitives::EngineTypes;
use reth_ethereum_engine_primitives::EthBuiltPayload;
use reth_payload_primitives::{BuiltPayload, PayloadTypes};
use reth_primitives_traits::{NodePrimitives, SealedBlock};
use std::sync::Arc;

use self::types::{TaikoExecutionData, TaikoExecutionDataSidecar};
use crate::payload::attributes::TaikoPayloadAttributes;

mod amsterdam;
pub mod types;

/// The types used in the Taiko consensus engine.
#[derive(Debug, Default, Clone, serde::Deserialize, serde::Serialize)]
#[non_exhaustive]
pub struct TaikoEngineTypes;

impl PayloadTypes for TaikoEngineTypes {
    /// The execution payload type provided as input.
    type ExecutionData = TaikoExecutionData;
    /// The built payload type.
    type BuiltPayload = EthBuiltPayload;
    /// The RPC payload attributes type the CL node emits via the engine API.
    type PayloadAttributes = TaikoPayloadAttributes;

    /// Converts a block into an execution payload.
    ///
    /// The block access list, the header's slot number and the withdrawals travel on the sidecar
    /// unchanged, so engine validation sees exactly what the caller supplied: an Etna block needs
    /// the first two, a pre-Etna block with either fails closed, and no block has withdrawals.
    /// reth's `reth_newPayload` BlockRlp arm and the debug consensus clients route caller-supplied
    /// data through this method.
    fn block_to_payload(
        block: SealedBlock<
            <<Self::BuiltPayload as BuiltPayload>::Primitives as NodePrimitives>::Block,
        >,
        bal: Option<Bytes>,
    ) -> Self::ExecutionData {
        let tx_hash = block.transactions_root;
        let slot_number = block.header().slot_number;
        let withdrawals_hash = block.withdrawals_root;
        let header_difficulty = block.header().difficulty;
        let parent_beacon_block_root = block.header().parent_beacon_block_root;
        let withdrawals = block.body().withdrawals.as_ref().map(|list| list.to_vec());

        let payload = ExecutionPayloadV1::from_block_unchecked(block.hash(), &block.into_block());

        TaikoExecutionData {
            execution_payload: payload.into(),
            taiko_sidecar: TaikoExecutionDataSidecar {
                tx_hash,
                withdrawals_hash,
                header_difficulty: Some(header_difficulty),
                taiko_block: Some(true),
                block_access_list: bal,
                slot_number,
                parent_beacon_block_root,
                withdrawals,
            },
        }
    }
}

impl From<EthBuiltPayload> for TaikoExecutionData {
    /// Converts a built payload into Taiko execution data, keeping the block access list the
    /// builder recorded.
    fn from(value: EthBuiltPayload) -> Self {
        let block_access_list = value.block_access_list().cloned();
        let block = Arc::unwrap_or_clone(value.into_block_arc()).into_sealed_block();
        TaikoEngineTypes::block_to_payload(block, block_access_list)
    }
}

impl EngineTypes for TaikoEngineTypes {
    /// Execution Payload V1 envelope type.
    type ExecutionPayloadEnvelopeV1 = ExecutionPayloadV1;
    /// Execution Payload V2 envelope type.
    type ExecutionPayloadEnvelopeV2 = ExecutionPayloadEnvelopeV2;
    /// Execution Payload V3 envelope type.
    type ExecutionPayloadEnvelopeV3 = ExecutionPayloadEnvelopeV3;
    /// Execution Payload V4 envelope type.
    type ExecutionPayloadEnvelopeV4 = ExecutionPayloadEnvelopeV4;
    /// Execution Payload V5 envelope type.
    type ExecutionPayloadEnvelopeV5 = ExecutionPayloadEnvelopeV5;
    /// Execution Payload V6 envelope type.
    type ExecutionPayloadEnvelopeV6 = ExecutionPayloadEnvelopeV6;
}

#[cfg(test)]
mod tests {
    use super::TaikoEngineTypes;
    use alloy_consensus::{Block, BlockBody, Header};
    use alloy_primitives::{B256, U256};
    use reth_payload_primitives::PayloadTypes;
    use reth_primitives_traits::SealedBlock;

    #[test]
    fn block_conversion_preserves_the_difficulty_and_beacon_root() {
        let root = B256::with_last_byte(0x11);
        let block = Block {
            header: Header {
                transactions_root: alloy_consensus::EMPTY_ROOT_HASH,
                withdrawals_root: Some(alloy_consensus::EMPTY_ROOT_HASH),
                difficulty: U256::from(91),
                parent_beacon_block_root: Some(root),
                ..Default::default()
            },
            body: BlockBody { withdrawals: Some(Default::default()), ..Default::default() },
        };
        let hash = block.header.hash_slow();

        let data =
            TaikoEngineTypes::block_to_payload(SealedBlock::new_unchecked(block, hash), None);

        assert_eq!(data.execution_payload.block_hash, hash);
        assert_eq!(data.taiko_sidecar.header_difficulty, Some(U256::from(91)));
        assert_eq!(data.taiko_sidecar.parent_beacon_block_root, Some(root));
    }

    #[test]
    fn amsterdam_block_and_built_payload_keep_their_access_list_and_slot() {
        use reth_ethereum_engine_primitives::EthBuiltPayload;
        use reth_primitives_traits::RecoveredBlock;
        use std::sync::Arc;

        let bal = alloy_primitives::Bytes::from_static(&[0xc0]);
        let block = Block {
            header: Header {
                number: 9,
                base_fee_per_gas: Some(1),
                transactions_root: alloy_consensus::EMPTY_ROOT_HASH,
                withdrawals_root: Some(alloy_consensus::EMPTY_ROOT_HASH),
                blob_gas_used: Some(0),
                excess_blob_gas: Some(0),
                block_access_list_hash: Some(alloy_primitives::keccak256(&bal)),
                slot_number: Some(9),
                ..Default::default()
            },
            body: BlockBody { withdrawals: Some(Default::default()), ..Default::default() },
        };

        let built = EthBuiltPayload::new(
            Arc::new(RecoveredBlock::new_unhashed(block, Vec::new())),
            U256::ZERO,
            None,
            Some(bal.clone()),
        );
        let data = super::TaikoExecutionData::from(built);
        assert_eq!(data.taiko_sidecar.block_access_list, Some(bal));
        assert_eq!(data.taiko_sidecar.slot_number, Some(9));
    }
}
