//! Taiko payload-builder attribute normalization and payload-id derivation.
use alloy_primitives::{Address, B256, Bytes, U256, keccak256};
use alloy_rlp::{Decodable, Encodable};
use alloy_rpc_types_engine::PayloadId;
#[cfg(feature = "net")]
use alloy_rpc_types_eth::Withdrawal;
use alloy_rpc_types_eth::Withdrawals;
use reth_ethereum_primitives::TransactionSigned;
#[cfg(feature = "net")]
use reth_payload_primitives::PayloadAttributes;
use reth_primitives_traits::{Recovered, SignerRecoverable};
use sha2::{Digest, Sha256};
use std::fmt::Debug;
use tracing::debug;

use crate::{
    extra_data::{ETNA_BASEFEE_SHARING_PCTG, ETNA_EXTRA_DATA_LEN},
    payload::attributes::TaikoPayloadAttributes,
};

/// Version byte stamped into every Taiko payload identifier, before and after Etna.
pub const PAYLOAD_ID_VERSION_V2: u8 = 2;

/// Taiko Payload Builder Attributes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TaikoPayloadBuilderAttributes {
    /// Unique identifier for the payload job.
    pub id: PayloadId,
    /// Parent block hash for the payload job.
    pub parent: B256,
    /// Suggested fee recipient from the CL payload attributes.
    pub suggested_fee_recipient: Address,
    /// Previous RANDAO mix from the CL payload attributes.
    pub prev_randao: B256,
    /// Withdrawals committed to the payload job.
    pub withdrawals: Withdrawals,
    /// Optional parent beacon block root for post-Cancun payloads.
    pub parent_beacon_block_root: Option<B256>,
    /// Taiko related attributes.
    /// The hash of the RLP-encoded transactions in the L2 block.
    pub tx_list_hash: B256,
    /// The coinbase for the L2 block.
    pub beneficiary: Address,
    /// The gas limit for the L2 block.
    pub gas_limit: u64,
    /// The timestamp for the L2 block.
    pub timestamp: u64,
    /// The mix hash for the L2 block.
    pub mix_hash: B256,
    /// The basefee for the L2 block.
    pub base_fee_per_gas: u64,
    /// The transactions inside the L2 block.
    ///
    /// - `None`: Transactions should be selected from the mempool (new mode).
    /// - `Some(vec)`: Use the provided transaction list (legacy mode).
    pub transactions: Option<Vec<Recovered<TransactionSigned>>>,
    /// The extra data for the L2 block.
    pub extra_data: Bytes,
    /// Prebuilt anchor transaction for new mode, decoded and recovered.
    pub anchor_transaction: Option<Recovered<TransactionSigned>>,
    /// EIP-7843 slot number the header commits to: the block's own number from Etna on, absent
    /// before.
    #[cfg_attr(feature = "serde", serde(default))]
    pub slot_number: Option<u64>,
    /// Requested gas limit: `gas_limit` from Etna on, absent before.
    #[cfg_attr(feature = "serde", serde(default))]
    pub target_gas_limit: Option<u64>,
}

#[cfg(feature = "net")]
impl PayloadAttributes for TaikoPayloadBuilderAttributes {
    /// Returns the precomputed payload identifier bound to these payload-job attributes.
    fn payload_id(&self, _parent_hash: &B256) -> PayloadId {
        self.id
    }

    /// Returns the timestamp for the running payload job.
    fn timestamp(&self) -> u64 {
        self.timestamp
    }

    /// Returns the withdrawals configured for the running payload job.
    fn withdrawals(&self) -> Option<&Vec<Withdrawal>> {
        Some(&self.withdrawals)
    }

    /// Returns the optional parent beacon block root for the running payload job.
    fn parent_beacon_block_root(&self) -> Option<B256> {
        self.parent_beacon_block_root
    }

    /// Returns the slot number the payload header commits to.
    fn slot_number(&self) -> Option<u64> {
        self.slot_number
    }

    /// Returns the requested gas limit, equal to `gas_limit` when present.
    fn target_gas_limit(&self) -> Option<u64> {
        self.target_gas_limit
    }
}

