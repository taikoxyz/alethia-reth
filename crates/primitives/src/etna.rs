//! Invariants introduced by the opt-in Etna hardfork.

use crate::extra_data::{ETNA_BASEFEE_SHARING_PCTG, ETNA_EXTRA_DATA_LEN};
use alloy_consensus::Header;
use alloy_primitives::{Address, B256, address};
use alloy_rlp::{Encodable, length_of_length};
use core::fmt;
use reth_ethereum_primitives::TransactionSigned;

/// Consensus bound on an Etna executionBlock's length in bytes, so every block fits in one blob.
pub const ETNA_MAX_BLOCK_BYTES: u64 = 124_000;

/// JSON-RPC error code of an Etna `engine_forkchoiceUpdatedV3` whose build failed on a parent with
/// pruned state. Unlike reth's `-32603` for every other build failure, it is definitive.
pub const ENGINE_CANNOT_BUILD_ON_PARENT_CODE: i32 = -38_100;

/// JSON-RPC error message paired with [`ENGINE_CANNOT_BUILD_ON_PARENT_CODE`].
pub const ENGINE_CANNOT_BUILD_ON_PARENT_MESSAGE: &str = "cannot build on parent";

/// Selector of `onBlockStart(uint48,uint128)`, which the execution layer calls on `EtnaStaking` at
/// the start of every non-genesis Etna block.
pub const ETNA_BLOCK_START_SELECTOR: [u8; 4] = [0xea, 0x98, 0x75, 0x92];

/// Length in bytes of the block-start call's calldata: the selector and two 32-byte ABI words.
pub const ETNA_BLOCK_START_CALLDATA_LEN: usize = 68;

/// Gas the block-start call's frame gets, exactly: no intrinsic gas is charged and no transaction
/// gas cap applies.
pub const ETNA_BLOCK_START_CALL_GAS: u64 = 30_000_000;

/// Caller of the block-start call, the system address the EIP-4788 and EIP-2935 writes also use.
pub const ETNA_SYSTEM_CALLER: Address = address!("0xfffffffffffffffffffffffffffffffffffffffe");

/// Error returned when an activated non-genesis block omits its beacon root commitment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingEtnaBeaconRoot {
    /// Height of the block whose beacon root is absent or zero.
    pub block_number: u64,
}

impl fmt::Display for MissingEtnaBeaconRoot {
    /// Describes the violated per-block beacon root requirement.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Etna block {} requires a non-zero parent beacon block root", self.block_number)
    }
}

impl core::error::Error for MissingEtnaBeaconRoot {}

/// Requires a non-zero parent beacon block root after Etna, except for the genesis block.
pub fn validate_etna_root(
    is_etna_active: bool,
    block_number: u64,
    root: Option<B256>,
) -> Result<(), MissingEtnaBeaconRoot> {
    if is_etna_active && block_number != 0 && root.is_none_or(|root| root.is_zero()) {
        return Err(MissingEtnaBeaconRoot { block_number });
    }
    Ok(())
}

/// Error returned when an activated non-genesis block breaks the Etna extra data layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidEtnaExtraData {
    /// The extra data is not 29 bytes long.
    Length {
        /// Height of the block whose extra data has the wrong length.
        block_number: u64,
        /// Actual extra data length in bytes.
        len: usize,
    },
    /// Byte 0, the base-fee sharing percentage, is not [`ETNA_BASEFEE_SHARING_PCTG`].
    BasefeeSharingPctg {
        /// Height of the block whose base-fee sharing percentage is wrong.
        block_number: u64,
        /// Base-fee sharing percentage the block carries.
        pctg: u8,
    },
}

impl fmt::Display for InvalidEtnaExtraData {
    /// Describes the required Etna layout and the observed violation.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Length { block_number, len } => write!(
                f,
                "Etna block {block_number} requires {ETNA_EXTRA_DATA_LEN}-byte extraData \
                 [basefeeSharingPctg | generation | anchorBlockNumber | missBitmap], \
                 got {len} bytes"
            ),
            Self::BasefeeSharingPctg { block_number, pctg } => write!(
                f,
                "Etna block {block_number} requires extraData basefeeSharingPctg \
                 {ETNA_BASEFEE_SHARING_PCTG}, got {pctg}"
            ),
        }
    }
}

