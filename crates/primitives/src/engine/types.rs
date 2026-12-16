//! Taiko execution payload and sidecar representations.
use alloy_primitives::{Address, B256, Bloom, Bytes, U256};
use alloy_rpc_types_engine::{
    ExecutionPayload, ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3,
    ExecutionPayloadV4,
};
use alloy_rpc_types_eth::Withdrawal;
use reth_payload_primitives::ExecutionPayload as ExecutionPayloadTr;

/// Represents the execution data for the Taiko network, which includes the execution payload and a
/// sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TaikoExecutionData {
    /// Base execution payload fields returned to the engine API.
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub execution_payload: TaikoExecutionPayloadV1,
    /// Taiko-specific sidecar metadata paired with the execution payload.
    #[cfg_attr(feature = "serde", serde(flatten))]
    pub taiko_sidecar: TaikoExecutionDataSidecar,
}

impl TaikoExecutionData {
    /// Converts the data into the engine `ExecutionPayload` enum: V4 when the sidecar carries the
    /// Osaka fields, a block access list and a slot number, V3 with the Osaka fields alone, V1
    /// otherwise.
    pub fn into_payload(self) -> ExecutionPayload {
        let Self { execution_payload, taiko_sidecar } = self;
        let payload_inner = ExecutionPayloadV1::from(execution_payload);
        let Some(osaka) = taiko_sidecar.osaka else {
            return ExecutionPayload::V1(payload_inner);
        };
        let v3 = ExecutionPayloadV3 {
            payload_inner: ExecutionPayloadV2 { payload_inner, withdrawals: osaka.withdrawals },
            blob_gas_used: osaka.blob_gas_used,
            excess_blob_gas: osaka.excess_blob_gas,
        };
        match (taiko_sidecar.block_access_list, taiko_sidecar.slot_number) {
            (Some(block_access_list), Some(slot_number)) => {
                ExecutionPayload::V4(ExecutionPayloadV4 {
                    payload_inner: v3,
                    block_access_list,
                    slot_number,
                })
            }
            _ => ExecutionPayload::V3(v3),
        }
    }
}

impl From<TaikoExecutionData> for ExecutionPayload {
    /// Converts Taiko execution data into the engine `ExecutionPayload` enum.
    fn from(input: TaikoExecutionData) -> Self {
        input.into_payload()
    }
}

/// Represents the sidecar data for the Taiko execution payload, which includes the transaction
/// hash, optional withdrawals hash, and a boolean indicating if the block is a Taiko block.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct TaikoExecutionDataSidecar {
    /// Transactions root hash for the payload.
    pub tx_hash: B256,
    /// Optional withdrawals root hash for the payload.
    pub withdrawals_hash: Option<B256>,
    /// Optional hash-relevant header difficulty restored from the original built block.
    pub header_difficulty: Option<U256>,
    /// Marker flag indicating whether this payload is a Taiko block.
    pub taiko_block: Option<bool>,
    /// RLP-encoded EIP-7928 block access list. Every Etna payload carries one, committed by the
    /// header's `blockAccessListHash`; pre-Etna payloads must leave it absent.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub block_access_list: Option<Bytes>,
    /// EIP-7843 slot number. Every Etna payload carries its own block number here; pre-Etna
    /// payloads must leave it absent.
    #[cfg_attr(
        feature = "serde",
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "alloy_serde::quantity::opt"
        )
    )]
    pub slot_number: Option<u64>,
    /// Hash-relevant Osaka payload fields retained for lossless block reconstruction.
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub osaka: Option<TaikoOsakaPayloadFields>,
}

/// Hash-relevant V3 payload fields and `newPayloadV5` side parameters retained internally.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct TaikoOsakaPayloadFields {
    /// Withdrawals whose trie root is committed by the reconstructed block header.
    pub withdrawals: Vec<Withdrawal>,
    /// Blob gas consumed by the block.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub blob_gas_used: u64,
    /// Excess blob gas carried into the block.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub excess_blob_gas: u64,
    /// Parent beacon block root committed by the block header.
    pub parent_beacon_block_root: B256,
    /// Blob hashes supplied alongside `newPayloadV5` for transaction consistency checks.
    pub expected_blob_versioned_hashes: Vec<B256>,
    /// Opaque EIP-7685 request values supplied alongside `newPayloadV5`.
    pub execution_requests: Vec<Bytes>,
}

impl ExecutionPayloadTr for TaikoExecutionData {
    /// Returns the parent hash of the block.
    fn parent_hash(&self) -> B256 {
        self.execution_payload.parent_hash
    }

    /// Returns the hash of the block.
    fn block_hash(&self) -> B256 {
        self.execution_payload.block_hash
    }

    /// Returns the block number.
    fn block_number(&self) -> u64 {
        self.execution_payload.block_number
    }

    /// Returns the withdrawals associated with the block, if any.
    fn withdrawals(&self) -> Option<&Vec<Withdrawal>> {
        self.taiko_sidecar.osaka.as_ref().map(|osaka| &osaka.withdrawals)
    }

