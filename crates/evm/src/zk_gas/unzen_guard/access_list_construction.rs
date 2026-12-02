//! Transaction-local raw address and storage-key pair reserves for access-list construction.

use std::collections::BTreeMap;

use alloy_primitives::{Address, U256};

use super::{
    ACCESS_LIST_ADDRESS_PAIR_BOUND, ACCESS_LIST_CONSTRUCTION_OTHER_PAIR_BOUND,
    ACCESS_LIST_CONSTRUCTION_PAIR_BOUND,
};

/// A failed observation makes the partial construction receipt unpriceable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccessListConstructionIncompleteness {
    /// Captured raw address-item count differs from transaction metadata.
    ItemCountMismatch,
    /// A raw count, prefix-group count or pair sum overflowed its checked domain.
    ArithmeticOverflow,
    /// Raw owner/bin counts or pair identities were inconsistent.
    InconsistentPairCounts,
    /// One of the raw pair selectors exceeded its independent pricing domain.
    PairBoundExceeded,
}

/// Raw-list concentration diagnostics, separate from journals and physical storage resources.
///
/// Address pairs count raw items within each transaction, including duplicates and empty keys.
/// Key pairs count raw key occurrences within each transaction/owner, split by numeric low32.
/// These conservative empirical reserves are not observed hash collisions or universal
/// hash-table-work bounds. Repeated identical items and keys intentionally remain chargeable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AccessListConstructionDiagnostics {
    /// Raw address items represented by the capture, including duplicate owners.
    pub raw_address_items: u64,
    /// Sum of choose2(raw address items) per transaction, including repeated and empty owners.
    pub raw_address_pairs: u64,
    /// Raw key occurrences before any full-key or resource deduplication.
    pub raw_storage_keys: u64,
    /// Largest raw low32 group in any one transaction/owner scope.
    pub max_low32_group: u64,
    /// Sum of n*(n-1)/2 over raw transaction/owner/low32 groups, in pairs.
    pub comparison_pairs: u64,
    /// Same-transaction/owner raw occurrence pairs with different numeric low32 bits.
    pub other_pairs: u64,
    /// All same-transaction/owner raw occurrence pairs; exactly comparison_pairs+other_pairs.
    pub owner_pairs: u64,
    /// First observation failure; partial counters cannot publish a valid quote.
    pub incomplete: Option<AccessListConstructionIncompleteness>,
}

impl AccessListConstructionDiagnostics {
    /// A complete zero-work receipt, requiring no scratch allocation.
    pub(super) const EMPTY: Self = Self {
        raw_address_items: 0,
        raw_address_pairs: 0,
        raw_storage_keys: 0,
        max_low32_group: 0,
        comparison_pairs: 0,
        other_pairs: 0,
        owner_pairs: 0,
        incomplete: None,
    };

    /// Captures one whole raw list and drops its scratch map before execution starts.
    pub(super) fn capture<I, J>(items: I, expected_items: u64) -> Self
    where
        I: IntoIterator<Item = (Address, J)>,
        J: IntoIterator<Item = U256>,
    {
        let mut result = Self::EMPTY;
        let mut groups = BTreeMap::<(Address, u32), u64>::new();
        let mut owners = BTreeMap::<Address, u64>::new();
        for (owner, keys) in items {
            if let Err(error) = result.observe_address_item() {
                result.incomplete = Some(error);
                return result;
            }
            for key in keys {
                // Numeric low32 is independent of host byte order. The signed B256 conversion
                // happens at the hook; these are the first four bytes compared in LE U256.
                let count = groups.entry((owner, key.as_limbs()[0] as u32)).or_default();
                if let Err(error) = result.observe_count(count, owners.entry(owner).or_default()) {
                    result.incomplete = Some(error);
                    return result;
                }
            }
        }
        if result.raw_address_items != expected_items {
            result.incomplete = Some(AccessListConstructionIncompleteness::ItemCountMismatch);
        }
        result
    }

    /// Adds one raw address occurrence without allocating another map or deduplicating owners.
    fn observe_address_item(&mut self) -> Result<(), AccessListConstructionIncompleteness> {
        let overflow = AccessListConstructionIncompleteness::ArithmeticOverflow;
        let pairs = self.raw_address_pairs.checked_add(self.raw_address_items).ok_or(overflow)?;
        let items = self.raw_address_items.checked_add(1).ok_or(overflow)?;
        if pairs > ACCESS_LIST_ADDRESS_PAIR_BOUND {
            return Err(AccessListConstructionIncompleteness::PairBoundExceeded);
        }
        self.raw_address_pairs = pairs;
        self.raw_address_items = items;
        Ok(())
    }

