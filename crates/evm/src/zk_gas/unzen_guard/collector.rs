//! Independent block prefixes for accepted transactions and all attempts.

use super::{
    access_list_construction::AccessListConstructionDiagnostics,
    account_cache::{AccountCacheDiagnostics, AccountCacheLedger},
    account_journal::{AccountJournalDiagnostics, AccountJournalLedger},
    storage_journal::{StorageJournalDiagnostics, StorageJournalLedger},
    storage_transition::{
        StorageTransitionDiagnostics, StorageTransitionLedger, StorageTransitionReceipt,
    },
    transient_journal::TransientStorageJournalLedger,
    *,
};
use alloy_primitives::{Address, U256};
use reth_revm::{context::TxEnv, state::EvmState};

/// Raw observation state for a single block prefix.
#[derive(Debug, Default)]
struct Prefix {
    /// Raw item and collision counts, additive over transactions.
    access_list_construction: AccessListConstructionDiagnostics,
    /// Persistent storage journal work, folded by owner in each transaction.
    storage_journal: StorageJournalDiagnostics,
    /// Transient storage journal work, independent of the persistent map.
    transient_storage_journal: StorageJournalDiagnostics,
    /// Physical account journal totals.
    account_journal: AccountJournalDiagnostics,
    /// Progressive account union unique to this prefix.
    account_cache: AccountCacheLedger,
    /// Progressive storage union unique to this prefix.
    storage_transition: StorageTransitionLedger,
    /// Reduced scalar work across successful ECMUL child calls.
    successful_ecmul_work_units: u64,
    /// First observation failure in this prefix.
    diagnostic: Option<UnzenGuardError>,
}

impl Prefix {
    /// Merges one finalized transaction without consulting any execution or admission policy.
    fn merge(&mut self, tx: &GuardTransaction) {
        self.access_list_construction.merge(tx.access_list);
        let account = tx.account.diagnostics();
        self.account_journal.merge(account);
        let storage = tx.storage.diagnostics;
        self.storage_journal.merge(storage);
        self.transient_storage_journal.merge(tx.transient.diagnostics());
        self.account_cache.merge(
            tx.keys.as_deref(),
            storage.materialization_count_upper,
            account.incomplete.is_none() && storage.incomplete.is_none(),
        );
        self.storage_transition.merge(tx.slots.as_ref());
        self.diagnostic = self.diagnostic.or(tx.error);
        if let Some(sum) = self.successful_ecmul_work_units.checked_add(tx.scalar_work) {
            self.successful_ecmul_work_units = sum;
        } else {
            self.diagnostic.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
    }
    /// Returns raw experimental reserves after validating every required observation.
    ///
    /// A retained collector failure invalidates the receipt even if the visible counters are zero.
    /// These checks share the reference receipt invariants without applying reference tariffs.
    fn unzen_guard_reserves(&self) -> Result<UnzenGuardReserves, UnzenGuardError> {
        if let Some(error) = self.diagnostic {
            return Err(error);
        }
        Ok(UnzenGuardReserves {
            successful_ecmul_work_units: self.successful_ecmul_work_units,
            effective_access_list_items: checked_selector_bound(
                "access_list_items",
                self.access_list_construction.raw_address_items,
                1_000_000_000,
            )?,
            raw_access_list_storage_keys: self.access_list_construction.raw_storage_keys,
            access_list_same_low32_pairs: self.access_list_construction_pairs()?,
            access_list_other_key_pairs: self.access_list_construction_other_pairs()?,
            access_list_address_pairs: self.access_list_address_pairs()?,
            storage_journal_work_units: self.storage_journal_work_units()?,
            account_journal_work_units: self.account_journal_work_units()?,
            account_cache_work_units: self.account_cache_work_units()?,
            storage_transition_work_units: self.storage_transition_work_units()?,
        })
    }

    /// Returns complete read-through and forward-map units from validated physical receipts.
    fn storage_transition_work_units(&self) -> Result<u64, UnzenGuardError> {
        let d = self.storage_transition.diagnostics();
        if d.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_storage_transition_work"));
        }
        let invalid = || UnzenGuardError::InvalidInput("inconsistent_storage_transition_work");
        if (d.completed_transactions == 0 && d != StorageTransitionDiagnostics::EMPTY) ||
            d.changed_slots > d.physical_slot_receipts ||
            d.observed_storage_slots > d.physical_slot_receipts ||
            d.max_owner_slots > d.observed_storage_slots ||
            d.max_low32_group > d.max_owner_slots ||
            d.query_budget !=
                d.physical_slot_receipts
                    .checked_add(d.changed_slots.checked_mul(2).ok_or_else(invalid)?)
                    .ok_or_else(invalid)? ||
            (d.observed_storage_slots == 0 &&
                (d.physical_slot_receipts != 0 ||
                    d.max_owner_slots != 0 ||
                    d.max_low32_group != 0 ||
                    d.comparison_equivalents != 0 ||
                    d.work_units != 0)) ||
            (d.observed_storage_slots > 0 &&
                (d.max_owner_slots == 0 ||
                    d.max_low32_group == 0 ||
                    d.comparison_equivalents < d.max_low32_group ||
                    d.comparison_equivalents > d.max_owner_slots ||
                    u128::from(d.comparison_equivalents) <
                        (u128::from(d.max_owner_slots) + 14) / 8)) ||
            (d.query_budget == 0 && d.work_units != 0) ||
            (d.query_budget > 0 &&
                (d.work_units < d.query_budget ||
                    u128::from(d.work_units) >
                        u128::from(d.query_budget) *
                            u128::from(d.comparison_equivalents)))
        {
            return Err(invalid());
        }
        checked_selector_bound(
            "storage_transition_work_units",
            d.work_units,
            STORAGE_TRANSITION_WORK_BOUND,
        )
    }