    /// Returns the access list associated with the block, if any.
    fn block_access_list(&self) -> Option<&Bytes> {
        self.taiko_sidecar.block_access_list.as_ref()
    }

    /// Returns the parent beacon block root, if applicable.
    fn parent_beacon_block_root(&self) -> Option<B256> {
        self.taiko_sidecar.osaka.as_ref().map(|osaka| osaka.parent_beacon_block_root)
    }

    /// Returns the timestamp of the block.
    fn timestamp(&self) -> u64 {
        self.execution_payload.timestamp
    }

    /// Returns the gas used in the block.
    fn gas_used(&self) -> u64 {
        self.execution_payload.gas_used
    }

    /// Returns the gas limit of the block.
    fn gas_limit(&self) -> u64 {
        self.execution_payload.gas_limit
    }

    /// Returns the number of transactions in the payload.
    fn transaction_count(&self) -> usize {
        self.execution_payload.transactions.as_ref().map_or(0, Vec::len)
    }

    /// Returns the slot number for the payload, which an Etna payload sets to its block number.
    fn slot_number(&self) -> Option<u64> {
        self.taiko_sidecar.slot_number
    }
}

/// This structure maps on the ExecutionPayload structure of the beacon chain spec.
///
/// See also: <https://github.com/ethereum/execution-apis/blob/6709c2a795b707202e93c4f2867fa0bf2640a84f/src/engine/paris.md#executionpayloadv1>
/// NOTE: we change `transactions` to `Option<Vec<Bytes>>` to ensure backward compatibility with the
/// taiko-client driver behavior.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct TaikoExecutionPayloadV1 {
    /// Keccak256 hash of the parent header, used to link this payload to the canonical chain.
    pub parent_hash: B256,
    /// Coinbase account that receives execution-layer priority fees.
    pub fee_recipient: Address,
    /// Post-state trie root after executing all transactions in this payload.
    pub state_root: B256,
    /// Trie root over all transaction receipts produced by this payload.
    pub receipts_root: B256,
    /// Bloom filter aggregating receipt logs for fast topic/address matching.
    pub logs_bloom: Bloom,
    /// Beacon RANDAO mix committed into the payload header.
    pub prev_randao: B256,
    /// L2 block height represented by this payload.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub block_number: u64,
    /// Maximum total gas that can be consumed by transactions in this payload.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub gas_limit: u64,
    /// Actual gas consumed by transaction execution.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub gas_used: u64,
    /// Block timestamp (seconds since Unix epoch) chosen for this payload.
    #[cfg_attr(feature = "serde", serde(with = "alloy_serde::quantity"))]
    pub timestamp: u64,
    /// Opaque protocol-specific bytes committed in the header.
    pub extra_data: Bytes,
    /// Base fee per gas applied to transactions in this payload.
    pub base_fee_per_gas: U256,
    /// Header hash asserted by the builder/engine for this payload.
    pub block_hash: B256,
    /// RLP-encoded signed transactions; `None` preserves legacy optional-transaction behavior.
    #[serde(default)]
    pub transactions: Option<Vec<Bytes>>,
}

impl From<ExecutionPayloadV1> for TaikoExecutionPayloadV1 {
    /// Converts an `ExecutionPayloadV1` into a `TaikoExecutionPayloadV1`.
    fn from(payload: ExecutionPayloadV1) -> Self {
        Self {
            parent_hash: payload.parent_hash,
            fee_recipient: payload.fee_recipient,
            state_root: payload.state_root,
            receipts_root: payload.receipts_root,
            logs_bloom: payload.logs_bloom,
            prev_randao: payload.prev_randao,
            block_number: payload.block_number,
            gas_limit: payload.gas_limit,
            gas_used: payload.gas_used,
            timestamp: payload.timestamp,
            extra_data: payload.extra_data,
            base_fee_per_gas: payload.base_fee_per_gas,
            block_hash: payload.block_hash,
            transactions: Some(payload.transactions),
        }
    }
}

impl From<TaikoExecutionPayloadV1> for ExecutionPayloadV1 {
    /// Converts a `TaikoExecutionPayloadV1` into an `ExecutionPayloadV1`.
    fn from(val: TaikoExecutionPayloadV1) -> Self {
        ExecutionPayloadV1 {
            parent_hash: val.parent_hash,
            fee_recipient: val.fee_recipient,
            state_root: val.state_root,
            receipts_root: val.receipts_root,
            logs_bloom: val.logs_bloom,
            prev_randao: val.prev_randao,
            block_number: val.block_number,
            gas_limit: val.gas_limit,
            gas_used: val.gas_used,
            timestamp: val.timestamp,
            extra_data: val.extra_data,
            base_fee_per_gas: val.base_fee_per_gas,
            block_hash: val.block_hash,
            transactions: val.transactions.unwrap_or_default(),
        }
    }
}
