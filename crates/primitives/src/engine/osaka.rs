//! Lossless normalization of `engine_newPayloadV4` arguments into Taiko execution data.

use crate::engine::types::{
    TaikoExecutionData, TaikoExecutionDataSidecar, TaikoOsakaPayloadFields,
};
use alloy_consensus::proofs::{calculate_withdrawals_root, ordered_trie_root_encoded};
use alloy_primitives::{B256, Bytes};
use alloy_rpc_types_engine::ExecutionPayloadV3;

impl TaikoExecutionData {
    /// Normalizes the standard `engine_newPayloadV4` arguments without dropping hash-relevant
    /// inputs. The sidecar roots come from the actual body, and the payload carries no header
    /// difficulty.
    pub fn from_new_payload_v4(
        payload: ExecutionPayloadV3,
        expected_blob_versioned_hashes: Vec<B256>,
        parent_beacon_block_root: B256,
        execution_requests: Vec<Bytes>,
    ) -> Self {
        let ExecutionPayloadV3 { payload_inner, blob_gas_used, excess_blob_gas } = payload;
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
                block_access_list: None,
                slot_number: None,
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
    use alloy_rpc_types_engine::{ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3};

    #[test]
    fn normalization_preserves_all_osaka_inputs_and_derives_body_roots() {
        let payload = ExecutionPayloadV3 {
            payload_inner: ExecutionPayloadV2 {
                payload_inner: ExecutionPayloadV1 {
                    parent_hash: B256::ZERO,
                    fee_recipient: Address::ZERO,
                    state_root: B256::ZERO,
                    receipts_root: B256::ZERO,
                    logs_bloom: Bloom::ZERO,
                    prev_randao: B256::ZERO,
                    block_number: 0,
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
        };
        let root = B256::with_last_byte(0x22);
        let hashes = vec![B256::with_last_byte(0x33)];
        let requests = vec![Bytes::from_static(&[1, 2])];

        let data = TaikoExecutionData::from_new_payload_v4(
            payload,
            hashes.clone(),
            root,
            requests.clone(),
        );
        let osaka = data.taiko_sidecar.osaka.unwrap();

        assert_eq!(data.taiko_sidecar.header_difficulty, None);
        assert_eq!(osaka.parent_beacon_block_root, root);
        assert_eq!(osaka.blob_gas_used, 5);
        assert_eq!(osaka.excess_blob_gas, 7);
        assert_eq!(osaka.expected_blob_versioned_hashes, hashes);
        assert_eq!(osaka.execution_requests, requests);
        assert!(osaka.withdrawals.is_empty());
        assert_eq!(data.execution_payload.transactions, Some(Vec::new()));
        assert_eq!(data.taiko_sidecar.tx_hash, alloy_consensus::EMPTY_ROOT_HASH);
        assert_eq!(data.taiko_sidecar.withdrawals_hash, Some(alloy_consensus::EMPTY_ROOT_HASH));
    }
}
