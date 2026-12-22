//! Local witness code policy for Etna pool builds.

use std::collections::HashSet;

use alloy_primitives::B256;
use reth_revm::{
    State,
    state::{Account, EvmState, bytecode::eip7702::EIP7702_BYTECODE_LEN},
};

/// Inclusive cap on distinct unpadded bytecode bytes in one locally proposed block.
const CODE_BYTE_LIMIT: usize = 64 * 1024 * 1024;

/// EIP-7702 can replace or clear a delegation after loading it. In Etna it is the only
/// way to replace nonempty pre-existing code. The original snapshot can hold only its hash.
fn replaced_delegation(account: &Account) -> Option<(B256, usize)> {
    if !account.is_touched() || account.is_created() {
        return None;
    }
    let original = account.original_info();
    (original.code_hash != account.info.code_hash && !original.is_code_hash_empty_or_zero())
        .then_some((original.code_hash, EIP7702_BYTECODE_LEN))
}

/// Tracks code needed by block-start calls and accepted pool transactions.
/// Rejected candidates can warm REVM's database cache, so only seed from it once.
#[derive(Debug)]
pub struct EtnaCodeBudget {
    /// Hashes already charged to this build, shared across accounts and transactions.
    seen: HashSet<B256>,
    /// Bytes still available for new code after mandatory reads and accepted transactions.
    remaining: usize,
}

impl EtnaCodeBudget {
    /// Reserve code loaded by the mandatory calls before considering any pool transactions.
    /// Those calls cannot be skipped, even if they alone exhaust the soft budget.
    pub fn after_pre_execution<DB>(state: &State<DB>) -> Self {
        let mut budget = Self { seen: HashSet::new(), remaining: CODE_BYTE_LIMIT };
        for (&hash, code) in &state.cache.contracts {
            budget.seen.insert(hash);
            budget.remaining = budget.remaining.saturating_sub(code.len());
        }
        budget
    }

    /// Charge the candidate atomically. REVM retains read-only accounts and reads from reverted
    /// calls in the transaction state. Counting only touched accounts would miss EXTCODESIZE.
    pub(super) fn try_include(&mut self, state: &EvmState) -> bool {
        let mut remaining = self.remaining;
        let mut added = Vec::new();
        let codes = state.values().flat_map(|account| {
            let current =
                account.info.code.as_ref().map(|code| (account.info.code_hash, code.len()));
            current.into_iter().chain(replaced_delegation(account))
        });
        for (hash, len) in codes {
            if len == 0 || !self.seen.insert(hash) {
                continue;
            }
            added.push(hash);
            let Some(left) = remaining.checked_sub(len) else {
                for hash in added {
                    self.seen.remove(&hash);
                }
                return false;
            };
            remaining = left;
        }
        self.remaining = remaining;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::{Address, Bytes};
    use reth_revm::{
        db::InMemoryDB,
        state::{AccountInfo, Bytecode},
    };

    fn reads(codes: &[&[u8]]) -> EvmState {
        codes
            .iter()
            .enumerate()
            .map(|(i, bytes)| {
                let code = Bytecode::new_raw(Bytes::copy_from_slice(bytes));
                (Address::with_last_byte(i as u8), AccountInfo::from_bytecode(code).into())
            })
            .collect()
    }

    #[test]
    fn block_start_and_repeated_reads_use_unpadded_lengths_once() {
        let mut state = State::builder().with_database(InMemoryDB::default()).build();
        let system = Bytecode::new_raw(Bytes::from_static(&[0x60, 1, 0]));
        state.cache.contracts.insert(system.hash_slow(), system);
        let mut budget = EtnaCodeBudget::after_pre_execution(&state);
        assert_eq!(budget.remaining, 67_108_864 - 3);
        let tx = reads(&[&[0x60, 1, 0], &[0x7f], &[0x7f], &[]]);
        assert!(budget.try_include(&tx));
        assert!(budget.try_include(&tx));
        assert_eq!(budget.remaining, 67_108_864 - 4);
    }

    #[test]
    fn clearing_a_delegation_still_charges_the_original_code() {
        let code = Bytecode::new_eip7702(Address::with_last_byte(1));
        let original = AccountInfo::default().with_code_hash(code.hash_slow());
        let mut account = Account::from(original);
        account.mark_touch();
        account.info.set_code(Bytecode::default());
        let mut tx = EvmState::default();
        tx.insert(Address::ZERO, account);
        let mut budget = EtnaCodeBudget { remaining: 22, seen: HashSet::new() };
        assert!(!budget.try_include(&tx));
        budget.remaining = 23;
        assert!(budget.try_include(&tx));
        assert_eq!(budget.remaining, 0);
    }

    #[test]
    fn one_byte_over_discards_all_new_hashes_and_exact_fit_still_commits() {
        let mut budget = EtnaCodeBudget { remaining: 4, seen: HashSet::new() };
        assert!(budget.try_include(&reads(&[&[0]])));
        let over = reads(&[&[0], &[1, 2], &[3, 4]]);
        assert!(!budget.try_include(&over));
        assert!(!budget.try_include(&over));
        assert!(budget.try_include(&reads(&[&[1, 2], &[5]])));
        assert!(budget.try_include(&reads(&[&[0], &[5]])));
        assert!(!budget.try_include(&reads(&[&[6]])));
    }
}