    /// Returns complete progressive block-cache work; partial observations fail closed.
    fn account_cache_work_units(&self) -> Result<u64, UnzenGuardError> {
        let d = self.account_cache.diagnostics();
        if d.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_account_cache_work"));
        }
        if (d.completed_transactions == 0 && d != AccountCacheDiagnostics::EMPTY) ||
            d.max_prefix_group > d.observed_accounts ||
            (d.observed_accounts == 0 &&
                (d.max_prefix_group != 0 ||
                    d.comparison_equivalents != 0 ||
                    d.work_units != 0)) ||
            (d.observed_accounts > 0 &&
                (d.max_prefix_group == 0 ||
                    d.comparison_equivalents < d.max_prefix_group ||
                    d.comparison_equivalents > d.observed_accounts ||
                    d.work_units < d.query_budget))
        {
            return Err(UnzenGuardError::InvalidInput("inconsistent_account_cache_work"));
        }
        let numerator = d
            .observed_accounts
            .checked_add(
                d.max_prefix_group
                    .checked_mul(4)
                    .ok_or(UnzenGuardError::InvalidInput("inconsistent_account_cache_work"))?,
            )
            .ok_or(UnzenGuardError::InvalidInput("inconsistent_account_cache_work"))?;
        if d.comparison_equivalents != numerator / 5 + u64::from(numerator % 5 != 0) {
            return Err(UnzenGuardError::InvalidInput("inconsistent_account_cache_work"));
        }
        checked_selector_bound("account_cache_work_units", d.work_units, ACCOUNT_CACHE_WORK_BOUND)
    }

    /// Returns finalized Account work, rejecting missing/duplicate or overflowed captures.
    fn account_journal_work_units(&self) -> Result<u64, UnzenGuardError> {
        if self.account_journal.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_account_journal_work"));
        }
        let d = self.account_journal;
        if (d.completed_transactions == 0 && d != AccountJournalDiagnostics::EMPTY) ||
            (d.physical_account_count == 0 &&
                (d.max_prefix_group != 0 ||
                    d.comparison_equivalents != 0 ||
                    d.work_units != 0)) ||
            (d.physical_account_count > 0 &&
                (d.max_prefix_group == 0 ||
                    d.max_prefix_group > d.physical_account_count ||
                    d.comparison_equivalents < d.max_prefix_group ||
                    d.comparison_equivalents > d.physical_account_count ||
                    d.work_units < d.physical_account_count))
        {
            return Err(UnzenGuardError::InvalidInput("inconsistent_account_journal_work"));
        }
        checked_selector_bound(
            "account_journal_work_units",
            d.work_units,
            ACCOUNT_JOURNAL_WORK_BOUND,
        )
    }

    /// Returns checked raw-prefix pairs; an incomplete capture cannot price as zero.
    fn access_list_construction_pairs(&self) -> Result<u64, UnzenGuardError> {
        if self.access_list_construction.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_access_list_construction"));
        }
        let pairs = self.access_list_construction.comparison_pairs;
        checked_selector_bound(
            "access_list_construction_pairs",
            pairs,
            ACCESS_LIST_CONSTRUCTION_PAIR_BOUND,
        )
    }

    /// Returns checked different-low32 pairs without treating incomplete captures as zero.
    fn access_list_construction_other_pairs(&self) -> Result<u64, UnzenGuardError> {
        if self.access_list_construction.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_access_list_construction"));
        }
        if self
            .access_list_construction
            .comparison_pairs
            .checked_add(self.access_list_construction.other_pairs) !=
            Some(self.access_list_construction.owner_pairs)
        {
            return Err(UnzenGuardError::InvalidInput(
                "inconsistent_access_list_construction_pairs",
            ));
        }
        let pairs = self.access_list_construction.other_pairs;
        checked_selector_bound(
            "access_list_construction_other_pairs",
            pairs,
            ACCESS_LIST_CONSTRUCTION_OTHER_PAIR_BOUND,
        )
    }

    /// Returns finalized transaction-local raw address pairs, never cross-transaction pairs.
    fn access_list_address_pairs(&self) -> Result<u64, UnzenGuardError> {
        if self.access_list_construction.incomplete.is_some() {
            return Err(UnzenGuardError::InvalidInput("incomplete_access_list_construction"));
        }
        let pairs = self.access_list_construction.raw_address_pairs;
        checked_selector_bound("access_list_address_pairs", pairs, ACCESS_LIST_ADDRESS_PAIR_BOUND)
    }

    /// Returns the aggregate ordinary plus transient journal units within the single priced domain.
    ///
    /// Both independent diagnostics must be complete. Addition and the existing aggregate
    /// work-unit bound are checked; partial/incomplete work is never silently replaced by zero.
    fn storage_journal_work_units(&self) -> Result<u64, UnzenGuardError> {
        if self.storage_journal.incomplete.is_some() ||
            self.transient_storage_journal.incomplete.is_some()
        {
            return Err(UnzenGuardError::InvalidInput("incomplete_storage_journal_work"));
        }
        let units = self
            .storage_journal
            .comparison_work_units_upper
            .checked_add(self.transient_storage_journal.comparison_work_units_upper)
            .ok_or(UnzenGuardError::ArithmeticOverflow)?;
        checked_selector_bound("storage_journal_work_units", units, STORAGE_JOURNAL_WORK_BOUND)
    }
}

