//! Transaction-local physical Account density and empirical potential-work accounting.

use super::ACCOUNT_JOURNAL_WORK_BOUND;

use alloy_primitives::Address;
use std::collections::BTreeMap;

/// Why a partial Account reserve cannot produce a trustworthy subtotal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AccountJournalIncompleteness {
    /// No physical finalized state was supplied for an observing transaction.
    MissingPopulation,
    /// More than one physical receipt was supplied for the same transaction.
    DuplicatePopulation,
    /// Opcode work arrived after its population receipt had been sealed.
    ObservationAfterPopulation,
    /// A counter, product, merge or independently declared domain overflowed.
    ArithmeticOverflow,
}

/// Additive empirical Account work; none of these values are guest hash-probe counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct AccountJournalDiagnostics {
    /// Assigned potential forward/unwind opcode budget, summed across transaction scopes.
    pub potential_query_budget: u64,
    /// Actual physical Account entries, summed per transaction rather than block-deduplicated.
    pub physical_account_count: u64,
    /// Largest first-four-network-byte population group in any finalized transaction.
    pub max_prefix_group: u64,
    /// Largest rounded twenty-byte comparison proxy C in any finalized transaction.
    pub comparison_equivalents: u64,
    /// Sum of finalized C*(Q+N), in independently priced empirical work units.
    pub work_units: u64,
    /// Number of successfully supplied population receipts.
    pub completed_transactions: u64,
    /// First sticky failure; remaining fields are only partial diagnostic values.
    pub incomplete: Option<AccountJournalIncompleteness>,
}

impl AccountJournalDiagnostics {
    /// Complete zero for a prefix that contains no observing transaction scopes.
    pub const EMPTY: Self = Self {
        potential_query_budget: 0,
        physical_account_count: 0,
        max_prefix_group: 0,
        comparison_equivalents: 0,
        work_units: 0,
        completed_transactions: 0,
        incomplete: None,
    };

    /// Atomically adds per-TX sums and high-water diagnostics, retaining the first failure.
    pub(super) fn merge(&mut self, other: Self) {
        self.incomplete = self.incomplete.or(other.incomplete);
        let next = (|| {
            Some(Self {
                potential_query_budget: self
                    .potential_query_budget
                    .checked_add(other.potential_query_budget)?,
                physical_account_count: self
                    .physical_account_count
                    .checked_add(other.physical_account_count)?,
                max_prefix_group: self.max_prefix_group.max(other.max_prefix_group),
                comparison_equivalents: self
                    .comparison_equivalents
                    .max(other.comparison_equivalents),
                work_units: self.work_units.checked_add(other.work_units)?,
                completed_transactions: self
                    .completed_transactions
                    .checked_add(other.completed_transactions)?,
                incomplete: self.incomplete,
            })
        })();
        if let Some(next) = next.filter(|d| d.work_units <= ACCOUNT_JOURNAL_WORK_BOUND) {
            *self = next;
        } else {
            self.incomplete.get_or_insert(AccountJournalIncompleteness::ArithmeticOverflow);
        }
    }
}

/// One scalar budget plus exactly one final-state population receipt; no per-step map reads.
#[derive(Debug, Default)]
pub(super) struct AccountJournalLedger {
    /// Retained partial or finalized counters for the current observing transaction.
    diagnostics: AccountJournalDiagnostics,
    /// Whether a population receipt has already been attempted, including failed captures.
    population_supplied: bool,
}

impl AccountJournalLedger {
    /// Counts an opcode attempt conservatively, including early failures and rejected steps.
    pub(super) fn observe_opcode(&mut self, opcode: u8) {
        if self.population_supplied {
            self.diagnostics
                .incomplete
                .get_or_insert(AccountJournalIncompleteness::ObservationAfterPopulation);
            return;
        }
        let budget = super::opcode_budget(opcode);
        match self.diagnostics.potential_query_budget.checked_add(budget) {
            Some(next) => self.diagnostics.potential_query_budget = next,
            None => {
                self.diagnostics
                    .incomplete
                    .get_or_insert(AccountJournalIncompleteness::ArithmeticOverflow);
            }
        }
    }

    /// Consumes distinct keys from the actual finalized EvmState, never AL/resource declarations.
    ///
    /// The runtime supplies its map-key iterator exactly once, even after handler failure.
    /// Scratch prefixes are dropped here. This trusts the standard journal append-only key
    /// lifetime; custom inspectors that delete physical keys are outside that high-water claim.
    pub(super) fn complete(&mut self, addresses: impl IntoIterator<Item = Address>) {
        if self.population_supplied {
            self.diagnostics
                .incomplete
                .get_or_insert(AccountJournalIncompleteness::DuplicatePopulation);
            return;
        }
        self.population_supplied = true;
        let result = (|| {
            let mut groups = BTreeMap::<[u8; 4], u64>::new();
            let mut n = 0_u64;
            let mut m = 0_u64;
            for address in addresses {
                n = n.checked_add(1)?;
                let prefix = [address[0], address[1], address[2], address[3]];
                let count = groups.entry(prefix).or_default();
                *count = count.checked_add(1)?;
                m = m.max(*count);
            }
            let numerator = n.checked_add(m.checked_mul(4)?)?;
            let c = numerator / 5 + u64::from(numerator % 5 != 0);
            let units = c.checked_mul(self.diagnostics.potential_query_budget.checked_add(n)?)?;
            if units > ACCOUNT_JOURNAL_WORK_BOUND {
                return None;
            }
            Some((n, m, c, units))
        })();
        match result {
            Some((n, m, c, units)) => {
                self.diagnostics.physical_account_count = n;
                self.diagnostics.max_prefix_group = m;
                self.diagnostics.comparison_equivalents = c;
                self.diagnostics.work_units = units;
                self.diagnostics.completed_transactions = 1;
            }
            None => {
                self.diagnostics
                    .incomplete
                    .get_or_insert(AccountJournalIncompleteness::ArithmeticOverflow);
            }
        }
    }

    /// Reads the finalized or partial diagnostics without changing their capture state.
    pub(super) const fn diagnostics(&self) -> AccountJournalDiagnostics {
        self.diagnostics
    }

    /// Returns a finalized receipt; absence is sticky rather than an implicit empty population.
    pub(super) fn finish(&mut self) -> AccountJournalDiagnostics {
        if !self.population_supplied {
            self.diagnostics
                .incomplete
                .get_or_insert(AccountJournalIncompleteness::MissingPopulation);
        }
        self.diagnostics
    }
}
