//! Adaptive DA-size limit helpers for transaction selection.

use alloy_consensus::transaction::Recovered;
use alloy_rlp::{encode_list, list_length};
use flate2::{Compression, write::ZlibEncoder};
use reth_ethereum_primitives::TransactionSigned;
use reth_transaction_pool::error::InvalidPoolTransactionError;
use std::io::Write;

use super::{ExecutedTxList, TxSelectionConfig};

/// Tracks the observed ratio between actual and estimated DA sizes.
#[derive(Debug, Clone)]
pub(super) struct DaRatioState {
    /// Max observed actual/estimated ratio in micros.
    max_ratio_micros: u64,
    /// Whether we've sampled at the mid threshold.
    sampled_mid: bool,
    /// Whether we've sampled at the high threshold.
    sampled_high: bool,
}

impl Default for DaRatioState {
    /// Creates a default DA ratio state.
    fn default() -> Self {
        Self { max_ratio_micros: RATIO_SCALE, sampled_mid: false, sampled_high: false }
    }
}

/// Fixed-point scale for ratio tracking.
const RATIO_SCALE: u64 = 1_000_000;
/// Midpoint percentage to sample actual/estimated ratio.
const DA_RATIO_SAMPLE_MID_PCT: u64 = 50;
/// High watermark percentage to sample actual/estimated ratio.
const DA_RATIO_SAMPLE_HIGH_PCT: u64 = 80;

/// Returns true if we should run a full zlib size check for the candidate.
fn should_check_zlib_da_size(config: &TxSelectionConfig, estimated_after: u64) -> bool {
    // Inclusive boundary: trigger once we're within guard bytes of the limit.
    estimated_after.saturating_add(config.da_size_zlib_guard_bytes) >= config.max_da_bytes_per_list
}

/// Returns the threshold for triggering ratio sampling at the given percentage.
fn ratio_threshold(limit: u64, percent: u64) -> u64 {
    ((limit as u128).saturating_mul(percent as u128) / 100) as u64
}

/// Returns true if we should sample the actual ratio at this estimated size.
fn should_sample_ratio(state: &DaRatioState, estimated_after: u64, limit: u64) -> bool {
    (!state.sampled_mid && estimated_after >= ratio_threshold(limit, DA_RATIO_SAMPLE_MID_PCT)) ||
        (!state.sampled_high &&
            estimated_after >= ratio_threshold(limit, DA_RATIO_SAMPLE_HIGH_PCT))
}

/// Updates the max observed ratio and sampling flags.
fn update_ratio_state(state: &mut DaRatioState, estimated_after: u64, actual: u64, limit: u64) {
    if estimated_after > 0 {
        let ratio = (actual as u128)
            .saturating_mul(RATIO_SCALE as u128)
            .saturating_div(estimated_after as u128) as u64;
        state.max_ratio_micros = state.max_ratio_micros.max(ratio);
    }

    if estimated_after >= ratio_threshold(limit, DA_RATIO_SAMPLE_MID_PCT) {
        state.sampled_mid = true;
    }
    if estimated_after >= ratio_threshold(limit, DA_RATIO_SAMPLE_HIGH_PCT) {
        state.sampled_high = true;
    }
}

/// Returns an adjusted estimate based on the max observed ratio.
fn adjusted_estimate(estimated_after: u64, state: &DaRatioState) -> u64 {
    ((estimated_after as u128).saturating_mul(state.max_ratio_micros as u128) / RATIO_SCALE as u128)
        as u64
}

/// Returns the zlib-compressed byte length of `rlp_bytes` using the protocol's compression
/// settings, or `u64::MAX` if compression fails.
fn zlib_compressed_len(rlp_bytes: &[u8]) -> u64 {
    // Same settings as taiko-client-rs.
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder
        .write_all(rlp_bytes)
        .and_then(|()| encoder.finish())
        .map_or(u64::MAX, |data| data.len() as u64)
}

/// Returns the zlib-compressed byte size for the list plus the candidate.
fn zlib_tx_list_size_bytes(list: &ExecutedTxList, candidate: &Recovered<TransactionSigned>) -> u64 {
    let mut txs: Vec<&TransactionSigned> = Vec::with_capacity(list.transactions.len() + 1);
    txs.extend(list.transactions.iter().map(|etx| etx.tx.inner()));
    txs.push(candidate.inner());

    let mut rlp_bytes =
        Vec::with_capacity(list_length::<&TransactionSigned, TransactionSigned>(&txs));
    encode_list::<&TransactionSigned, TransactionSigned>(&txs, &mut rlp_bytes);

    zlib_compressed_len(&rlp_bytes)
}