/// Transaction observations retained until the executor commits or discards the attempt.
#[derive(Debug, Default)]
pub(crate) struct GuardTransaction {
    /// Raw type-aware access list for this transaction.
    access_list: AccessListConstructionDiagnostics,
    /// Account query budgets, supplied before opcode execution.
    pub(super) account: AccountJournalLedger,
    /// Persistent storage map high-water reserves.
    pub(super) storage: StorageJournalLedger,
    /// Independent transient storage map high-water reserves.
    pub(super) transient: TransientStorageJournalLedger,
    /// Physical address population at finalization, including empty and failed transactions.
    keys: Option<Vec<Address>>,
    /// Finalized physical slots and their changed flags.
    slots: Option<StorageTransitionReceipt>,
    /// Successful nested and top-level ECMUL work, including reverted parents.
    scalar_work: u64,
    /// First incomplete observation retained even if subsequent work succeeds.
    error: Option<UnzenGuardError>,
}

impl GuardTransaction {
    /// Captures the effective raw access list before revm validation or deduplication.
    pub(crate) fn new(tx: &TxEnv) -> Self {
        let count = if tx.tx_type == 0 { 0 } else { tx.access_list.0.len() };
        let items = tx.access_list.0.iter().take(count).map(|item| {
            (
                item.address,
                item.storage_keys.iter().map(|slot| U256::from_be_slice(slot.as_slice())),
            )
        });
        Self {
            access_list: AccessListConstructionDiagnostics::capture(items, count as u64),
            ..Default::default()
        }
    }