impl core::error::Error for InvalidEtnaExtraData {}

/// Requires the 29-byte Etna extra data layout `[basefeeSharingPctg | generation |
/// anchorBlockNumber | missBitmap]` after Etna, except for the genesis block.
pub fn validate_etna_extra_data(
    is_etna_active: bool,
    block_number: u64,
    extra_data: &[u8],
) -> Result<(), InvalidEtnaExtraData> {
    if !is_etna_active || block_number == 0 {
        return Ok(());
    }
    check_etna_extra_data_layout(block_number, extra_data)
}

/// Checks the length and byte 0; `block_number` only labels the error.
fn check_etna_extra_data_layout(
    block_number: u64,
    extra_data: &[u8],
) -> Result<(), InvalidEtnaExtraData> {
    if extra_data.len() != ETNA_EXTRA_DATA_LEN {
        return Err(InvalidEtnaExtraData::Length { block_number, len: extra_data.len() });
    }
    let pctg = extra_data[0];
    if pctg != ETNA_BASEFEE_SHARING_PCTG {
        return Err(InvalidEtnaExtraData::BasefeeSharingPctg { block_number, pctg });
    }
    Ok(())
}

/// Returns the calldata of a block's `onBlockStart(uint48 generation, uint128 missBitmap)` call:
/// [`ETNA_BLOCK_START_SELECTOR`], then `generation` (`extraData` bytes 1..7) and `missBitmap`
/// (bytes 13..29), each as one 32-byte big-endian ABI word. Returns `None` unless `extra_data`
/// passes the header layout check; the field values are not checked.
pub fn etna_block_start_calldata(extra_data: &[u8]) -> Option<[u8; ETNA_BLOCK_START_CALLDATA_LEN]> {
    check_etna_extra_data_layout(0, extra_data).ok()?;
    let mut calldata = [0u8; ETNA_BLOCK_START_CALLDATA_LEN];
    calldata[..4].copy_from_slice(&ETNA_BLOCK_START_SELECTOR);
    calldata[30..36].copy_from_slice(&extra_data[1..7]);
    calldata[52..].copy_from_slice(&extra_data[13..]);
    Some(calldata)
}

/// Returns the executionBlock length, `rlp([header, [tx…]])`, for transactions whose summed
/// [`etna_tx_length`] is `txs_payload_len`, or `None` when it overflows `usize`.
const fn checked_execution_block_len(
    header_rlp_len: usize,
    txs_payload_len: usize,
) -> Option<usize> {
    let Some(txs_rlp_len) = txs_payload_len.checked_add(length_of_length(txs_payload_len)) else {
        return None;
    };
    let Some(block_payload_len) = header_rlp_len.checked_add(txs_rlp_len) else {
        return None;
    };
    block_payload_len.checked_add(length_of_length(block_payload_len))
}

/// Returns [`checked_execution_block_len`], saturating at `usize::MAX`.
const fn execution_block_len(header_rlp_len: usize, txs_payload_len: usize) -> usize {
    match checked_execution_block_len(header_rlp_len, txs_payload_len) {
        Some(len) => len,
        None => usize::MAX,
    }
}

/// Returns the largest transaction list payload length whose executionBlock still fits in
/// `max_block_bytes` (one more byte does not), or `None` when even an empty list does not fit.
pub fn max_txs_payload_len(header_rlp_len: usize, max_block_bytes: u64) -> Option<u64> {
    let limit = usize::try_from(max_block_bytes).unwrap_or(usize::MAX);
    let fits = |txs_payload_len: usize| {
        checked_execution_block_len(header_rlp_len, txs_payload_len).is_some_and(|len| len <= limit)
    };
    // No payload above `limit - header - 2` fits, since each list header takes a byte. That start
    // overshoots by a few length bytes at most, so the loop runs a handful of times.
    let mut txs_payload_len = limit.saturating_sub(header_rlp_len).saturating_sub(2);
    while !fits(txs_payload_len) {
        txs_payload_len = txs_payload_len.checked_sub(1)?;
    }
    u64::try_from(txs_payload_len).ok()
}

/// Returns the bytes `tx` adds to an Etna executionBlock's transaction list: an RLP byte string
/// holding its EIP-2718 encoding, whatever its type. A legacy transaction therefore also counts the
/// string header that the block-body form leaves out.
pub fn etna_tx_length(tx: &TransactionSigned) -> usize {
    etna_tx_length_of_encoding(tx.eip2718_encoded_length())
}

