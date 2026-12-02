//! Transaction-scoped transient-map work with distinct-ever-materialized key accounting.

use std::collections::BTreeSet;

use alloy_primitives::{Address, U256};

use super::{
    AccessClass,
    storage_journal::{StorageJournalDiagnostics, StorageJournalLedger},
};

/// One transaction's transient-only ledger; completely separate from persistent materializations.
#[derive(Debug, Default)]
pub(super) struct TransientStorageJournalLedger {
    /// Existing checked owner arithmetic, always observed with no cold-access entry.
    core: StorageJournalLedger,
    /// Full keys ever potentially materialized in this transaction; never removed on rollback.
    materialized_seen: BTreeSet<(Address, U256)>,
}

impl TransientStorageJournalLedger {
    /// Records a potential TLOAD/TSTORE attempt without a full-key seen lookup for reads.
    pub(super) fn observe(&mut self, owner: Address, occupancy: Option<usize>, store: bool) {
        self.core.observe(owner, occupancy, AccessClass::Warm, store);
    }

    /// Seeds an actual initial slot or records a vacant nonzero-store candidate once per full key.
    ///
    /// Callers must not call this for a read miss or absent zero store. No deletion or EVM
    /// checkpoint callback removes seen keys. A failed candidate may conservatively consume
    /// its distinct slot once; repeated failed candidates still accumulate attempt/rollback work.
    pub(super) fn observe_materialization(&mut self, owner: Address, key: U256) {
        if self.materialized_seen.insert((owner, key)) {
            self.core.observe_materialization(owner, key);
        }
    }

    /// Finalizes per-owner reserve before the transaction ledger is dropped and reset.
    pub(super) fn finish(&mut self) {
        self.core.finish();
    }

