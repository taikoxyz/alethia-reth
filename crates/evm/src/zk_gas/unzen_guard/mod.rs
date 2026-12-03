//! Non-enforcing raw reserve observations and frozen Unzen diagnostic quotes.

/// Raw signed access-list construction observations.
mod access_list_construction;
/// Progressive physical account population.
mod account_cache;
/// Transaction-local account work.
mod account_journal;
/// Independent block prefixes and transaction scopes.
mod collector;
/// Observations for the ordinary Ethereum EVM.
mod ethereum;
/// Frozen checked profile arithmetic and public types.
mod quote;
/// Owner-qualified persistent storage observations.
mod storage_journal;
/// Progressive owner-qualified storage population.
mod storage_transition;
/// Transaction-local transient storage observations.
mod transient_journal;

use alloy_primitives::U256;
use reth_revm::{
    Database,
    context::{BlockEnv, Context, TxEnv},
    interpreter::{
        Interpreter,
        interpreter::EthInterpreter,
        interpreter_types::{InputsTr, Jumps},
    },
};

pub(crate) use collector::{GuardCollector, GuardTransaction};
pub use ethereum::{EthereumUnzenObserver, PreparedEthereumUnzenTransaction};
pub use quote::{
    UnzenGuardBreakdown, UnzenGuardError, UnzenGuardInput, UnzenGuardProfile, UnzenGuardReserves,
};

/// Controls independent observations without changing the active fork's metering or admission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UnzenGuardMode {
    /// Skip all guard allocations and observations.
    #[default]
    Disabled,
    /// Collect raw observations without applying a budget.
    Shadow,
}

/// Frozen maximum admitted work or pair count for each independent reserve component.
const WORK_BOUND: u64 = 1_000_000_000_000;
/// Domain of raw address pairs.
const ACCESS_LIST_ADDRESS_PAIR_BOUND: u64 = WORK_BOUND;
/// Domain of same-low32 storage key pairs.
const ACCESS_LIST_CONSTRUCTION_PAIR_BOUND: u64 = WORK_BOUND;
/// Domain of different-low32 storage key pairs.
const ACCESS_LIST_CONSTRUCTION_OTHER_PAIR_BOUND: u64 = WORK_BOUND;
/// Domain of progressive account cache work.
const ACCOUNT_CACHE_WORK_BOUND: u64 = WORK_BOUND;
/// Domain of account journal work.
const ACCOUNT_JOURNAL_WORK_BOUND: u64 = WORK_BOUND;
/// Domain of progressive storage transition work.
const STORAGE_TRANSITION_WORK_BOUND: u64 = WORK_BOUND;
/// Domain of combined persistent and transient storage journal work.
const STORAGE_JOURNAL_WORK_BOUND: u64 = WORK_BOUND;

/// Rejects observations above their frozen domain before exposing a raw receipt.
fn checked_selector_bound(
    field: &'static str,
    value: u64,
    bound: u64,
) -> Result<u64, UnzenGuardError> {
    if value > bound { Err(UnzenGuardError::InvalidInput(field)) } else { Ok(value) }
}

/// Warmness of the physical slot on entry to a potential persistent storage access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccessClass {
    /// The journal or effective access list already warmed this slot.
    Warm,
    /// The potential access can create an additional rollback entry.
    Cold,
}

/// Frozen potential account lookup budget for an attempted instruction.
const fn opcode_budget(opcode: u8) -> u64 {
    match opcode {
        0x31 | 0x3b | 0x3c | 0x3f | 0x47 => 2,
        0x54 | 0x55 => 4,
        0xf0 | 0xf1 | 0xf2 | 0xf4 | 0xf5 | 0xfa | 0xff => 32,
        _ => 0,
    }
}

/// Observes valid storage operands and the physical pre-step map without a database lookup.
pub(crate) fn observe_step<DB: Database, CFG>(
    tx: &mut GuardTransaction,
    interpreter: &Interpreter<EthInterpreter>,
    context: &Context<BlockEnv, TxEnv, CFG, DB>,
) {
    let opcode = interpreter.bytecode.opcode();
    if opcode_budget(opcode) != 0 {
        tx.account.observe_opcode(opcode);
    }
    if !matches!(opcode, 0x54 | 0x55 | 0x5c | 0x5d) {
        return;
    }
    let Ok(key) = interpreter.stack.peek(0) else { return };
    let store = matches!(opcode, 0x55 | 0x5d);
    let new = if store {
        let Ok(value) = interpreter.stack.peek(1) else { return };
        Some(value)
    } else {
        None
    };
    let target = interpreter.input.target_address();
    let journal = &context.journaled_state.inner;
    if matches!(opcode, 0x54 | 0x55) {
        let account = journal.state.get(&target);
        let cached = account.and_then(|a| a.storage.get(&key));
        let cold = cached.is_none_or(|slot| slot.is_cold_transaction_id(journal.transaction_id)) &&
            !journal.warm_addresses.is_storage_warm(&target, &key);
        tx.storage.observe(
            target,
            account.map(|a| a.storage.len()),
            if cold { AccessClass::Cold } else { AccessClass::Warm },
            store,
        );
        if cached.is_none() {
            tx.storage.observe_materialization(target, key);
        }
    } else {
        let slots = journal.transient_storage.get(&target);
        tx.transient.observe(target, Some(slots.map_or(0, |s| s.len())), store);
        if new.is_some_and(|value| !value.is_zero()) && slots.is_none_or(|s| !s.contains_key(&key))
        {
            tx.transient.observe_materialization(target, key);
        }
    }
}

impl GuardTransaction {
    /// Seeds only physically present persistent and transient keys from the initial journal.
    pub(crate) fn seed<DB: Database, CFG>(&mut self, context: &Context<BlockEnv, TxEnv, CFG, DB>) {
        let journal = &context.journaled_state.inner;
        for (owner, account) in &journal.state {
            for key in account.storage.keys() {
                self.storage.observe_materialization(*owner, *key);
            }
        }
        for (owner, slots) in journal.transient_storage.iter() {
            for key in slots.keys() {
                self.transient.observe_materialization(*owner, *key);
            }
        }
    }
}

/// BN254 scalar field order for the G1 multiplication precompile.
const BN254_GROUP_ORDER: U256 = U256::from_be_bytes(alloy_primitives::hex!(
    "30644e72e131a029b85045b68181585d2833e84879b9709143e1f593f0000001"
));

/// Computes reduced scalar bit length plus popcount using the precompile's right padding.
pub(crate) fn bn254_work_units(input: &[u8]) -> u64 {
    let mut encoded = [0_u8; 32];
    let scalar = input.get(64..).unwrap_or_default();
    let width = scalar.len().min(32);
    encoded[..width].copy_from_slice(&scalar[..width]);
    let scalar = U256::from_be_bytes(encoded) % BN254_GROUP_ORDER;
    scalar.bit_len() as u64 + scalar.count_ones() as u64
}