/// Returns [`etna_tx_length`] for a transaction whose EIP-2718 encoding is `eip2718_len` bytes
/// long.
pub fn etna_tx_length_of_encoding(eip2718_len: usize) -> usize {
    alloy_rlp::Header { list: false, payload_length: eip2718_len }.length_with_payload()
}

/// Returns the exact length of the executionBlock `rlp([header, [tx…]])` for `header` and
/// `transactions`, each transaction measured by [`etna_tx_length`].
pub fn execution_block_length(header: &Header, transactions: &[TransactionSigned]) -> usize {
    execution_block_len(header.length(), transactions.iter().map(etna_tx_length).sum())
}

#[cfg(test)]
mod tests {
    use super::{
        ETNA_BLOCK_START_SELECTOR, ETNA_MAX_BLOCK_BYTES, InvalidEtnaExtraData,
        checked_execution_block_len, etna_block_start_calldata, etna_tx_length,
        execution_block_len, execution_block_length, max_txs_payload_len, validate_etna_extra_data,
        validate_etna_root,
    };
    use alloy_consensus::{Header, Signed, TxEip1559, TxLegacy};
    use alloy_primitives::{Address, B256, Bytes, Signature, TxKind, U256, hex, keccak256};
    use alloy_rlp::Encodable;
    use reth_ethereum_primitives::TransactionSigned;
    use reth_primitives_traits::SignedTransaction;

    fn assert_tight_inverse(header_rlp_len: usize, max_block_bytes: u64) {
        let fits = |txs_payload_len: usize| {
            checked_execution_block_len(header_rlp_len, txs_payload_len)
                .is_some_and(|len| len as u64 <= max_block_bytes)
        };
        match max_txs_payload_len(header_rlp_len, max_block_bytes) {
            Some(txs_payload_len) => {
                let txs_payload_len =
                    usize::try_from(txs_payload_len).expect("payload length fits usize");
                assert!(
                    fits(txs_payload_len),
                    "h={header_rlp_len} limit={max_block_bytes}: {txs_payload_len} must fit"
                );
                assert!(
                    !fits(txs_payload_len + 1),
                    "h={header_rlp_len} limit={max_block_bytes}: {} must not fit",
                    txs_payload_len + 1
                );
            }
            None => assert!(
                !fits(0),
                "h={header_rlp_len} limit={max_block_bytes}: an empty list fits, None is wrong"
            ),
        }
    }

    #[test]
    fn execution_block_len_crosses_list_header_thresholds() {
        assert_eq!(execution_block_len(600, 0), 604);
        assert_eq!(execution_block_len(600, 55), 659);
        assert_eq!(execution_block_len(600, 56), 661);
        assert_eq!(execution_block_len(600, 255), 860);
        assert_eq!(execution_block_len(600, 256), 862);
        assert_eq!(execution_block_len(600, 65_535), 66_142);
        assert_eq!(execution_block_len(600, 65_536), 66_144);
    }

    #[test]
    fn max_txs_payload_len_is_tight_at_every_list_header_threshold() {
        // Payload lengths at which an RLP list prefix gains a length byte.
        let thresholds = [56usize, 256, 65_536, 16_777_216];
        for header_rlp_len in [0usize, 1, 54, 55, 56, 255, 256, 600, 65_535, 65_536] {
            for threshold in thresholds {
                // Probe the outer list prefix (`threshold`) and the transaction list prefix
                // (`threshold + header_rlp_len`).
                for anchor in [threshold, threshold + header_rlp_len] {
                    for limit in anchor.saturating_sub(12)..=anchor + 12 {
                        assert_tight_inverse(header_rlp_len, limit as u64);
                    }
                }
            }
        }
        for limit in [0, 1, 2, ETNA_MAX_BLOCK_BYTES, u64::MAX] {
            assert_tight_inverse(600, limit);
        }
        assert!(max_txs_payload_len(600, u64::MAX).is_some());
    }