    /// Returns the currently retained explicitly transient observation, including partial values.
    pub(super) fn diagnostics(&self) -> StorageJournalDiagnostics {
        self.core.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_refill_and_rollback_reinsertions_keep_same_key_linear() {
        for repeats in [1_u64, 64, 512] {
            let mut ledger = TransientStorageJournalLedger::default();
            for _ in 0..repeats {
                ledger.observe(Address::ZERO, Some(0), true);
                ledger.observe_materialization(Address::ZERO, U256::ZERO);
                ledger.observe(Address::ZERO, Some(1), true);
                // A clear or rollback removes the physical key, never the observer's seen set.
            }
            ledger.finish();
            let d = ledger.diagnostics();
            assert_eq!(d.materialization_count_upper, 1);
            assert_eq!(d.max_low32_group_upper, 1);
            assert_eq!(d.comparison_equivalents_high_water_upper, 1);
            assert_eq!(d.potential_sstore_count, 2 * repeats);
            assert_eq!(d.potential_rollback_entries, 2 * repeats);
            assert_eq!(d.comparison_work_units_upper, 4 * repeats + 1);
        }
    }

    #[test]
    fn read_misses_and_absent_zero_stores_cannot_consume_materialization_seen() {
        let mut ledger = TransientStorageJournalLedger::default();
        for _ in 0..512 {
            ledger.observe(Address::ZERO, Some(0), false);
        }
        ledger.observe(Address::ZERO, Some(0), true); // Absent-key TSTORE0, not materialization.
        for n in 1..=512_u64 {
            ledger.observe(Address::ZERO, Some((n - 1) as usize), true);
            ledger.observe_materialization(Address::ZERO, U256::from(n) << 32);
        }
        ledger.finish();
        let d = ledger.diagnostics();
        assert_eq!(d.materialization_count_upper, 512);
        assert_eq!(d.max_low32_group_upper, 512);
        assert_eq!(d.comparison_equivalents_high_water_upper, 512);
        assert_eq!(d.potential_sload_count, 512);
        assert_eq!(d.potential_sstore_count, 513);
        assert_eq!(d.comparison_work_units_upper, 512 * (1025 + 512 + 513));
    }

    #[test]
    fn full_u256_distinctness_is_not_low32_deduplication() {
        for concentrated in [false, true] {
            let mut ledger = TransientStorageJournalLedger::default();
            ledger.observe(Address::ZERO, Some(0), false); // Known initial query miss.
            for n in 0..512_u64 {
                let key = if concentrated { U256::from(n) << 32 } else { U256::from(n) };
                ledger.observe(Address::ZERO, Some(n as usize), true);
                ledger.observe_materialization(Address::ZERO, key);
            }
            for _ in 0..=32768 {
                ledger.observe(Address::ZERO, Some(512), false);
            }
            ledger.finish();
            let d = ledger.diagnostics();
            assert_eq!(d.materialization_count_upper, 512);
            assert_eq!(d.max_low32_group_upper, if concentrated { 512 } else { 1 });
            assert_eq!(
                d.comparison_equivalents_high_water_upper,
                if concentrated { 512 } else { 65 }
            );
            assert_eq!(
                d.comparison_work_units_upper,
                if concentrated { 17_564_672 } else { 2_229_890 }
            );
            assert_eq!(d.incomplete, None);
        }
    }

    #[test]
    fn owner_and_transaction_boundaries_never_share_seen_or_multiply_work() {
        let mut combined = StorageJournalDiagnostics::default();
        for _ in 0..2 {
            let mut ledger = TransientStorageJournalLedger::default();
            for owner in [Address::ZERO, Address::repeat_byte(1)] {
                ledger.observe(owner, Some(0), true);
                ledger.observe_materialization(owner, U256::ZERO);
                ledger.observe_materialization(owner, U256::ZERO); // Duplicate candidate.
            }
            ledger.finish();
            assert_eq!(ledger.diagnostics().comparison_work_units_upper, 6);
            combined.merge(ledger.diagnostics());
        }
        assert_eq!(combined.materialization_count_upper, 4);
        assert_eq!(combined.max_low32_group_upper, 1);
        assert_eq!(combined.comparison_work_units_upper, 12);
    }

    #[test]
    fn failed_vacant_attempts_and_preexisting_physical_keys_are_conservative() {
        let mut ledger = TransientStorageJournalLedger::default();
        for _ in 0..2 {
            ledger.observe(Address::ZERO, Some(0), true);
            ledger.observe_materialization(Address::ZERO, U256::from(7));
        }
        ledger.finish();
        assert_eq!(ledger.diagnostics().materialization_count_upper, 1);
        assert_eq!(ledger.diagnostics().comparison_work_units_upper, 5);
        let mut seeded = TransientStorageJournalLedger::default();
        seeded.observe_materialization(Address::ZERO, U256::from(1));
        seeded.observe_materialization(Address::ZERO, U256::from(2));
        seeded.observe(Address::ZERO, Some(2), false);
        seeded.finish();
        assert_eq!(seeded.diagnostics().materialization_count_upper, 2);
        assert_eq!(seeded.diagnostics().comparison_work_units_upper, 6);
    }

    #[test]
    fn incomplete_and_checked_merge_overflow_never_publish_partial_zero_as_complete() {
        use super::super::storage_journal::StorageJournalIncompleteness;
        let mut ledger = TransientStorageJournalLedger::default();
        ledger.observe(Address::ZERO, None, true);
        ledger.observe(Address::ZERO, Some(0), true);
        ledger.observe_materialization(Address::ZERO, U256::ZERO);
        ledger.finish();
        assert_eq!(ledger.diagnostics().comparison_work_units_upper, 3);
        assert_eq!(
            ledger.diagnostics().incomplete,
            Some(StorageJournalIncompleteness::MissingFootprint)
        );
        let mut left = StorageJournalDiagnostics {
            materialization_count_upper: u64::MAX,
            ..Default::default()
        };
        left.merge(ledger.diagnostics());
        assert_eq!(left.materialization_count_upper, u64::MAX);
        assert_eq!(left.incomplete, Some(StorageJournalIncompleteness::MissingFootprint));
        let mut arithmetic = StorageJournalDiagnostics {
            comparison_work_units_upper: u64::MAX,
            ..Default::default()
        };
        arithmetic.merge(StorageJournalDiagnostics {
            comparison_work_units_upper: 1,
            ..Default::default()
        });
        assert_eq!(arithmetic.comparison_work_units_upper, u64::MAX);
        assert_eq!(arithmetic.incomplete, Some(StorageJournalIncompleteness::ArithmeticOverflow));
    }
}