/// Returns the DA size that exceeded the limit, if any (estimated or actual).
fn exceeds_da_limit(
    list: &ExecutedTxList,
    tx: &Recovered<TransactionSigned>,
    tx_da_estimated: u64,
    state: &mut DaRatioState,
    config: &TxSelectionConfig,
) -> Option<u64> {
    let limit = config.max_da_bytes_per_list;
    let estimated_after = list.total_da_bytes.saturating_add(tx_da_estimated);
    if estimated_after > limit {
        return Some(estimated_after);
    }

    if config.da_size_zlib_guard_bytes == 0 {
        return None;
    }

    let run_zlib = should_check_zlib_da_size(config, estimated_after) ||
        adjusted_estimate(estimated_after, state) > limit ||
        should_sample_ratio(state, estimated_after, limit);
    if run_zlib {
        let actual = zlib_tx_list_size_bytes(list, tx);
        update_ratio_state(state, estimated_after, actual, limit);
        if actual > limit {
            return Some(actual);
        }
    }

    None
}

/// Returns the pool error for the first per-list limit that the list would exceed with the
/// candidate added, if any: gas, then DA size, then transaction bytes.
pub(super) fn exceeds_list_limits(
    list: &ExecutedTxList,
    tx: &Recovered<TransactionSigned>,
    tx_gas_limit: u64,
    tx_da_estimated: u64,
    tx_bytes: u64,
    state: &mut DaRatioState,
    config: &TxSelectionConfig,
) -> Option<InvalidPoolTransactionError> {
    // Checked first because the check also updates the observed DA ratio.
    let exceeds_da = exceeds_da_limit(list, tx, tx_da_estimated, state, config);
    if tx_gas_limit > list.gas.available(config.gas_limit_per_list) {
        return Some(InvalidPoolTransactionError::ExceedsGasLimit(
            tx_gas_limit,
            config.gas_limit_per_list,
        ));
    }
    if let Some(size) = exceeds_da {
        return Some(oversized_error(size, config.max_da_bytes_per_list));
    }
    let bytes_after = list.total_tx_bytes.saturating_add(tx_bytes);
    config
        .max_tx_bytes_per_list
        .filter(|limit| bytes_after > *limit)
        .map(|limit| oversized_error(bytes_after, limit))
}

/// Returns the pool error for a transaction list of `size` bytes over `limit`. It does not mark
/// the transaction as bad.
pub(super) fn oversized_error(size: u64, limit: u64) -> InvalidPoolTransactionError {
    InvalidPoolTransactionError::OversizedData { size: size as usize, limit: limit as usize }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testutil::recovered_tx_with_input, tx_selection::tests::overflow_test_config};
    use alloy_eips::Encodable2718;
    use alloy_primitives::{Address, B256, Bytes};
    use op_alloy_flz::tx_estimated_size_fjord_bytes;

    fn lcg_bytes(len: usize) -> Bytes {
        let mut out = Vec::with_capacity(len);
        let mut x = 0u8;
        for _ in 0..len {
            x = x.wrapping_mul(73).wrapping_add(41);
            out.push(x);
        }
        Bytes::from(out)
    }

    #[test]
    fn zlib_guard_rejects_when_actual_exceeds_limit() {
        let list = ExecutedTxList::default();
        let (recovered, estimated) = (64..=2048)
            .step_by(64)
            .find_map(|len| {
                let tx =
                    recovered_tx_with_input(Address::ZERO, Address::ZERO, 0, 1, lcg_bytes(len));
                let estimated = tx_estimated_size_fjord_bytes(&tx.encoded_2718());
                (zlib_tx_list_size_bytes(&list, &tx) > estimated).then_some((tx, estimated))
            })
            .expect("no tx found where zlib size exceeds estimate");

        let mut state = DaRatioState::default();
        let mut config = TxSelectionConfig {
            max_da_bytes_per_list: estimated,
            da_size_zlib_guard_bytes: 1,
            ..overflow_test_config(1, B256::ZERO)
        };

        assert!(exceeds_da_limit(&list, &recovered, estimated, &mut state, &config).is_some());

        config.da_size_zlib_guard_bytes = 0;
        assert!(exceeds_da_limit(&list, &recovered, estimated, &mut state, &config).is_none());
    }

    #[test]
    fn zlib_guard_threshold_is_inclusive() {
        let config = TxSelectionConfig {
            max_da_bytes_per_list: 1_000,
            da_size_zlib_guard_bytes: 100,
            ..overflow_test_config(1, B256::ZERO)
        };

        assert!(!should_check_zlib_da_size(&config, 899));
        assert!(should_check_zlib_da_size(&config, 900));
    }

    #[test]
    fn adjusted_estimate_tracks_observed_ratio() {
        let mut state = DaRatioState::default();
        assert_eq!(adjusted_estimate(500, &state), 500);

        // Sample ratio 1.5x at 50% occupancy and ensure future adjusted estimates scale.
        update_ratio_state(&mut state, 500, 750, 1_000);
        assert_eq!(adjusted_estimate(400, &state), 600);
    }
}