impl TaikoPayloadBuilderAttributes {
    /// Creates a new payload builder for the given parent block and the attributes.
    ///
    /// Derives the unique [`PayloadId`] for the given parent and attributes, stamped with the
    /// [`PAYLOAD_ID_VERSION_V2`] byte, under the pre-Etna rules.
    /// Callers that want a different version byte should invoke [`payload_id_taiko`] directly.
    pub fn try_new(
        parent: B256,
        attributes: TaikoPayloadAttributes,
    ) -> Result<Self, alloy_rlp::Error> {
        Self::try_new_for_fork(parent, attributes, false)
    }

    /// Rejects payload attributes that break the rules of the target fork. Every job requires
    /// `blockMetadata.timestamp` to equal the attributes' timestamp. An Etna job requires a slot
    /// number and a `targetGasLimit` equal to `blockMetadata.gasLimit`; an earlier job allows
    /// neither. Only the caller knows the parent, so it checks that the slot is the parent's
    /// number plus one.
    pub fn validate_for_fork(
        attributes: &TaikoPayloadAttributes,
        is_etna_active: bool,
    ) -> Result<(), alloy_rlp::Error> {
        if !block_metadata_timestamp_matches(attributes) {
            return Err(alloy_rlp::Error::Custom(
                "block metadata timestamp must match payload attributes timestamp",
            ));
        }
        if is_etna_active {
            if attributes
                .payload_attributes
                .parent_beacon_block_root
                .is_none_or(|root| root.is_zero())
            {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload requires a non-zero parent_beacon_block_root",
                ));
            }
            if attributes.anchor_transaction.is_some() {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload must not include anchor_transaction",
                ));
            }
            if attributes
                .payload_attributes
                .withdrawals
                .as_ref()
                .is_some_and(|withdrawals| !withdrawals.is_empty())
            {
                return Err(alloy_rlp::Error::Custom("Etna payload withdrawals must be empty"));
            }
            if attributes.block_metadata.extra_data.len() != ETNA_EXTRA_DATA_LEN {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload extra_data must contain exactly 29 bytes",
                ));
            }
            if attributes.block_metadata.extra_data[0] != ETNA_BASEFEE_SHARING_PCTG {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload extra_data[0] (basefeeSharingPctg) must be 100",
                ));
            }
            if attributes.payload_attributes.slot_number.is_none() {
                return Err(alloy_rlp::Error::Custom("Etna payload requires a slot_number"));
            }
            if attributes.payload_attributes.target_gas_limit !=
                Some(attributes.block_metadata.gas_limit)
            {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload target_gas_limit must equal block_metadata.gas_limit",
                ));
            }
        } else {
            if attributes
                .payload_attributes
                .parent_beacon_block_root
                .is_some_and(|root| !root.is_zero())
            {
                // A non-zero root would build a header that pre-Etna import rejects.
                return Err(alloy_rlp::Error::Custom(
                    "non-zero parent_beacon_block_root is unsupported on Taiko",
                ));
            }
            if attributes.payload_attributes.slot_number.is_some() ||
                attributes.payload_attributes.target_gas_limit.is_some()
            {
                return Err(alloy_rlp::Error::Custom(
                    "slot_number and target_gas_limit are unsupported before Etna",
                ));
            }
        }
        Ok(())
    }

    /// Normalizes payload attributes that pass [`Self::validate_for_fork`] for the target fork.
    pub fn try_new_for_fork(
        parent: B256,
        attributes: TaikoPayloadAttributes,
        is_etna_active: bool,
    ) -> Result<Self, alloy_rlp::Error> {
        Self::validate_for_fork(&attributes, is_etna_active)?;

        let id = payload_id_taiko(&parent, &attributes, PAYLOAD_ID_VERSION_V2);

        // Determine transaction source based on whether tx_list is provided.
        let transactions = match &attributes.block_metadata.tx_list {
            None => {
                // New mode: transactions will be selected from mempool during payload building
                None
            }
            Some(tx_list_bytes) => {
                // Legacy mode: decode and recover the provided transactions, skipping any that
                // fail signer recovery. If the list itself cannot be decoded, mine an empty block.
                // At Etna an undecodable list is an invalid parameter instead: an empty build there
                // is the evidence that lets a forced-inclusion transaction be skipped.
                let decoded = if is_etna_active {
                    alloy_rlp::decode_exact(tx_list_bytes)
                } else {
                    decode_transactions(tx_list_bytes)
                };
                let txs = match decoded.map(recover_transactions) {
                    Ok(txs) => txs,
                    Err(_) if is_etna_active => {
                        return Err(alloy_rlp::Error::Custom(
                            "Etna payload txList must be an RLP list of block-body transactions",
                        ));
                    }
                    Err(e) => {
                        debug!(
                            target: "payload_builder",
                            "Failed to decode transactions: {e}, bytes: {:?}, mining empty block",
                            tx_list_bytes
                        );
                        Vec::new()
                    }
                };
                Some(txs)
            }
        };

        // Compute tx_list_hash based on whether tx_list is provided
        let tx_list_hash =
            attributes.block_metadata.tx_list.as_deref().map(keccak256).unwrap_or_default();

        let anchor_transaction = attributes
            .anchor_transaction
            .as_ref()
            .map(|bytes| {
                TransactionSigned::decode(&mut &bytes[..])
                    .map_err(|_| alloy_rlp::Error::Custom("invalid anchor_transaction"))?
                    .try_into_recovered()
                    .map_err(|_| alloy_rlp::Error::Custom("anchor tx not recoverable"))
            })
            .transpose()?;

        let res = Self {
            id,
            parent,
            suggested_fee_recipient: attributes.payload_attributes.suggested_fee_recipient,
            prev_randao: attributes.payload_attributes.prev_randao,
            withdrawals: attributes.payload_attributes.withdrawals.unwrap_or_default().into(),
            parent_beacon_block_root: attributes.payload_attributes.parent_beacon_block_root,
            tx_list_hash,
            beneficiary: attributes.block_metadata.beneficiary,
            gas_limit: attributes.block_metadata.gas_limit,
            timestamp: attributes.block_metadata.timestamp.to(),
            mix_hash: attributes.payload_attributes.prev_randao,
            base_fee_per_gas: attributes
                .base_fee_per_gas
                .try_into()
                .map_err(|_| alloy_rlp::Error::Custom("invalid attributes.base_fee_per_gas"))?,
            extra_data: attributes.block_metadata.extra_data,
            transactions,
            anchor_transaction,
            slot_number: attributes.payload_attributes.slot_number,
            target_gas_limit: attributes.payload_attributes.target_gas_limit,
        };

        Ok(res)
    }

    /// Returns the id for the running payload job.
    pub const fn payload_id(&self) -> PayloadId {
        self.id
    }

    /// Returns the parent for the running payload job.
    pub const fn parent(&self) -> B256 {
        self.parent
    }

    /// Convenience accessor mirroring [`PayloadAttributes::timestamp`].
    pub const fn timestamp(&self) -> u64 {
        self.timestamp
    }

    /// Convenience accessor mirroring [`PayloadAttributes::parent_beacon_block_root`].
    pub const fn parent_beacon_block_root(&self) -> Option<B256> {
        self.parent_beacon_block_root
    }

    /// Returns the suggested fee recipient for the running payload job.
    pub const fn suggested_fee_recipient(&self) -> Address {
        self.suggested_fee_recipient
    }

    /// Returns the random beacon value for the running payload job.
    pub const fn prev_randao(&self) -> B256 {
        self.prev_randao
    }

    /// Convenience accessor mirroring [`PayloadAttributes::withdrawals`].
    pub const fn withdrawals(&self) -> &Withdrawals {
        &self.withdrawals
    }
}

