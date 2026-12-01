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
}