    fn sample_header() -> Header {
        Header {
            beneficiary: Address::with_last_byte(0x11),
            number: 7,
            gas_limit: 45_000_000,
            gas_used: 21_000,
            timestamp: 1_700_000_000,
            extra_data: Bytes::from(vec![0xab; 29]),
            base_fee_per_gas: Some(10_000_000),
            withdrawals_root: Some(B256::with_last_byte(1)),
            blob_gas_used: Some(0),
            excess_blob_gas: Some(0),
            parent_beacon_block_root: Some(B256::with_last_byte(2)),
            ..Default::default()
        }
    }

    fn sample_txs() -> (TransactionSigned, TransactionSigned) {
        let signature = Signature::new(U256::from(1), U256::from(2), false);
        let legacy = Signed::new_unhashed(
            TxLegacy {
                chain_id: Some(167_001),
                nonce: 3,
                gas_price: 1_000_000_000,
                gas_limit: 100_000,
                to: TxKind::Call(Address::with_last_byte(0x22)),
                value: U256::from(5),
                input: Bytes::from(vec![0x01; 100]),
            },
            signature,
        )
        .into();
        let dynamic_fee = Signed::new_unhashed(
            TxEip1559 {
                chain_id: 167_001,
                nonce: 4,
                gas_limit: 200_000,
                max_fee_per_gas: 2_000_000_000,
                max_priority_fee_per_gas: 1_000_000,
                to: TxKind::Call(Address::with_last_byte(0x33)),
                value: U256::ZERO,
                access_list: Default::default(),
                input: Bytes::from(vec![0x02; 300]),
            },
            signature,
        )
        .into();
        (legacy, dynamic_fee)
    }

    fn eip2718<T: SignedTransaction>(tx: &T) -> Bytes {
        tx.encoded_2718().into()
    }

    /// Returns `rlp([header, [tx…]])` with the transactions in block-body form: a legacy
    /// transaction as its bare RLP list, a typed one as a byte string of its EIP-2718 bytes.
    fn block_body_form(header: &Header, txs: &[TransactionSigned]) -> Vec<u8> {
        let mut payload = Vec::new();
        header.encode(&mut payload);
        alloy_rlp::encode_list::<_, TransactionSigned>(txs, &mut payload);
        let mut encoded = Vec::new();
        alloy_rlp::Header { list: true, payload_length: payload.len() }.encode(&mut encoded);
        encoded.extend_from_slice(&payload);
        encoded
    }

    #[test]
    fn execution_block_length_matches_the_consensus_envelope_encoding() {
        let header = sample_header();
        let (legacy, dynamic_fee) = sample_txs();
        let legacy_string_header =
            alloy_rlp::Header { list: false, payload_length: legacy.eip2718_encoded_length() }
                .length();

        for (txs, legacy_count) in [
            (vec![], 0),
            (vec![legacy.clone()], 1),
            (vec![dynamic_fee.clone()], 0),
            (vec![legacy.clone(), dynamic_fee.clone(), legacy.clone()], 2),
        ] {
            // The consensus envelope's form: every transaction a byte string of its EIP-2718 bytes.
            let raw: Vec<Bytes> = txs.iter().map(eip2718).collect();
            let mut payload = Vec::new();
            header.encode(&mut payload);
            raw.encode(&mut payload);
            let mut encoded = Vec::new();
            alloy_rlp::Header { list: true, payload_length: payload.len() }.encode(&mut encoded);
            encoded.extend_from_slice(&payload);

            assert_eq!(execution_block_length(&header, &txs), encoded.len());
            assert_eq!(
                execution_block_len(header.length(), txs.iter().map(etna_tx_length).sum()),
                encoded.len()
            );

            // Block-body form leaves out each legacy transaction's string header; no list header
            // changes size between the two forms at these lengths.
            assert_eq!(
                encoded.len() - block_body_form(&header, &txs).len(),
                legacy_count * legacy_string_header
            );
        }
    }

    #[test]
    fn root_requirement_applies_only_to_non_genesis_etna_blocks() {
        assert!(validate_etna_root(false, 1, None).is_ok());
        assert!(validate_etna_root(true, 0, Some(B256::ZERO)).is_ok());
        assert!(validate_etna_root(true, 1, None).is_err());
        assert!(validate_etna_root(true, 1, Some(B256::ZERO)).is_err());
        assert!(validate_etna_root(true, 1, Some(B256::with_last_byte(1))).is_ok());
    }

