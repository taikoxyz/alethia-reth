//! Taiko payload-builder attribute normalization and payload-id derivation.
use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_rlp::Decodable;
use alloy_rpc_types_engine::PayloadId;
use reth_ethereum_primitives::TransactionSigned;
use reth_primitives_traits::{Recovered, SignerRecoverable, transaction::signed::RecoveryError};
use sha2::{Digest, Sha256};
use tracing::debug;

use crate::{etna::check_etna_extra_data_layout, payload::attributes::TaikoPayloadAttributes};

/// Version byte stamped into every Taiko payload identifier, before and after Etna.
pub const PAYLOAD_ID_VERSION_V2: u8 = 2;

/// The parts of a payload job's attributes that need decoding, once the attributes have passed the
/// checks of their fork.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaikoPayloadBuilderAttributes {
    /// The transactions inside the L2 block.
    ///
    /// - `None`: Transactions should be selected from the mempool (new mode).
    /// - `Some(vec)`: Use the provided transaction list (legacy mode). Its signers are not
    ///   recovered here: attribute validation needs none, and the payload builder recovers them.
    pub transactions: Option<Vec<TransactionSigned>>,
    /// Prebuilt anchor transaction for new mode, decoded and recovered.
    pub anchor_transaction: Option<Recovered<TransactionSigned>>,
}

impl TaikoPayloadBuilderAttributes {
    /// Rejects payload attributes that break the rules of the target fork. Every job requires
    /// `blockMetadata.timestamp` to equal the attributes' timestamp. An Etna job requires a
    /// `targetGasLimit` equal to `blockMetadata.gasLimit` and allows no `l1Origin`; an earlier job
    /// requires an `l1Origin` and allows neither that target nor a slot number. Etna slot numbers
    /// are the caller's to check, since only it knows the parent.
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
            if attributes.l1_origin.is_some() {
                return Err(alloy_rlp::Error::Custom("Etna payload must not include l1_origin"));
            }
            if attributes
                .payload_attributes
                .withdrawals
                .as_ref()
                .is_some_and(|withdrawals| !withdrawals.is_empty())
            {
                return Err(alloy_rlp::Error::Custom("Etna payload withdrawals must be empty"));
            }
            if check_etna_extra_data_layout(0, &attributes.block_metadata.extra_data).is_err() {
                return Err(alloy_rlp::Error::Custom(
                    "Etna payload extra_data must be exactly 29 bytes with basefeeSharingPctg 100",
                ));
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
            if attributes.l1_origin.is_none() {
                return Err(alloy_rlp::Error::Custom("l1_origin is required before Etna"));
            }
        }
        Ok(())
    }

    /// Normalizes payload attributes that pass [`Self::validate_for_fork`] for the target fork.
    pub fn try_new_for_fork(
        attributes: &TaikoPayloadAttributes,
        is_etna_active: bool,
    ) -> Result<Self, alloy_rlp::Error> {
        Self::validate_for_fork(attributes, is_etna_active)?;

        let transactions = match &attributes.block_metadata.tx_list {
            None => None,
            // An Etna list must decode: an empty build there is the evidence that lets a
            // forced-inclusion transaction be skipped.
            Some(tx_list) if is_etna_active => {
                Some(alloy_rlp::decode_exact(tx_list).map_err(|_| {
                    alloy_rlp::Error::Custom(
                        "Etna payload txList must be an RLP list of block-body transactions",
                    )
                })?)
            }
            // Before Etna an undecodable list means an empty block.
            Some(tx_list) => Some(Decodable::decode(&mut &tx_list[..]).unwrap_or_else(|e| {
                debug!(
                    target: "payload_builder",
                    "Failed to decode transactions: {e}, bytes: {tx_list:?}, mining empty block",
                );
                Vec::new()
            })),
        };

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

        u64::try_from(attributes.base_fee_per_gas)
            .map_err(|_| alloy_rlp::Error::Custom("invalid attributes.base_fee_per_gas"))?;

        Ok(Self { transactions, anchor_transaction })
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
        hasher.update(alloy_rlp::encode(withdrawals));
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

    let tx_hash = attributes.block_metadata.tx_list.as_deref().map(keccak256).unwrap_or_default();
    hasher.update(tx_hash);
    hasher.update(attributes.block_metadata.extra_data.as_ref());

    let mut out = hasher.finalize();
    out[0] = payload_version;
    PayloadId::new(out[..8].try_into().expect("a SHA-256 digest has 32 bytes"))
}

