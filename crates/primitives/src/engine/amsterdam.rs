//! Conversion between `engine_newPayloadV5` arguments and Taiko execution data.

use crate::engine::types::{TaikoExecutionData, TaikoExecutionDataSidecar};
use alloy_primitives::B256;
use alloy_rpc_types_engine::{ExecutionPayloadV2, ExecutionPayloadV3, ExecutionPayloadV4};

impl TaikoExecutionData {
    /// Normalizes an `engine_newPayloadV5` payload and its beacon root. The block access list and
    /// slot number move to the sidecar. The sidecar roots and the header difficulty stay unset:
    /// Etna conversion takes them from the body and the fork.
    ///
    /// An Etna block has no blob gas, so it is not kept: the caller must reject a payload that
    /// declares any.
    pub fn from_new_payload_v5(
        payload: ExecutionPayloadV4,
        parent_beacon_block_root: B256,
    ) -> Self {
        let ExecutionPayloadV4 { payload_inner, block_access_list, slot_number } = payload;
        let ExecutionPayloadV2 { payload_inner, withdrawals } = payload_inner.payload_inner;

        Self {
            execution_payload: payload_inner.into(),
            taiko_sidecar: TaikoExecutionDataSidecar {
                tx_hash: B256::ZERO,
                withdrawals_hash: None,
                header_difficulty: None,
                taiko_block: Some(true),
                block_access_list: Some(block_access_list),
                slot_number: Some(slot_number),
                parent_beacon_block_root: Some(parent_beacon_block_root),
                withdrawals: Some(withdrawals),
            },
        }
    }

    /// Rebuilds the Engine payload of an Etna block, which has no blob gas, or returns `None` when
    /// the sidecar lacks one of its fields. The beacon root is dropped.
    pub fn into_payload_v4(self) -> Option<ExecutionPayloadV4> {
        let Self { execution_payload, taiko_sidecar } = self;
        Some(ExecutionPayloadV4 {
            payload_inner: ExecutionPayloadV3 {
                payload_inner: ExecutionPayloadV2 {
                    payload_inner: execution_payload.into(),
                    withdrawals: taiko_sidecar.withdrawals.unwrap_or_default(),
                },
                blob_gas_used: 0,
                excess_blob_gas: 0,
            },
            block_access_list: taiko_sidecar.block_access_list?,
            slot_number: taiko_sidecar.slot_number?,
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::types::TaikoExecutionData;
    use alloy_primitives::{Address, B256, Bloom, Bytes, U256};
    use alloy_rpc_types_engine::{
        ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3, ExecutionPayloadV4,
    };

    #[test]
    fn normalization_preserves_all_amsterdam_inputs() {
        let payload = ExecutionPayloadV4 {
            payload_inner: ExecutionPayloadV3 {
                payload_inner: ExecutionPayloadV2 {
                    payload_inner: ExecutionPayloadV1 {
                        parent_hash: B256::ZERO,
                        fee_recipient: Address::ZERO,
                        state_root: B256::ZERO,
                        receipts_root: B256::ZERO,
                        logs_bloom: Bloom::ZERO,
                        prev_randao: B256::ZERO,
                        block_number: 9,
                        gas_limit: 0,
                        gas_used: 0,
                        timestamp: 0,
                        extra_data: Bytes::new(),
                        base_fee_per_gas: U256::ZERO,
                        block_hash: B256::ZERO,
                        transactions: Vec::new(),
                    },
                    withdrawals: vec![Default::default()],
                },
                blob_gas_used: 0,
                excess_blob_gas: 0,
            },
            block_access_list: Bytes::from_static(&[0xc0]),
            slot_number: 9,
        };
        let root = B256::with_last_byte(0x22);

        let data = TaikoExecutionData::from_new_payload_v5(payload.clone(), root);
        let sidecar = &data.taiko_sidecar;

        assert_eq!(sidecar.header_difficulty, None);
        assert_eq!(sidecar.block_access_list, Some(Bytes::from_static(&[0xc0])));
        assert_eq!(sidecar.slot_number, Some(9));
        assert_eq!(sidecar.parent_beacon_block_root, Some(root));
        assert_eq!(data.execution_payload.transactions, Some(Vec::new()));

        // The sidecar serializes the Amsterdam inputs, so a JSON round trip keeps them.
        let json = serde_json::to_value(&data).unwrap();
        assert_eq!(json["blockAccessList"], "0xc0");
        assert_eq!(json["slotNumber"], "0x9");
        assert_eq!(serde_json::from_value::<TaikoExecutionData>(json).unwrap(), data);
        assert_eq!(data.into_payload_v4(), Some(payload));
    }
}