    #[test]
    fn extra_data_requirement_applies_only_to_non_genesis_etna_blocks() {
        assert!(validate_etna_extra_data(false, 1, &[0; 7]).is_ok());
        assert!(validate_etna_extra_data(true, 0, &[]).is_ok());
        let mut extra_data = [0; 29];
        extra_data[0] = 100;
        assert!(validate_etna_extra_data(true, 1, &extra_data).is_ok());
        for len in [0, 7, 12, 13, 14, 28, 30, 32] {
            assert_eq!(
                validate_etna_extra_data(true, 1, &vec![100; len]),
                Err(InvalidEtnaExtraData::Length { block_number: 1, len })
            );
        }
        assert_eq!(
            InvalidEtnaExtraData::Length { block_number: 1, len: 13 }.to_string(),
            "Etna block 1 requires 29-byte extraData \
             [basefeeSharingPctg | generation | anchorBlockNumber | missBitmap], got 13 bytes"
        );
        for pctg in [0, 99, 101, 255] {
            extra_data[0] = pctg;
            assert_eq!(
                validate_etna_extra_data(true, 1, &extra_data),
                Err(InvalidEtnaExtraData::BasefeeSharingPctg { block_number: 1, pctg })
            );
        }
    }

    #[test]
    fn block_start_calldata_is_the_abi_encoding_of_generation_and_miss_bitmap() {
        // `cast calldata "onBlockStart(uint48,uint128)" 1 5`.
        let extra_data = hex!(
            "64" "000000000001" "000000000000" "00000000000000000000000000000005"
        );
        let calldata = etna_block_start_calldata(&extra_data).unwrap();
        assert_eq!(
            calldata,
            hex!(
                "ea987592"
                "0000000000000000000000000000000000000000000000000000000000000001"
                "0000000000000000000000000000000000000000000000000000000000000005"
            )
        );
        assert_eq!(calldata.len(), 68);
        assert_eq!(ETNA_BLOCK_START_SELECTOR, keccak256("onBlockStart(uint48,uint128)")[..4]);
        // No byte reordering of the bitmap: byte 28 (seats 0 and 2) is the last calldata byte.
        assert_eq!(calldata[67], 0x05);

        // The generation word comes first, then the missBitmap word, each with zero high bits.
        let widest = hex!(
            "64" "ffffffffffff" "000000000007" "ffffffffffffffffffffffffffffffff"
        );
        let calldata = etna_block_start_calldata(&widest).unwrap();
        assert!(calldata[4..30].iter().all(|byte| *byte == 0));
        assert!(calldata[30..36].iter().all(|byte| *byte == 0xff));
        assert!(calldata[36..52].iter().all(|byte| *byte == 0));
        assert!(calldata[52..68].iter().all(|byte| *byte == 0xff));

        // Seat 127, the high bit of byte 13, is the high bit of the bitmap word's first byte.
        let mut seat_127 = [0u8; 29];
        seat_127[0] = 100;
        seat_127[13] = 0x80;
        let calldata = etna_block_start_calldata(&seat_127).unwrap();
        assert_eq!(calldata[52], 0x80);
        assert!(calldata[53..].iter().all(|byte| *byte == 0));

        // The anchor number (bytes 7..13) is not an argument of the call.
        let mut other_anchor = extra_data;
        other_anchor[7..13].copy_from_slice(&[0xff; 6]);
        assert_eq!(
            etna_block_start_calldata(&other_anchor),
            etna_block_start_calldata(&extra_data)
        );

        // Only the layout header validation accepts gives calldata.
        for len in [28, 30] {
            assert_eq!(etna_block_start_calldata(&vec![100; len]), None, "{len} bytes");
        }
        let mut wrong_pctg = extra_data;
        wrong_pctg[0] = 99;
        assert_eq!(etna_block_start_calldata(&wrong_pctg), None);
    }