/// Returns whether `blockMetadata.timestamp` equals the attributes' timestamp, as every job
/// requires.
fn block_metadata_timestamp_matches(attributes: &TaikoPayloadAttributes) -> bool {
    attributes.block_metadata.timestamp == U256::from(attributes.payload_attributes.timestamp)
}

/// Decode an RLP transaction list and recover each signer, dropping any transaction whose signer
/// cannot be recovered.
///
/// A malformed list is an error, so each caller chooses its own fallback.
pub fn decode_recovered_transactions(
    bytes: &[u8],
) -> Result<Vec<Recovered<TransactionSigned>>, alloy_rlp::Error> {
    Vec::<TransactionSigned>::decode(&mut &bytes[..])
        .map(|txs| recover_transactions(txs, TransactionSigned::recover_signer))
}

/// Recovers signers from a decoded transaction list with `recover`, dropping transactions with
/// invalid signatures.
pub fn recover_transactions(
    txs: Vec<TransactionSigned>,
    recover: impl Fn(&TransactionSigned) -> Result<Address, RecoveryError>,
) -> Vec<Recovered<TransactionSigned>> {
    txs.into_iter()
        .filter_map(|tx| match recover(&tx) {
            Ok(signer) => Some(Recovered::new_unchecked(tx, signer)),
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
    use alloy_primitives::{Address, Bytes, U256, hex};
    use alloy_rpc_types_engine::PayloadAttributes as EthPayloadAttributes;
    use alloy_rpc_types_eth::Withdrawal;

    fn create_payload_attrs(
        timestamp: u64,
        tx_list: Option<Bytes>,
        base_fee: u64,
    ) -> TaikoPayloadAttributes {
        TaikoPayloadAttributes {
            payload_attributes: EthPayloadAttributes {
                timestamp,
                withdrawals: Some(vec![]),
                parent_beacon_block_root: Some(B256::ZERO),
                ..Default::default()
            },
            base_fee_per_gas: U256::from(base_fee),
            block_metadata: TaikoBlockMetadata {
                gas_limit: 30_000_000,
                timestamp: U256::from(timestamp),
                tx_list,
                ..Default::default()
            },
            l1_origin: Some(RpcL1Origin {
                block_id: U256::ZERO,
                l2_block_hash: B256::ZERO,
                l1_block_hash: None,
                l1_block_height: None,
                build_payload_args_id: [0; 8],
                is_forced_inclusion: false,
                signature: [0; 65],
            }),
            anchor_transaction: None,
        }
    }

    fn etna_attrs() -> TaikoPayloadAttributes {
        let mut attributes = create_payload_attrs(1000, None, 1);
        attributes.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));
        attributes.payload_attributes.slot_number = Some(7);
        attributes.payload_attributes.target_gas_limit = Some(30_000_000);
        attributes.l1_origin = None;
        // Generation 1, anchor block 258 and a miss bitmap with seats 0 and 127 set.
        attributes.block_metadata.extra_data =
            Bytes::from_static(&hex!("6400000000000100000000010280000000000000000000000000000001"));
        attributes
    }

    #[test]
    fn try_new_for_fork_applies_the_etna_rules() {
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(&etna_attrs(), true)
            .expect("an Etna pool build must normalize");
        assert!(attrs.transactions.is_none(), "no list selects a pool build");
        let mut given = etna_attrs();
        given.block_metadata.tx_list = Some(Bytes::from_static(&[0xc0]));
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(&given, true)
            .expect("an Etna given-list build must normalize");
        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));

        // An undecodable given list is an invalid parameter at Etna and an empty block before.
        let undecodable = Bytes::from_static(&[0xc1, 0x05]);
        let mut malformed = etna_attrs();
        malformed.block_metadata.tx_list = Some(undecodable.clone());
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&malformed, true)
            .expect_err("an undecodable Etna txList must be rejected");
        assert!(err.to_string().contains("txList"), "{err}");
        let mut legacy = create_payload_attrs(1000, None, 1);
        legacy.block_metadata.tx_list = Some(undecodable);
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(&legacy, false)
            .expect("an undecodable pre-Etna txList still normalizes");
        assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));

        let mut withdrawals = etna_attrs();
        withdrawals.payload_attributes.withdrawals = Some(vec![Withdrawal::default()]);
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&withdrawals, true)
            .expect_err("Etna withdrawals must be rejected");
        assert!(err.to_string().contains("withdrawals"), "{err}");

        let mut share = etna_attrs();
        share.block_metadata.extra_data =
            Bytes::from_static(&hex!("6300000000000100000000010280000000000000000000000000000001"));
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&share, true)
            .expect_err("an Etna basefeeSharingPctg other than 100 must be rejected");
        assert!(err.to_string().contains("basefeeSharingPctg"), "{err}");

        let mut short = etna_attrs();
        short.block_metadata.extra_data =
            Bytes::from_static(&[100, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 9]);
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&short, true)
            .expect_err("a 13-byte Etna extraData must be rejected");
        assert!(err.to_string().contains("exactly 29 bytes"), "{err}");
    }

    #[test]
    fn l1_origin_follows_the_fork() {
        let legacy = create_payload_attrs(1000, None, 1);
        let mut with_origin = etna_attrs();
        with_origin.l1_origin = legacy.l1_origin.clone();
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&with_origin, true)
            .expect_err("an Etna job must not carry an L1 origin");
        assert!(err.to_string().contains("must not include l1_origin"), "{err}");

        let mut without_origin = legacy;
        without_origin.l1_origin = None;
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&without_origin, false)
            .expect_err("a pre-Etna job needs an L1 origin");
        assert!(err.to_string().contains("l1_origin is required"), "{err}");
    }

    #[test]
    fn slot_number_and_target_gas_limit_follow_the_fork() {
        for target_gas_limit in [None, Some(29_999_999)] {
            let mut attributes = etna_attrs();
            attributes.payload_attributes.target_gas_limit = target_gas_limit;
            let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&attributes, true)
                .expect_err("an Etna job needs a target equal to its gas limit");
            assert!(err.to_string().contains("target_gas_limit"), "{err}");
        }
        // Before Etna neither field is allowed, even with the values an Etna job would carry.
        for (slot_number, target_gas_limit) in [(Some(7), None), (None, Some(30_000_000))] {
            let mut attributes = create_payload_attrs(1000, None, 1);
            attributes.payload_attributes.slot_number = slot_number;
            attributes.payload_attributes.target_gas_limit = target_gas_limit;
            let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&attributes, false)
                .expect_err("a pre-Etna job must not carry Amsterdam attributes");
            assert!(err.to_string().contains("before Etna"), "{err}");
        }
    }

    #[test]
    fn etna_tx_list_rejects_trailing_bytes() {
        let trailing = Bytes::from_static(&[0xc0, 0x80]);
        let mut etna = etna_attrs();
        etna.block_metadata.tx_list = Some(trailing.clone());
        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&etna, true)
            .expect_err("Etna requires exactly one complete RLP list");
        assert!(err.to_string().contains("txList"), "{err}");

        let legacy = create_payload_attrs(1000, Some(trailing), 1);
        let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(&legacy, false)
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
        let frame_len = alloy_rlp::Encodable::length(&tx);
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

            let legacy = create_payload_attrs(1000, Some(malformed.into()), 1);
            let attrs = TaikoPayloadBuilderAttributes::try_new_for_fork(&legacy, false).unwrap();
            assert_eq!(attrs.transactions.as_deref(), Some([].as_slice()));
        }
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
        assert_eq!(id(&full), PayloadId::new([0x02, 0x84, 0xfa, 0x45, 0x08, 0x96, 0x9a, 0x7d]));
        // Without the Amsterdam attributes the preimage is the pre-Etna one, whose ID is pinned.
        let mut legacy = full.clone();
        legacy.payload_attributes.slot_number = None;
        legacy.payload_attributes.target_gas_limit = None;
        assert_eq!(id(&legacy), PayloadId::new([0x02, 0xdb, 0x1f, 0x7a, 0x59, 0xa4, 0xdd, 0xd2]));

        // An absent list selects from the pool, an empty one is derived input.
        full.block_metadata.tx_list = None;
        let pool_build = id(&full);
        full.block_metadata.tx_list = Some(Bytes::new());
        assert_ne!(pool_build, id(&full));
    }

    #[test]
    fn try_new_rejects_a_block_metadata_timestamp_mismatch() {
        // Before Etna too, the job must build at the timestamp its fork was chosen from.
        let mut payload_attrs = create_payload_attrs(1000, None, 100_000_000);
        payload_attrs.block_metadata.timestamp = U256::MAX;

        TaikoPayloadBuilderAttributes::try_new_for_fork(&payload_attrs, false)
            .expect_err("a mismatched or over-wide metadata timestamp must fail closed");
    }

    #[test]
    fn try_new_rejects_non_zero_parent_beacon_block_root() {
        let mut payload_attrs = create_payload_attrs(1000, None, 100_000_000);
        payload_attrs.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));

        let err = TaikoPayloadBuilderAttributes::try_new_for_fork(&payload_attrs, false)
            .expect_err("a non-zero beacon root cannot round-trip and must fail closed");
        assert!(err.to_string().contains("parent_beacon_block_root"));
    }
}
