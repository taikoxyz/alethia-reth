//! Helpers for decoding Taiko-specific block `extraData` fields.

/// Exact length of the Shasta extra data layout: `[basefeeSharingPctg | proposalId(6)]`.
/// Shasta and Unzen header validation rejects any other length.
pub const SHASTA_EXTRA_DATA_LEN: usize = 7;

/// Exact length of the non-genesis Etna extra data layout:
/// `[basefeeSharingPctg | generation(6) | anchorBlockNumber(6) | missBitmap(16)]`, with
/// `generation` and `anchorBlockNumber` `uint48` and `missBitmap` `uint128`, all big-endian.
/// The execution layer validates only the length and byte 0. It copies `generation` and
/// `missBitmap` to build the block-start call's calldata
/// ([`crate::etna::etna_block_start_calldata`]) but does not validate them; derivation and provers
/// check every field after byte 0.
pub const ETNA_EXTRA_DATA_LEN: usize = 29;

/// Base-fee sharing percentage every non-genesis Etna block carries in `extraData[0]`, fixed by
/// the Etna header rules: the beneficiary receives all base fees and the treasury none.
pub const ETNA_BASEFEE_SHARING_PCTG: u8 = 100;

/// Returns the base fee sharing percentage encoded in Shasta extra data.
pub fn decode_shasta_basefee_sharing_pctg(extra: &[u8]) -> u8 {
    extra.first().copied().unwrap_or_default()
}

/// Returns the proposal ID encoded in Shasta extra data (bytes 1..6, big-endian).
pub fn decode_shasta_proposal_id(extra: &[u8]) -> Option<u64> {
    if extra.len() < SHASTA_EXTRA_DATA_LEN {
        return None;
    }

    let mut buf = [0u8; 8];
    buf[2..].copy_from_slice(&extra[1..7]);
    Some(u64::from_be_bytes(buf))
}