    /// `docs/engine-api-etna.md` is the drivers' copy of these constants.
    #[test]
    fn driver_guide_states_the_code_constants() {
        use super::{
            ENGINE_CANNOT_BUILD_ON_PARENT_CODE, ENGINE_CANNOT_BUILD_ON_PARENT_MESSAGE,
            ETNA_BLOCK_START_CALL_GAS, ETNA_BLOCK_START_CALLDATA_LEN, ETNA_SYSTEM_CALLER,
        };
        use crate::{
            addresses::etna_staking_address,
            extra_data::{ETNA_BASEFEE_SHARING_PCTG, ETNA_EXTRA_DATA_LEN},
        };
        let guide = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/engine-api-etna.md"
        ))
        .unwrap();
        let grouped = |n: u64| {
            let digits = n.to_string();
            let mut out = String::new();
            for (i, c) in digits.chars().enumerate() {
                if i > 0 && (digits.len() - i) % 3 == 0 {
                    out.push(',');
                }
                out.push(c);
            }
            out
        };
        let lowercase = |address: Address| format!("`{}`", address.to_string().to_lowercase());
        let expected = std::collections::BTreeMap::from([
            ("Block byte limit", format!("{} bytes", grouped(ETNA_MAX_BLOCK_BYTES))),
            ("Extra data length", format!("{ETNA_EXTRA_DATA_LEN} bytes")),
            ("Extra data byte 0 (base-fee sharing)", ETNA_BASEFEE_SHARING_PCTG.to_string()),
            ("Block-start caller", lowercase(ETNA_SYSTEM_CALLER)),
            ("Block-start selector", format!("`0x{}`", hex::encode(ETNA_BLOCK_START_SELECTOR))),
            ("Block-start calldata length", format!("{ETNA_BLOCK_START_CALLDATA_LEN} bytes")),
            ("Block-start frame gas", format!("{} gas", grouped(ETNA_BLOCK_START_CALL_GAS))),
            (
                "Staking proxy for canonical devnet (167001)",
                lowercase(etna_staking_address(167_001).unwrap()),
            ),
            ("Parent state pruned error code", format!("`{ENGINE_CANNOT_BUILD_ON_PARENT_CODE}`")),
            (
                "Parent state pruned error message",
                format!("`{ENGINE_CANNOT_BUILD_ON_PARENT_MESSAGE}`"),
            ),
        ]);
        let visible = without_html_comments(&guide);
        assert_eq!(wire_constant_rows(&visible), expected);
    }

    fn without_html_comments(mut markdown: &str) -> String {
        let mut visible = String::new();
        while let Some((text, comment)) = markdown.split_once("<!--") {
            visible.push_str(text);
            markdown = comment.split_once("-->").map_or("", |(_, rest)| rest);
        }
        visible.push_str(markdown);
        visible
    }

    fn wire_constant_rows(guide: &str) -> std::collections::BTreeMap<&str, String> {
        let mut lines = guide.lines().map(str::trim_end);
        let mut fence = None;
        let found = lines.any(|line| {
            let start = line.trim_start_matches(' ');
            if line.len() - start.len() > 3 {
                return false;
            }
            if let Some(marker @ (b'`' | b'~')) = start.bytes().next() {
                let width = start.bytes().take_while(|&byte| byte == marker).count();
                match fence {
                    Some((opening, min_width))
                        if marker == opening && width >= min_width && start[width..].is_empty() =>
                    {
                        fence = None;
                    }
                    None if width >= 3 => fence = Some((marker, width)),
                    _ => {}
                }
            }
            fence.is_none() && start == "## Etna wire constants"
        });
        assert!(found, "missing wire constants section");

        let mut rows = lines.skip_while(|line| line.is_empty());
        assert_eq!(rows.next().map(table_cells), Some(("Constant", "Value")));
        let (name_rule, value_rule) = table_cells(rows.next().expect("missing table delimiter"));
        for rule in [name_rule, value_rule] {
            let hyphens = rule.trim_matches(':');
            assert!(
                !hyphens.is_empty() && hyphens.bytes().all(|byte| byte == b'-'),
                "invalid table delimiter: {rule:?}"
            );
        }

        let mut constants = std::collections::BTreeMap::new();
        for row in rows.take_while(|line| line.starts_with('|')) {
            let (name, value) = table_cells(row);
            assert!(constants.insert(name, value.to_owned()).is_none(), "duplicate {name}");
        }
        constants
    }

    fn table_cells(row: &str) -> (&str, &str) {
        let cells = row.strip_prefix('|').and_then(|row| row.strip_suffix('|'));
        let (name, value) = cells.and_then(|row| row.split_once('|')).expect("expected two cells");
        assert!(!value.contains('|'), "expected two cells: {row:?}");
        (name.trim(), value.trim())
    }
}