/// Generates the payload id for the configured payload from the [`TaikoPayloadAttributes`].
///
/// Returns an 8-byte identifier by hashing the payload components with sha256 hash.
/// A zero parent beacon block root is hashed like an absent one, so pre-Etna IDs match the
/// drivers' stored fingerprints. Like reth's Amsterdam IDs, the slot number and the target gas
/// limit follow the root when present; pre-Etna attributes carry neither, so their IDs are
/// unchanged.
pub fn payload_id_taiko(
    parent: &B256,
    attributes: &TaikoPayloadAttributes,
    payload_version: u8,
) -> PayloadId {
    let mut hasher = Sha256::new();
    hasher.update(parent.as_slice());
    hasher.update(&attributes.payload_attributes.timestamp.to_be_bytes()[..]);
    hasher.update(attributes.payload_attributes.prev_randao.as_slice());
    hasher.update(attributes.payload_attributes.suggested_fee_recipient.as_slice());
    if let Some(withdrawals) = &attributes.payload_attributes.withdrawals {
        let mut buf = Vec::with_capacity(withdrawals.length());
        withdrawals.encode(&mut buf);
        hasher.update(buf);
    }

    if let Some(root) =
        attributes.payload_attributes.parent_beacon_block_root.filter(|root| !root.is_zero())
    {
        hasher.update(root);
    }
    if let Some(slot_number) = attributes.payload_attributes.slot_number {
        hasher.update(slot_number.to_be_bytes());
    }
    if let Some(target_gas_limit) = attributes.payload_attributes.target_gas_limit {
        hasher.update(target_gas_limit.to_be_bytes());
    }

    // Include tx_list hash if provided (legacy mode), otherwise use zero hash (new mode)
    let tx_hash = attributes.block_metadata.tx_list.as_deref().map(keccak256).unwrap_or_default();
    hasher.update(tx_hash);
    hasher.update(attributes.block_metadata.extra_data.as_ref());

    let mut out = hasher.finalize();
    out[0] = payload_version;
    let mut id_bytes = [0u8; 8];
    id_bytes.copy_from_slice(&out[..8]);
    PayloadId::new(id_bytes)
}