    /// Adds one raw occurrence atomically after validating both pair sums, owner and bin counts.
    fn observe_count(
        &mut self,
        count: &mut u64,
        owner_count: &mut u64,
    ) -> Result<(), AccessListConstructionIncompleteness> {
        let inconsistent = AccessListConstructionIncompleteness::InconsistentPairCounts;
        let overflow = AccessListConstructionIncompleteness::ArithmeticOverflow;
        if self.comparison_pairs.checked_add(self.other_pairs) != Some(self.owner_pairs) {
            return Err(inconsistent);
        }
        let other_delta = owner_count.checked_sub(*count).ok_or(inconsistent)?;
        let keys = self.raw_storage_keys.checked_add(1).ok_or(overflow)?;
        let next_bin = count.checked_add(1).ok_or(overflow)?;
        let next_owner = owner_count.checked_add(1).ok_or(overflow)?;
        let low_pairs = self.comparison_pairs.checked_add(*count).ok_or(overflow)?;
        let other_pairs = self.other_pairs.checked_add(other_delta).ok_or(overflow)?;
        let owner_pairs = self.owner_pairs.checked_add(*owner_count).ok_or(overflow)?;
        if low_pairs.checked_add(other_pairs) != Some(owner_pairs) {
            return Err(inconsistent);
        }
        if low_pairs > ACCESS_LIST_CONSTRUCTION_PAIR_BOUND ||
            other_pairs > ACCESS_LIST_CONSTRUCTION_OTHER_PAIR_BOUND
        {
            return Err(AccessListConstructionIncompleteness::PairBoundExceeded);
        }
        self.raw_storage_keys = keys;
        self.max_low32_group = self.max_low32_group.max(next_bin);
        self.comparison_pairs = low_pairs;
        self.other_pairs = other_pairs;
        self.owner_pairs = owner_pairs;
        *count = next_bin;
        *owner_count = next_owner;
        Ok(())
    }

