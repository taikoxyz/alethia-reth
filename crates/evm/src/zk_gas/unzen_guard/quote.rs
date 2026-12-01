//! Experimental, non-enforcing Unzen reserve quotes.

/// A required observation or arithmetic result cannot be represented by the frozen profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnzenGuardError {
    /// A sum or tariff product exceeded its integer representation.
    ArithmeticOverflow,
    /// The named input was incomplete, inconsistent, or outside the frozen observation domain.
    InvalidInput(&'static str),
}

impl core::fmt::Display for UnzenGuardError {
    /// Names the unavailable observation for host diagnostics.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ArithmeticOverflow => f.write_str("Unzen reserve arithmetic overflow"),
            Self::InvalidInput(field) => write!(f, "invalid Unzen reserve observation: {field}"),
        }
    }
}

impl std::error::Error for UnzenGuardError {}

/// Numerator of the frozen whole-proposal shape conversion.
const UNZEN_NUMERATOR: u128 = 33_858_680_912;

/// Denominator of the frozen whole-proposal shape conversion.
const UNZEN_DENOMINATOR: u128 = 8_514_368_607;

/// Frozen counterfactual tariff profile for one block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
pub enum UnzenGuardProfile {
    /// Charge separately for every raw access-list storage key and for collision pairs.
    LinearKey,
    /// Charge for access-list items and collision pairs, with a zero raw-key tariff.
    PairAware,
}

/// Complete unpriced execution metadata required by both profiles.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct UnzenGuardReserves {
    /// Sum of reduced scalar bit length plus popcount across successful ECMUL calls.
    pub successful_ecmul_work_units: u64,
    /// Effective access-list address item occurrences under the reference block quote.
    pub effective_access_list_items: u64,
    /// Raw access-list storage key occurrences, including duplicates.
    pub raw_access_list_storage_keys: u64,
    /// Raw key occurrence pairs sharing a storage owner and the same low 32 bits.
    pub access_list_same_low32_pairs: u64,
    /// Raw key occurrence pairs sharing a storage owner with distinct low 32 bits.
    pub access_list_other_key_pairs: u64,
    /// Raw address item pairs across each transaction, summed across the block.
    pub access_list_address_pairs: u64,
    /// Persistent and transient storage journal comparison work.
    pub storage_journal_work_units: u64,
    /// Potential account journal work finalized by transaction.
    pub account_journal_work_units: u64,
    /// Progressive account-cache comparison work across the block.
    pub account_cache_work_units: u64,
    /// Progressive read-through and forward storage map work across the block.
    pub storage_transition_work_units: u64,
}

/// Complete input to a diagnostic quote for one block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct UnzenGuardInput {
    /// Legacy Unzen meter total in its original zk gas units.
    pub raw_unzen: u64,
    /// Raw semantic observations. Callers must verify availability before constructing this value.
    pub reserves: UnzenGuardReserves,
}

/// Checked component totals of one experimental block quote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(deny_unknown_fields)
)]
pub struct UnzenGuardBreakdown {
    /// Legacy Unzen meter total in its original zk gas units.
    pub raw_unzen: u64,
    /// Converted Unzen total, ceiled at this block boundary in PGU-equivalent units.
    pub converted_unzen_pgu_equivalent: u64,
    /// Successful ECMUL scalar reserve in PGU-equivalent units.
    pub ecmul_pgu_equivalent: u64,
    /// Access-list items and raw keys in PGU-equivalent units.
    pub access_list_linear_pgu_equivalent: u64,
    /// Access-list key and address pairs in PGU-equivalent units.
    pub access_list_pairs_pgu_equivalent: u64,
    /// All access-list reserves in PGU-equivalent units.
    pub access_list_pgu_equivalent: u64,
    /// Journal, cache and transition reserve in PGU-equivalent units.
    pub containers_pgu_equivalent: u64,
    /// Checked sum in PGU-equivalent units. Proposal aggregation must sum block totals.
    pub total_pgu_equivalent: u64,
}

impl UnzenGuardProfile {
    /// Evaluates the frozen block formula with checked arithmetic and one ceiling.
    ///
    /// The additive reserves are integers, so ceiling the exact converted Unzen term and
    /// then adding the reserves gives the same result as ceiling the full block sum.
    pub fn quote_block(
        self,
        input: UnzenGuardInput,
    ) -> Result<UnzenGuardBreakdown, UnzenGuardError> {
        let UnzenGuardInput { raw_unzen, reserves: r } = input;
        // The product of a u64 and the frozen 35-bit numerator always fits in u128.
        let converted_unzen_pgu_equivalent =
            u64::try_from((u128::from(raw_unzen) * UNZEN_NUMERATOR).div_ceil(UNZEN_DENOMINATOR))
                .map_err(|_| UnzenGuardError::ArithmeticOverflow)?;
        let key_price = match self {
            Self::LinearKey => 913_612,
            Self::PairAware => 0,
        };
        let ecmul_pgu_equivalent = checked_sum([(r.successful_ecmul_work_units, 572_936)])?;
        let access_list_linear_pgu_equivalent = checked_sum([
            (r.effective_access_list_items, 8_192),
            (r.raw_access_list_storage_keys, key_price),
        ])?;
        let access_list_pairs_pgu_equivalent = checked_sum([
            (r.access_list_same_low32_pairs, 384),
            (r.access_list_other_key_pairs, 96),
            (r.access_list_address_pairs, 128),
        ])?;
        let access_list_pgu_equivalent = access_list_linear_pgu_equivalent
            .checked_add(access_list_pairs_pgu_equivalent)
            .ok_or(UnzenGuardError::ArithmeticOverflow)?;
        let containers_pgu_equivalent = checked_sum([
            (r.storage_journal_work_units, 384),
            (r.account_journal_work_units, 128),
            (r.account_cache_work_units, 128),
            (r.storage_transition_work_units, 384),
        ])?;
        let total_pgu_equivalent = checked_sum([
            (converted_unzen_pgu_equivalent, 1),
            (ecmul_pgu_equivalent, 1),
            (access_list_pgu_equivalent, 1),
            (containers_pgu_equivalent, 1),
        ])?;
        Ok(UnzenGuardBreakdown {
            raw_unzen,
            converted_unzen_pgu_equivalent,
            ecmul_pgu_equivalent,
            access_list_linear_pgu_equivalent,
            access_list_pairs_pgu_equivalent,
            access_list_pgu_equivalent,
            containers_pgu_equivalent,
            total_pgu_equivalent,
        })
    }
}