    /// Seals the scalar selector at the provider's real success result.
    pub(crate) fn add_scalar(&mut self, units: u64) {
        if let Some(sum) = self.scalar_work.checked_add(units) {
            self.scalar_work = sum;
        } else {
            self.error.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
    }

    /// Records exactly the journal's final physical population, including on handler errors.
    fn finish(&mut self, state: &EvmState) {
        let keys = state.keys().copied().collect::<Vec<_>>();
        self.account.complete(keys.iter().copied());
        self.keys = Some(keys);
        self.slots =
            Some(StorageTransitionReceipt::capture(state.iter().flat_map(|(owner, account)| {
                account.storage.iter().map(move |(key, slot)| (*owner, *key, slot.is_changed()))
            })));
        self.account.finish();
        self.storage.finish();
        self.transient.finish();
    }
}

/// Block-lifetime collector installed only by explicit opt-in.
#[derive(Debug, Default)]
pub(crate) struct GuardCollector {
    /// Accepted execution prefix.
    committed: Prefix,
    /// Prefix that includes every finalized EVM attempt, even validation errors.
    attempted: Prefix,
    /// Number of transactions actually entering the EVM scope.
    attempts: u64,
    /// Last finalized transaction awaiting the executor's commit decision.
    pending: Option<GuardTransaction>,
}

impl GuardCollector {
    /// Merges an attempt once and defers committed accounting until executor acceptance.
    pub(crate) fn finish(
        &mut self,
        tx: Option<Box<GuardTransaction>>,
        state: &EvmState,
        valid: bool,
    ) {
        if let Some(count) = self.attempts.checked_add(1) {
            self.attempts = count;
        } else {
            self.attempted.diagnostic.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
        if let Some(mut tx) = tx {
            tx.finish(state);
            self.attempted.merge(&tx);
            self.pending = valid.then_some(*tx);
        } else {
            self.pending = None;
            self.attempted
                .diagnostic
                .get_or_insert(UnzenGuardError::InvalidInput("missing_transaction"));
        }
    }

    /// Drops only the candidate for the committed prefix; the attempt was already counted.
    pub(crate) fn discard(&mut self) {
        self.pending = None;
    }

    /// Merges the last finalized transaction once after acceptance by the ordinary executor.
    pub(crate) fn commit(&mut self) {
        if let Some(tx) = self.pending.take() {
            self.committed.merge(&tx);
        } else {
            self.committed
                .diagnostic
                .get_or_insert(UnzenGuardError::InvalidInput("missing_transaction"));
            self.attempted
                .diagnostic
                .get_or_insert(UnzenGuardError::InvalidInput("missing_transaction"));
        }
    }

    /// Reads the committed raw reserves without traversing the physical population again.
    pub(crate) fn committed(&self) -> Result<UnzenGuardReserves, UnzenGuardError> {
        self.committed.unzen_guard_reserves()
    }

    /// Reads all attempted reserves and their transaction count.
    pub(crate) fn attempted(&self) -> (Result<UnzenGuardReserves, UnzenGuardError>, u64) {
        (self.attempted.unzen_guard_reserves(), self.attempts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zk_gas::unzen_guard::{
        account_journal::AccountJournalIncompleteness,
        storage_journal::StorageJournalIncompleteness,
    };
    use reth_revm::state::Account;

    #[test]
    fn incomplete_account_journal_invalidates_otherwise_consistent_reserves() {
        let prefix = Prefix {
            account_journal: AccountJournalDiagnostics {
                physical_account_count: 1,
                max_prefix_group: 1,
                comparison_equivalents: 1,
                work_units: 1,
                completed_transactions: 1,
                incomplete: Some(AccountJournalIncompleteness::DuplicatePopulation),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            prefix.unzen_guard_reserves(),
            Err(UnzenGuardError::InvalidInput("incomplete_account_journal_work"))
        );
    }

    #[test]
    fn either_incomplete_storage_journal_invalidates_reserves() {
        let incomplete = StorageJournalDiagnostics {
            comparison_work_units_upper: 1,
            incomplete: Some(StorageJournalIncompleteness::MissingFootprint),
            ..Default::default()
        };
        for (storage_journal, transient_storage_journal) in
            [(incomplete, Default::default()), (Default::default(), incomplete)]
        {
            let prefix =
                Prefix { storage_journal, transient_storage_journal, ..Default::default() };
            assert_eq!(
                prefix.unzen_guard_reserves(),
                Err(UnzenGuardError::InvalidInput("incomplete_storage_journal_work"))
            );
        }
    }

    #[test]
    fn failed_attempts_and_discarded_transactions_have_independent_prefixes() {
        let a = Address::ZERO;
        let b = Address::with_last_byte(1);
        let mut collector = GuardCollector::default();
        let mut accepted = GuardTransaction::default();
        accepted.account.observe_opcode(0x31);
        collector.finish(
            Some(Box::new(accepted)),
            &EvmState::from_iter([(a, Account::default())]),
            true,
        );
        collector.commit();
        let committed = UnzenGuardReserves {
            account_journal_work_units: 3,
            account_cache_work_units: 2,
            ..Default::default()
        };
        assert_eq!(collector.committed(), Ok(committed));
        let mut rejected = GuardTransaction::default();
        rejected.account.observe_opcode(0x31);
        collector.finish(
            Some(Box::new(rejected)),
            &EvmState::from_iter([(a, Account::default()), (b, Account::default())]),
            false,
        );
        let attempted = UnzenGuardReserves {
            account_journal_work_units: 11,
            account_cache_work_units: 10,
            ..Default::default()
        };
        assert_eq!(collector.committed(), Ok(committed));
        assert_eq!(collector.attempted(), (Ok(attempted), 2));
        collector.discard();
        assert_eq!(collector.attempted(), (Ok(attempted), 2));
    }

    #[test]
    fn persistent_materialization_contributes_to_account_cache_budget() {
        let mut collector = GuardCollector::default();
        let mut tx = GuardTransaction::default();
        tx.storage.observe_materialization(Address::ZERO, U256::ZERO);
        collector.finish(
            Some(Box::new(tx)),
            &EvmState::from_iter([(Address::ZERO, Account::default())]),
            true,
        );
        collector.commit();
        assert_eq!(
            collector.committed(),
            Ok(UnzenGuardReserves {
                storage_journal_work_units: 1,
                account_journal_work_units: 1,
                account_cache_work_units: 3,
                ..Default::default()
            })
        );
    }

    #[test]
    fn commit_without_pending_poison_is_sticky_in_both_prefixes() {
        let error = Err(UnzenGuardError::InvalidInput("missing_transaction"));
        let mut collector = GuardCollector::default();
        collector.commit();
        assert_eq!(collector.committed(), error);
        assert_eq!(collector.attempted(), (error, 0));
        collector.finish(Some(Box::default()), &EvmState::default(), true);
        collector.commit();
        assert_eq!(collector.committed(), error);
        assert_eq!(collector.attempted(), (error, 1));
    }

    #[test]
    fn discarded_pending_transaction_cannot_be_committed() {
        let mut collector = GuardCollector::default();
        collector.finish(Some(Box::default()), &EvmState::default(), true);
        collector.discard();
        collector.commit();
        let error = Err(UnzenGuardError::InvalidInput("missing_transaction"));
        assert_eq!(collector.committed(), error);
        assert_eq!(collector.attempted(), (error, 1));
    }
}