/// Returns whether `blockMetadata.timestamp` equals the attributes' timestamp, as every job
/// requires.
fn block_metadata_timestamp_matches(attributes: &TaikoPayloadAttributes) -> bool {
    attributes.block_metadata.timestamp == U256::from(attributes.payload_attributes.timestamp)
}

/// Decode RLP-encoded bytes into signed transactions.
fn decode_transactions(bytes: &[u8]) -> Result<Vec<TransactionSigned>, alloy_rlp::Error> {
    Vec::<TransactionSigned>::decode(&mut &bytes[..])
}

/// Decode an RLP transaction list and recover each signer, dropping any transaction whose signer
/// cannot be recovered.
///
/// This mirrors Taiko's lenient tx-list ingestion: a malformed top-level RLP list is reported as an
/// error (so callers can decide whether to fall back, e.g. mine an empty block), while individual
/// transactions that fail signer recovery are skipped rather than failing the whole list.
pub fn decode_recovered_transactions(
    bytes: &[u8],
) -> Result<Vec<Recovered<TransactionSigned>>, alloy_rlp::Error> {
    decode_transactions(bytes).map(recover_transactions)
}

/// Recovers signers from a decoded transaction list, dropping transactions with invalid signatures.
fn recover_transactions(txs: Vec<TransactionSigned>) -> Vec<Recovered<TransactionSigned>> {
    txs.into_iter()
        .filter_map(|tx| match tx.try_into_recovered() {
            Ok(recovered) => Some(recovered),
            Err(e) => {
                debug!("Failed to recover transaction: {e}, skipping invalid transaction");
                None
            }
        })
        .collect()
}

#[cfg(all(test, feature = "net"))]
mod test {
    use super::*;
    use crate::payload::attributes::{RpcL1Origin, TaikoBlockMetadata, TaikoPayloadAttributes};
    use alloy_consensus::Header;
    use alloy_primitives::{Address, Bytes, U256, hex};
    use alloy_rpc_types_engine::PayloadAttributes as EthPayloadAttributes;
    use reth_chainspec::ChainSpec;
    use reth_engine_local::LocalPayloadAttributesBuilder;
    use reth_payload_primitives::PayloadAttributesBuilder;
    use reth_primitives_traits::SealedHeader;
    use std::sync::Arc;

    fn default_l1_origin() -> RpcL1Origin {
        RpcL1Origin {
            block_id: U256::ZERO,
            l2_block_hash: B256::ZERO,
            l1_block_hash: None,
            l1_block_height: None,
            build_payload_args_id: [0; 8],
            is_forced_inclusion: false,
            signature: [0; 65],
        }
    }

