//! EIP-4396 base-fee calculation helpers for Taiko networks.
use std::cmp::min;

use reth_primitives_traits::BlockHeader;

/// The initial base fee for the Shasta fork, which is set to 0.025 Gwei.
pub const SHASTA_INITIAL_BASE_FEE: u64 = 25_000_000;

/// Divisor of the base-fee change: a gas delta of one full base target moves the fee by 1/8.
pub const BASE_FEE_MAX_CHANGE_DENOMINATOR: u128 = 8;
/// Maximum gas-target percentage used by the adjusted target formula.
pub const MAX_GAS_TARGET_PERCENT: u64 = 95;
/// Elasticity multiplier used to derive base gas target from gas limit.
pub const ELASTICITY_MULTIPLIER: u64 = 2;
/// EIP-4396 block-time target of Shasta and Unzen blocks, in seconds.
pub const SHASTA_BLOCK_TIME_TARGET: u64 = 2;
/// EIP-4396 block-time target of Etna blocks, in seconds (SPEC ENC-A-10a).
pub const ETNA_BLOCK_TIME_TARGET: u64 = 4;

/// The minimum base fee (inclusive) after the Shasta fork.
pub const MIN_BASE_FEE: u64 = 5_000_000; // 0.005 Gwei
/// The minimum base fee (inclusive) on mainnet after the Shasta fork.
pub const MAINNET_MIN_BASE_FEE: u64 = 10_000_000; // 0.01 Gwei
/// The maximum base fee (inclusive) after the Shasta fork.
pub const MAX_BASE_FEE: u64 = 1_000_000_000; // 1 Gwei

/// Returns the EIP-4396 block-time target, in seconds, of the block whose base fee is computed. It
/// follows that block, not its parent, so the first Etna block already uses
/// [`ETNA_BLOCK_TIME_TARGET`].
pub const fn block_time_target(is_etna_block: bool) -> u64 {
    if is_etna_block { ETNA_BLOCK_TIME_TARGET } else { SHASTA_BLOCK_TIME_TARGET }
}

/// Calculate the base fee for the next block based on the EIP-4396 specification.
/// https://github.com/ethereum/EIPs/blob/master/EIPS/eip-4396.md
///
/// `parent_block_time` is the parent timestamp minus the grandparent timestamp and
/// `block_time_target` is the next block's target, both in seconds. The result is clamped to
/// `min_base_fee_to_clamp..=MAX_BASE_FEE`.
pub fn calculate_next_block_eip4396_base_fee<H: BlockHeader>(
    parent: &H,
    parent_block_time: u64,
    block_time_target: u64,
    parent_base_fee_per_gas: u64,
    min_base_fee_to_clamp: u64,
) -> u64 {
    // First post-genesis block lacks a grandparent timestamp, so keep the default base
    // fee.
    if parent.number() == 0 {
        return SHASTA_INITIAL_BASE_FEE;
    }
    let parent_gas_limit = parent.gas_limit();
    let parent_base_gas_target = parent_gas_limit / ELASTICITY_MULTIPLIER;
    // Match taiko-geth's uint64 multiplication before division.
    let parent_adjusted_gas_target = min(
        parent_base_gas_target.wrapping_mul(parent_block_time) / block_time_target,
        parent_gas_limit.wrapping_mul(MAX_GAS_TARGET_PERCENT) / 100,
    );
    let parent_gas_used = parent.gas_used();
    let mut base_fee = parent_base_fee_per_gas;

    match parent_gas_used.cmp(&parent_adjusted_gas_target) {
        core::cmp::Ordering::Equal => {}

        core::cmp::Ordering::Greater => {
            let gas_used_delta = parent_gas_used - parent_adjusted_gas_target;
            let base_fee_per_gas_delta = core::cmp::max(
                parent_base_fee_per_gas as u128 * gas_used_delta as u128 /
                    parent_base_gas_target as u128 /
                    BASE_FEE_MAX_CHANGE_DENOMINATOR,
                1,
            ) as u64;
            base_fee = base_fee.saturating_add(base_fee_per_gas_delta);
        }

        core::cmp::Ordering::Less => {
            let gas_used_delta = parent_adjusted_gas_target - parent_gas_used;
            let base_fee_per_gas_delta = (parent_base_fee_per_gas as u128 * gas_used_delta as u128 /
                parent_base_gas_target as u128 /
                BASE_FEE_MAX_CHANGE_DENOMINATOR) as u64;
            base_fee = base_fee.saturating_sub(base_fee_per_gas_delta);
        }
    }

    base_fee.clamp(min_base_fee_to_clamp, MAX_BASE_FEE)
}

#[cfg(test)]
mod tests {
    use alloy_consensus::Header;

    use super::*;

    #[test]
    fn test_calculate_next_block_eip4396_base_fee() {
        for (base_fee, gas_used, parent_block_time, min_base_fee, expected) in [
            // At, above and below the target of 15,000,000 gas.
            (900_000_000, 15_000_000, 2, MIN_BASE_FEE, 900_000_000),
            (900_000_000, 20_000_000, 2, MIN_BASE_FEE, 937_500_000),
            (900_000_000, 10_000_000, 2, MIN_BASE_FEE, 862_500_000),
            (900_000_000, 0, 2, MIN_BASE_FEE, 787_500_000),
            // The block time scales the target to 7,500,000 and to the 95% cap of 28,500,000 gas.
            (900_000_000, 15_000_000, 1, MIN_BASE_FEE, 956_250_000),
            (900_000_000, 15_000_000, 4, MIN_BASE_FEE, 798_750_000),
            // 15M * 2^63 wraps to 0 in u64 before the division, as in taiko-geth.
            (25_000_000, 15_000_000, 1 << 63, MIN_BASE_FEE, 28_125_000),
            // An increase is at least 1 wei.
            (5_000_000, 15_000_001, 2, MIN_BASE_FEE, 5_000_001),
            (MAX_BASE_FEE, 16_000_000, 2, MIN_BASE_FEE, MAX_BASE_FEE),
            (MIN_BASE_FEE, 14_000_000, 2, MIN_BASE_FEE, MIN_BASE_FEE),
            (MIN_BASE_FEE, 0, 2, MAINNET_MIN_BASE_FEE, MAINNET_MIN_BASE_FEE),
        ] {
            let parent =
                Header { number: 1, gas_limit: 30_000_000, gas_used, ..Default::default() };
            assert_eq!(
                calculate_next_block_eip4396_base_fee(
                    &parent,
                    parent_block_time,
                    SHASTA_BLOCK_TIME_TARGET,
                    base_fee,
                    min_base_fee,
                ),
                expected,
                "base fee {base_fee}, gas used {gas_used}, block time {parent_block_time}"
            );
        }
    }

    #[test]
    fn test_calculate_next_block_eip4396_base_fee_first_block() {
        let parent = Header {
            gas_limit: 30_000_000,
            base_fee_per_gas: Some(900_000_000),
            ..Default::default()
        };

        let base_fee = calculate_next_block_eip4396_base_fee(
            &parent,
            SHASTA_BLOCK_TIME_TARGET,
            SHASTA_BLOCK_TIME_TARGET,
            parent.base_fee_per_gas.expect("parent base fee set"),
            MIN_BASE_FEE,
        );
        assert_eq!(
            base_fee, SHASTA_INITIAL_BASE_FEE,
            "First post-genesis block should use the default Shasta base fee"
        );
    }
}
