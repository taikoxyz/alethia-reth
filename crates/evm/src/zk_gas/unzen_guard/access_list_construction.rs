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