    /// Merges finalized independent scopes with checked sums and sticky incompleteness.
    pub(super) fn merge(&mut self, other: Self) {
        let incomplete = self.incomplete.or(other.incomplete);
        let sums = self
            .raw_address_items
            .checked_add(other.raw_address_items)
            .zip(self.raw_storage_keys.checked_add(other.raw_storage_keys))
            .zip(self.comparison_pairs.checked_add(other.comparison_pairs))
            .zip(self.other_pairs.checked_add(other.other_pairs))
            .zip(self.owner_pairs.checked_add(other.owner_pairs))
            .zip(self.raw_address_pairs.checked_add(other.raw_address_pairs));
        let Some((((((items, keys), pairs), other_pairs), owner_pairs), address_pairs)) = sums
        else {
            self.incomplete =
                incomplete.or(Some(AccessListConstructionIncompleteness::ArithmeticOverflow));
            return;
        };
        self.raw_address_items = items;
        self.raw_address_pairs = address_pairs;
        self.raw_storage_keys = keys;
        self.max_low32_group = self.max_low32_group.max(other.max_low32_group);
        self.comparison_pairs = pairs;
        self.other_pairs = other_pairs;
        self.owner_pairs = owner_pairs;
        self.incomplete = incomplete.or(
            if address_pairs > ACCESS_LIST_ADDRESS_PAIR_BOUND ||
                pairs > ACCESS_LIST_CONSTRUCTION_PAIR_BOUND ||
                other_pairs > ACCESS_LIST_CONSTRUCTION_OTHER_PAIR_BOUND
            {
                Some(AccessListConstructionIncompleteness::PairBoundExceeded)
            } else if pairs.checked_add(other_pairs) != Some(owner_pairs) {
                Some(AccessListConstructionIncompleteness::InconsistentPairCounts)
            } else {
                None
            },
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_raw_pairs_match_a_quadratic_oracle_across_items_owners_and_permutations() {
        let a = Address::ZERO;
        let b = Address::with_last_byte(1);
        let entries = vec![
            (a, vec![U256::ZERO, U256::from(1), U256::ZERO]),
            (b, vec![U256::from(1), U256::from(2)]),
            (a, vec![U256::from(1) << 32, U256::from(2)]),
        ];
        let flat = entries
            .iter()
            .flat_map(|(owner, keys)| keys.iter().map(|key| (*owner, *key)))
            .collect::<Vec<_>>();
        let mut low = 0;
        let mut other = 0;
        for (index, (owner, key)) in flat.iter().enumerate() {
            for (prior_owner, prior_key) in &flat[..index] {
                if owner == prior_owner {
                    if key.as_limbs()[0] as u32 == prior_key.as_limbs()[0] as u32 {
                        low += 1;
                    } else {
                        other += 1;
                    }
                }
            }
        }
        for reverse in [false, true] {
            let mut items = entries.clone();
            if reverse {
                items.reverse();
                for (_, keys) in &mut items {
                    keys.reverse();
                }
            }
            let r = AccessListConstructionDiagnostics::capture(items, 3);
            assert_eq!(
                (r.comparison_pairs, r.other_pairs, r.owner_pairs),
                (low, other, low + other)
            );
            assert_eq!(r.incomplete, None);
        }
        let split = AccessListConstructionDiagnostics::capture(
            [(a, vec![U256::from(1)]), (b, vec![U256::from(2)])],
            2,
        );
        assert_eq!(split.owner_pairs, 0);
        let repeated_owner = AccessListConstructionDiagnostics::capture(
            [(a, vec![U256::from(1)]), (a, vec![U256::from(2)])],
            2,
        );
        assert_eq!(
            (
                repeated_owner.comparison_pairs,
                repeated_owner.other_pairs,
                repeated_owner.owner_pairs
            ),
            (0, 1, 1)
        );
        let identical = AccessListConstructionDiagnostics::capture([(a, vec![U256::ZERO; 4])], 1);
        assert_eq!(
            (identical.comparison_pairs, identical.other_pairs, identical.owner_pairs),
            (6, 0, 6)
        );
    }

    #[test]
    fn raw_groups_share_owner_items_and_count_duplicates_without_full_key_dedup() {
        let owner = Address::ZERO;
        let receipt = AccessListConstructionDiagnostics::capture(
            [
                (owner, vec![U256::ZERO, U256::from(1) << 32]),
                (owner, vec![U256::ZERO]),
                (Address::with_last_byte(1), vec![U256::ZERO]),
            ],
            3,
        );
        assert_eq!(receipt.raw_address_items, 3);
        assert_eq!(receipt.raw_storage_keys, 4);
        assert_eq!(receipt.max_low32_group, 3);
        assert_eq!(receipt.comparison_pairs, 3);
        assert_eq!(receipt.incomplete, None);
    }

    #[test]
    fn numeric_low32_and_distinct_transaction_scopes_do_not_create_false_pairs() {
        let one = AccessListConstructionDiagnostics::capture(
            [(Address::ZERO, vec![U256::from(1), U256::from(2), U256::from(3)])],
            1,
        );
        assert_eq!(one.comparison_pairs, 0);
        assert_eq!(one.max_low32_group, 1);
        let mut merged = one;
        merged.merge(one);
        assert_eq!(merged.raw_storage_keys, 6);
        assert_eq!(merged.comparison_pairs, 0);
        let dense =
            AccessListConstructionDiagnostics::capture([(Address::ZERO, vec![U256::ZERO; 3])], 1);
        let mut total = dense;
        total.merge(dense);
        assert_eq!(total.comparison_pairs, 6);
        assert_eq!(total.max_low32_group, 3);
    }

    #[test]
    fn empty_duplicate_address_items_and_transaction_boundaries_are_preserved() {
        let receipt = AccessListConstructionDiagnostics::capture(
            (0..4).map(|_| (Address::ZERO, Vec::<U256>::new())),
            4,
        );
        assert_eq!((receipt.raw_address_items, receipt.raw_address_pairs), (4, 6));
        assert_eq!((receipt.raw_storage_keys, receipt.owner_pairs), (0, 0));
        assert_eq!(receipt.incomplete, None);
        let mut merged = receipt;
        merged.merge(receipt);
        assert_eq!((merged.raw_address_items, merged.raw_address_pairs), (8, 12));
        assert_eq!(merged.incomplete, None);
    }

    #[test]
    fn mismatch_bounds_and_overflow_remain_explicit_and_atomic() {
        use AccessListConstructionIncompleteness::{
            ArithmeticOverflow, ItemCountMismatch, PairBoundExceeded,
        };
        let mismatch =
            AccessListConstructionDiagnostics::capture([(Address::ZERO, Vec::<U256>::new())], 2);
        assert_eq!(mismatch.incomplete, Some(ItemCountMismatch));
        for (items, pairs, error) in [
            (1, ACCESS_LIST_ADDRESS_PAIR_BOUND, PairBoundExceeded),
            (u64::MAX, 0, ArithmeticOverflow),
            (1, u64::MAX, ArithmeticOverflow),
        ] {
            let mut receipt = AccessListConstructionDiagnostics {
                raw_address_items: items,
                raw_address_pairs: pairs,
                ..AccessListConstructionDiagnostics::EMPTY
            };
            let before = receipt;
            assert_eq!(receipt.observe_address_item(), Err(error));
            assert_eq!(receipt, before);
        }
        let mut sticky = AccessListConstructionDiagnostics {
            raw_storage_keys: u64::MAX,
            incomplete: Some(ItemCountMismatch),
            ..AccessListConstructionDiagnostics::EMPTY
        };
        sticky.merge(AccessListConstructionDiagnostics {
            raw_storage_keys: 1,
            ..AccessListConstructionDiagnostics::EMPTY
        });
        assert_eq!(sticky.raw_storage_keys, u64::MAX);
        assert_eq!(sticky.incomplete, Some(ItemCountMismatch));
    }
}