/// Sums nonnegative tariff terms, rejecting a product or sum that exceeds the public quote type.
fn checked_sum<const N: usize>(terms: [(u64, u64); N]) -> Result<u64, UnzenGuardError> {
    terms.into_iter().try_fold(0_u64, |sum, (units, tariff)| {
        units
            .checked_mul(tariff)
            .and_then(|term| sum.checked_add(term))
            .ok_or(UnzenGuardError::ArithmeticOverflow)
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unzen_rounds_at_each_block_boundary() {
        let input = UnzenGuardInput { raw_unzen: 1, reserves: UnzenGuardReserves::default() };
        let quote = UnzenGuardProfile::PairAware.quote_block(input).unwrap();
        assert_eq!(quote.total_pgu_equivalent, 4);
        let two = UnzenGuardInput { raw_unzen: 2, ..input };
        assert_eq!(UnzenGuardProfile::PairAware.quote_block(two).unwrap().total_pgu_equivalent, 8);
        let exact = UnzenGuardInput { raw_unzen: 8_514_368_607, ..input };
        assert_eq!(
            UnzenGuardProfile::PairAware.quote_block(exact).unwrap().total_pgu_equivalent,
            33_858_680_912
        );
        let split = [
            UnzenGuardInput { raw_unzen: 42, ..input },
            UnzenGuardInput { raw_unzen: 42, ..input },
        ];
        let sum: u64 = split
            .into_iter()
            .map(|block| {
                UnzenGuardProfile::PairAware.quote_block(block).unwrap().total_pgu_equivalent
            })
            .sum();
        assert_eq!(sum, 336);
        assert_eq!(
            UnzenGuardProfile::PairAware
                .quote_block(UnzenGuardInput { raw_unzen: 84, ..input })
                .unwrap()
                .total_pgu_equivalent,
            335
        );
    }

    #[test]
    fn profiles_share_tariffs_and_differ_by_raw_key_reserve() {
        let input = UnzenGuardInput {
            raw_unzen: 1,
            reserves: UnzenGuardReserves {
                successful_ecmul_work_units: 2,
                effective_access_list_items: 3,
                raw_access_list_storage_keys: 4,
                access_list_same_low32_pairs: 5,
                access_list_other_key_pairs: 6,
                access_list_address_pairs: 7,
                storage_journal_work_units: 8,
                account_journal_work_units: 9,
                account_cache_work_units: 10,
                storage_transition_work_units: 11,
            },
        };
        let linear = UnzenGuardProfile::LinearKey.quote_block(input).unwrap();
        let paired = UnzenGuardProfile::PairAware.quote_block(input).unwrap();
        assert_eq!(paired.converted_unzen_pgu_equivalent, 4);
        assert_eq!(paired.ecmul_pgu_equivalent, 1_145_872);
        assert_eq!(paired.access_list_linear_pgu_equivalent, 24_576);
        assert_eq!(paired.access_list_pairs_pgu_equivalent, 3_392);
        assert_eq!(paired.access_list_pgu_equivalent, 27_968);
        assert_eq!(paired.containers_pgu_equivalent, 9_728);
        assert_eq!(paired.total_pgu_equivalent, 1_183_572);
        assert_eq!(linear.total_pgu_equivalent - paired.total_pgu_equivalent, 3_654_448);
    }

    #[test]
    fn rejects_component_and_total_overflow() {
        let profile = UnzenGuardProfile::PairAware;
        let input =
            UnzenGuardInput { raw_unzen: u64::MAX, reserves: UnzenGuardReserves::default() };
        assert_eq!(profile.quote_block(input), Err(UnzenGuardError::ArithmeticOverflow));
        let input = UnzenGuardInput {
            raw_unzen: 0,
            reserves: UnzenGuardReserves {
                successful_ecmul_work_units: u64::MAX,
                ..Default::default()
            },
        };
        assert_eq!(profile.quote_block(input), Err(UnzenGuardError::ArithmeticOverflow));
        let input = UnzenGuardInput {
            raw_unzen: 1_000_000,
            reserves: UnzenGuardReserves {
                successful_ecmul_work_units: u64::MAX / 572_936,
                ..Default::default()
            },
        };
        assert_eq!(profile.quote_block(input), Err(UnzenGuardError::ArithmeticOverflow));
    }
}
