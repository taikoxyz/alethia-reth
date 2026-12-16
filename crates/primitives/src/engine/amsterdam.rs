//! Lossless normalization of `engine_newPayloadV5` arguments into Taiko execution data.

use crate::engine::types::{
    TaikoExecutionData, TaikoExecutionDataSidecar, TaikoOsakaPayloadFields,
};
use alloy_consensus::proofs::{calculate_withdrawals_root, ordered_trie_root_encoded};
use alloy_primitives::{B256, Bytes};
use alloy_rpc_types_engine::{ExecutionPayloadV3, ExecutionPayloadV4};

impl TaikoExecutionData {
    /// Normalizes the standard `engine_newPayloadV5` arguments without dropping hash-relevant
    /// inputs. The block access list and slot number move to the sidecar, the sidecar roots come
    /// from the actual body, and the payload carries no header difficulty.
    pub fn from_new_payload_v5(
        payload: ExecutionPayloadV4,
        expected_blob_versioned_hashes: Vec<B256>,
        parent_beacon_block_root: B256,
        execution_requests: Vec<Bytes>,
    ) -> Self {
        let ExecutionPayloadV4 { payload_inner, block_access_list, slot_number } = payload;
        let ExecutionPayloadV3 { payload_inner, blob_gas_used, excess_blob_gas } = payload_inner;
        let withdrawals = payload_inner.withdrawals;
        let payload = payload_inner.payload_inner;
        let tx_hash = ordered_trie_root_encoded(&payload.transactions);
        let withdrawals_hash = Some(calculate_withdrawals_root(&withdrawals));

        Self {
            execution_payload: payload.into(),
            taiko_sidecar: TaikoExecutionDataSidecar {
                tx_hash,
                withdrawals_hash,
                header_difficulty: None,
                taiko_block: Some(true),
                block_access_list: Some(block_access_list),
                slot_number: Some(slot_number),
                osaka: Some(TaikoOsakaPayloadFields {
                    withdrawals,
                    blob_gas_used,
                    excess_blob_gas,
                    parent_beacon_block_root,
                    expected_blob_versioned_hashes,
                    execution_requests,
                }),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::types::TaikoExecutionData;
    use alloy_primitives::{Address, B256, Bloom, Bytes, U256};
    use alloy_rpc_types_engine::{
        ExecutionPayload, ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3,
        ExecutionPayloadV4,
    };

    #[test]
    fn normalization_preserves_all_amsterdam_inputs_and_derives_body_roots() {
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
                    withdrawals: Vec::new(),
                },
                blob_gas_used: 5,
                excess_blob_gas: 7,
            },
            block_access_list: Bytes::from_static(&[0xc0]),
            slot_number: 9,
        };
        let root = B256::with_last_byte(0x22);
        let hashes = vec![B256::with_last_byte(0x33)];
        let requests = vec![Bytes::from_static(&[1, 2])];

        let data = TaikoExecutionData::from_new_payload_v5(
            payload.clone(),
            hashes.clone(),
            root,
            requests.clone(),
        );
        let sidecar = &data.taiko_sidecar;
        let osaka = sidecar.osaka.as_ref().unwrap();

        assert_eq!(sidecar.header_difficulty, None);
        assert_eq!(sidecar.block_access_list, Some(Bytes::from_static(&[0xc0])));
        assert_eq!(sidecar.slot_number, Some(9));
        assert_eq!(osaka.parent_beacon_block_root, root);
        assert_eq!(osaka.blob_gas_used, 5);
        assert_eq!(osaka.excess_blob_gas, 7);
        assert_eq!(osaka.expected_blob_versioned_hashes, hashes);
        assert_eq!(osaka.execution_requests, requests);
        assert!(osaka.withdrawals.is_empty());
        assert_eq!(data.execution_payload.transactions, Some(Vec::new()));
        assert_eq!(sidecar.tx_hash, alloy_consensus::EMPTY_ROOT_HASH);
        assert_eq!(sidecar.withdrawals_hash, Some(alloy_consensus::EMPTY_ROOT_HASH));

        // The sidecar serializes the Amsterdam inputs, so a JSON round trip keeps them.
        let json = serde_json::to_value(&data).unwrap();
        assert_eq!(json["blockAccessList"], "0xc0");
        assert_eq!(json["slotNumber"], "0x9");
        assert_eq!(serde_json::from_value::<TaikoExecutionData>(json).unwrap(), data);
        assert_eq!(data.into_payload(), ExecutionPayload::V4(payload));
    }
}