    fn default_eth_payload_attributes(timestamp: u64) -> EthPayloadAttributes {
        EthPayloadAttributes {
            timestamp,
            prev_randao: B256::ZERO,
            suggested_fee_recipient: Address::ZERO,
            withdrawals: Some(vec![]),
            parent_beacon_block_root: Some(B256::ZERO),
            slot_number: None,
            target_gas_limit: None,
        }
    }

    fn create_block_metadata(timestamp: u64, tx_list: Option<Bytes>) -> TaikoBlockMetadata {
        TaikoBlockMetadata {
            beneficiary: Address::ZERO,
            gas_limit: 30_000_000,
            timestamp: U256::from(timestamp),
            mix_hash: B256::ZERO,
            extra_data: Bytes::default(),
            tx_list,
        }
    }

    fn create_payload_attrs(
        timestamp: u64,
        tx_list: Option<Bytes>,
        base_fee: u64,
    ) -> TaikoPayloadAttributes {
        TaikoPayloadAttributes {
            payload_attributes: default_eth_payload_attributes(timestamp),
            base_fee_per_gas: U256::from(base_fee),
            block_metadata: create_block_metadata(timestamp, tx_list),
            l1_origin: default_l1_origin(),
            anchor_transaction: None,
        }
    }

    fn etna_attrs() -> TaikoPayloadAttributes {
        let mut attributes = create_payload_attrs(1000, None, 1);
        attributes.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));
        attributes.payload_attributes.slot_number = Some(7);
        attributes.payload_attributes.target_gas_limit = Some(30_000_000);
        // Generation 1, anchor block 258 and a miss bitmap with seats 0 and 127 set.
        attributes.block_metadata.extra_data =
            Bytes::from_static(&hex!("6400000000000100000000010280000000000000000000000000000001"));
        attributes
    }

    #[test]
    fn try_new_for_fork_applies_the_etna_rules() {
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, etna_attrs(), true)
            .expect("an Etna pool build must normalize");
        assert!(attrs.transactions.is_none(), "no list selects a pool build");
        assert_eq!(PayloadAttributes::slot_number(&attrs), Some(7));
        assert_eq!(PayloadAttributes::target_gas_limit(&attrs), Some(30_000_000));
        let mut given = etna_attrs();
        given.block_metadata.tx_list = Some(Bytes::from_static(&[0xc0]));
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, given, true)
            .expect("an Etna given-list build must normalize");
        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));

        // An undecodable given list is an invalid parameter at Etna and an empty block before.
        let undecodable = Bytes::from_static(&[0xc1, 0x05]);
        let mut malformed = etna_attrs();
        malformed.block_metadata.tx_list = Some(undecodable.clone());
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, malformed, true)
            .expect_err("an undecodable Etna txList must be rejected");
        assert!(err.to_string().contains("txList"), "{err}");
        let mut legacy = create_payload_attrs(1000, None, 1);
        legacy.block_metadata.tx_list = Some(undecodable);
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, legacy, false)
            .expect("an undecodable pre-Etna txList still normalizes");
        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));

        let mut withdrawals = etna_attrs();
        withdrawals.payload_attributes.withdrawals = Some(vec![Withdrawal::default()]);
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, withdrawals, true)
            .expect_err("Etna withdrawals must be rejected");
        assert!(err.to_string().contains("withdrawals"), "{err}");

        let mut share = etna_attrs();
        share.block_metadata.extra_data =
            Bytes::from_static(&hex!("6300000000000100000000010280000000000000000000000000000001"));
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, share, true)
            .expect_err("an Etna basefeeSharingPctg other than 100 must be rejected");
        assert!(err.to_string().contains("basefeeSharingPctg"), "{err}");

        let mut short = etna_attrs();
        short.block_metadata.extra_data =
            Bytes::from_static(&[100, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 9]);
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, short, true)
            .expect_err("a 13-byte Etna extraData must be rejected");
        assert!(err.to_string().contains("exactly 29 bytes"), "{err}");
    }

    #[test]
    fn slot_number_and_target_gas_limit_follow_the_fork() {
        for (slot_number, target_gas_limit, field) in [
            (None, Some(30_000_000), "slot_number"),
            (Some(7), None, "target_gas_limit"),
            (Some(7), Some(29_999_999), "target_gas_limit"),
        ] {
            let mut attributes = etna_attrs();
            attributes.payload_attributes.slot_number = slot_number;
            attributes.payload_attributes.target_gas_limit = target_gas_limit;
            let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, attributes, true)
                .expect_err("an Etna job needs a slot and a target equal to its gas limit");
            assert!(err.to_string().contains(field), "{err}");
        }
        // Before Etna neither field is allowed, even with the values an Etna job would carry.
        for (slot_number, target_gas_limit) in [(Some(7), None), (None, Some(30_000_000))] {
            let mut attributes = create_payload_attrs(1000, None, 1);
            attributes.payload_attributes.slot_number = slot_number;
            attributes.payload_attributes.target_gas_limit = target_gas_limit;
            let err = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, attributes)
                .expect_err("a pre-Etna job must not carry Amsterdam attributes");
            assert!(err.to_string().contains("before Etna"), "{err}");
        }
        let attrs =
            TaikoPayloadBuilderAttributes::try_new(B256::ZERO, create_payload_attrs(1000, None, 1))
                .expect("a pre-Etna job without the fields must normalize");
        assert_eq!(PayloadAttributes::slot_number(&attrs), None);
        assert_eq!(PayloadAttributes::target_gas_limit(&attrs), None);
    }

    #[test]
    fn etna_tx_list_rejects_trailing_bytes() {
        let trailing = Bytes::from_static(&[0xc0, 0x80]);
        let mut etna = etna_attrs();
        etna.block_metadata.tx_list = Some(trailing.clone());
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, etna, true)
            .expect_err("Etna requires exactly one complete RLP list");
        assert!(err.to_string().contains("txList"), "{err}");

        let legacy = create_payload_attrs(1000, Some(trailing), 1);
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, legacy, false)
            .expect("the legacy decoder accepts trailing bytes");
        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));
    }

    #[test]
    fn tx_list_rejects_mismatched_typed_transaction_string_lengths() {
        use alloy_consensus::{Signed, TxEip1559};
        use alloy_primitives::Signature;

        let tx: TransactionSigned = Signed::new_unhashed(
            TxEip1559::default(),
            Signature::new(U256::from(1), U256::from(2), false),
        )
        .into();
        let frame_len = tx.length();
        let valid = alloy_rlp::encode(vec![tx; 3]);
        assert_eq!(decode_recovered_transactions(&valid).unwrap().len(), 3);

        // Change only the middle typed transaction's short-string prefix. The outer
        // list and both neighbors remain valid, but no partial list may survive.
        let middle = valid.len() - 2 * frame_len;
        let prefix = valid[middle];
        assert!((0x81..0xb7).contains(&prefix));
        for length in [prefix - 1, prefix + 1] {
            let mut malformed = valid.clone();
            malformed[middle] = length;
            assert_eq!(
                decode_recovered_transactions(&malformed).unwrap_err(),
                alloy_rlp::Error::UnexpectedLength
            );

            let legacy = create_payload_attrs(1000, Some(malformed.clone().into()), 1);
            let attrs = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, legacy).unwrap();
            assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));

            let mut etna = etna_attrs();
            etna.block_metadata.tx_list = Some(malformed.into());
            let err = TaikoPayloadBuilderAttributes::try_new_for_fork(B256::ZERO, etna, true)
                .expect_err("Etna must reject malformed transaction framing");
            assert!(err.to_string().contains("txList"), "{err}");
        }
    }

    #[test]
    fn test_decode_transactions() {
        let empty_decoded = decode_transactions(&Bytes::from_static(&hex!("0xc0")));
        assert_eq!(empty_decoded.unwrap().len(), 0);

        let with_anchor_decoded = decode_transactions(&Bytes::from_static(&hex!(
            "0xf90220b901b302f901af83028c59808083989680830f424094167001000000000000000000000000000001000180b9014448080a450000000000000000000000000000000000000000000000000000000000000028d2c559ea42da728e0d0154b95699eeac543c768755611756ab0d1ce2b0abe95600000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000008000000000000000000000000000000000000000000000000000000000000003200000000000000000000000000000000000000000000000000000000004c4b4000000000000000000000000000000000000000000000000000000000502989660000000000000000000000000000000000000000000000000000000023c3460000000000000000000000000000000000000000000000000000000000000001200000000000000000000000000000000000000000000000000000000000000000c080a079be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798a060ad1bd4369cd9156712860a4aaf49c474fa9290bbbc600069f666de1fd28cbdf868808502540be400830186a0943edb876b8928dd168f3785576a79afa7d07dc7978080830518d5a072ae800154047cf587c08937484082b436a4a0d236bfdf731603dfe5c7580a64a054161df1ea94ec7933b643fd6fbfefbb453350a47dfe4a4ec3cd840c0c5f915c"
        )));
        assert!(!with_anchor_decoded.unwrap().is_empty());
    }

    #[test]
    fn test_taiko_payload_builder_attributes_legacy_mode() {
        let tx_list_bytes = Bytes::from_static(&hex!("c0"));
        let payload_attrs = create_payload_attrs(1000, Some(tx_list_bytes.clone()), 100_000_000);

        let attrs = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect("Should create builder attributes in legacy mode");

        assert!(attrs.transactions.is_some(), "Legacy mode should have transactions");
        assert_eq!(
            attrs.transactions.unwrap().len(),
            0,
            "Empty tx_list should decode to empty vec"
        );
        assert_eq!(attrs.tx_list_hash, keccak256(tx_list_bytes));
    }

    #[test]
    fn malformed_tx_list_yields_an_empty_transaction_list() {
        let payload_attrs = create_payload_attrs(1000, Some(Bytes::from_static(&[1])), 100_000_000);

        let attrs = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect("an undecodable tx list still creates builder attributes");

        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));
        assert_eq!(attrs.tx_list_hash, keccak256([1u8]));
    }

    #[test]
    fn test_taiko_payload_builder_attributes_new_mode() {
        let payload_attrs = create_payload_attrs(1000, None, 100_000_000);

        let attrs = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect("Should create builder attributes in new mode");

        assert!(attrs.transactions.is_none(), "New mode should use mempool selection");
        assert_eq!(attrs.tx_list_hash, B256::ZERO, "tx_list_hash should be zero without tx_list");
    }

    #[test]
    fn v2_payload_id_bytes_remain_stable() {
        // An absent and a zero root give the same pre-Etna ID.
        let mut attributes = create_payload_attrs(1000, None, 100_000_000);
        attributes.payload_attributes.parent_beacon_block_root = None;
        let expected = PayloadId::new([0x02, 0x84, 0xe3, 0x12, 0x99, 0xa2, 0xad, 0x9e]);
        assert_eq!(payload_id_taiko(&B256::ZERO, &attributes, PAYLOAD_ID_VERSION_V2), expected);
        attributes.payload_attributes.parent_beacon_block_root = Some(B256::ZERO);
        assert_eq!(payload_id_taiko(&B256::ZERO, &attributes, PAYLOAD_ID_VERSION_V2), expected);
    }

    fn set_extra_data_byte(attributes: &mut TaikoPayloadAttributes, index: usize, value: u8) {
        let mut extra_data = attributes.block_metadata.extra_data.to_vec();
        extra_data[index] = value;
        attributes.block_metadata.extra_data = extra_data.into();
    }

    #[test]
    fn payload_id_pins_every_preimage_field() {
        // Every hashed field is nonzero, so dropping, reordering, or re-encoding any term changes
        // the pinned ID.
        let parent = B256::repeat_byte(0xaa);
        let mut full = create_payload_attrs(1000, Some(Bytes::from_static(&[0xc1, 0x80])), 1);
        full.payload_attributes.prev_randao = B256::repeat_byte(0x11);
        full.payload_attributes.suggested_fee_recipient = Address::repeat_byte(0x22);
        full.payload_attributes.withdrawals = Some(vec![Withdrawal {
            index: 1,
            validator_index: 2,
            address: Address::repeat_byte(0x44),
            amount: 3,
        }]);
        full.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));
        full.payload_attributes.slot_number = Some(0x0102_0304_0506_0708);
        full.payload_attributes.target_gas_limit = Some(30_000_000);
        // Generation 7, anchor block 9 and a miss bitmap with seats 0 and 127 set.
        full.block_metadata.extra_data = Bytes::from_static(&[
            50, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 9, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0x01,
        ]);
        let id = |attributes: &TaikoPayloadAttributes| {
            reth_payload_primitives::PayloadAttributes::payload_id(attributes, &parent)
        };
        let base = id(&full);
        assert_eq!(base, PayloadId::new([0x02, 0x84, 0xfa, 0x45, 0x08, 0x96, 0x9a, 0x7d]));
        assert_eq!(base, payload_id_taiko(&parent, &full, PAYLOAD_ID_VERSION_V2));
        // Without the Amsterdam attributes the preimage is the pre-Etna one, whose ID is pinned.
        let mut legacy = full.clone();
        legacy.payload_attributes.slot_number = None;
        legacy.payload_attributes.target_gas_limit = None;
        assert_eq!(id(&legacy), PayloadId::new([0x02, 0xdb, 0x1f, 0x7a, 0x59, 0xa4, 0xdd, 0xd2]));

        let mutations: &[fn(&mut TaikoPayloadAttributes)] = &[
            // A zero root is the pre-Etna shape and must not alias an Etna job.
            |a| a.payload_attributes.parent_beacon_block_root = Some(B256::ZERO),
            |a| a.payload_attributes.slot_number = Some(0x0102_0304_0506_0709),
            |a| a.payload_attributes.target_gas_limit = Some(30_000_001),
            // generation is bytes 1..=6, anchorBlockNumber bytes 7..=12 and missBitmap bytes
            // 13..=28, with seat 0 the low bit of byte 28 and seat 127 the high bit of byte 13.
            |a| set_extra_data_byte(a, 6, 8),
            |a| set_extra_data_byte(a, 12, 10),
            |a| set_extra_data_byte(a, 28, 0x00),
            |a| set_extra_data_byte(a, 13, 0x00),
            // An absent list selects from the pool, an empty one is derived input.
            |a| a.block_metadata.tx_list = None,
            |a| a.block_metadata.tx_list = Some(Bytes::new()),
        ];
        let mut ids = std::collections::HashSet::from([base]);
        for mutate in mutations {
            let mut changed = full.clone();
            mutate(&mut changed);
            assert!(ids.insert(id(&changed)), "each change must give a distinct payload id");
        }
    }

    #[test]
    fn try_new_rejects_a_block_metadata_timestamp_mismatch() {
        // Before Etna too, the job must build at the timestamp its fork was chosen from.
        let mut payload_attrs = create_payload_attrs(1000, None, 100_000_000);
        payload_attrs.block_metadata.timestamp = U256::MAX;

        TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect_err("a mismatched or over-wide metadata timestamp must fail closed");
    }

    #[test]
    fn try_new_rejects_non_zero_parent_beacon_block_root() {
        let mut payload_attrs = create_payload_attrs(1000, None, 100_000_000);
        payload_attrs.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));

        let err = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect_err("a non-zero beacon root cannot round-trip and must fail closed");
        assert!(err.to_string().contains("parent_beacon_block_root"));

        // The zero root is the network invariant and keeps round-tripping.
        let mut payload_attrs = create_payload_attrs(1000, None, 100_000_000);
        payload_attrs.payload_attributes.parent_beacon_block_root = Some(B256::ZERO);
        let attrs = TaikoPayloadBuilderAttributes::try_new(B256::ZERO, payload_attrs)
            .expect("a zero beacon root must remain accepted");
        assert_eq!(attrs.parent_beacon_block_root(), Some(B256::ZERO));
    }

    #[test]
    fn payload_id_changes_with_extra_data() {
        let builder = LocalPayloadAttributesBuilder::new(Arc::new(ChainSpec::<Header>::default()));
        let parent_hash = B256::from([1u8; 32]);
        // Create a parent header to pass to the builder
        let parent_header = Header { timestamp: 1_700_000_000, ..Default::default() };
        let parent = SealedHeader::seal_slow(parent_header);
        let mut base_attributes: TaikoPayloadAttributes = builder.build(&parent);
        base_attributes.block_metadata.extra_data = Bytes::from_static(b"extra-a");

        let mut other_attributes = base_attributes.clone();
        other_attributes.block_metadata.extra_data = Bytes::from_static(b"extra-b");

        let first = payload_id_taiko(&parent_hash, &base_attributes, 1);
        let second = payload_id_taiko(&parent_hash, &other_attributes, 1);

        assert_ne!(first, second);
    }
}
