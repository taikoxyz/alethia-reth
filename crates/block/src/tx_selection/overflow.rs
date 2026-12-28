//! Memory of transactions that overflowed the block zk gas budget during selection.
//!
//! The "Zk gas overflows" section of [`select_and_execute_pool_transactions`] describes how
//! selection uses it.
//!
//! An entry is removed only when its transaction leaves the pool ([`ZkOverflowMemory::retain`])
//! or later executes within the budget ([`ZkOverflowMemory::forget`]), so pruning against the
//! pool keeps the memory no larger than the pool. There is no eviction by size and no expiry,
//! because an expiry would let the same transactions come due again as new.
//!
//! [`select_and_execute_pool_transactions`]: super::select_and_execute_pool_transactions

use crate::config::TaikoNextBlockEnvAttributes;
use alloy_primitives::{B256, Keccak256, TxHash};
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// Transactions that overflowed the block zk gas budget, each mapped to the digest of the
/// execution state it overflowed at.
#[derive(Debug, Default)]
pub struct ZkOverflowMemory {
    /// Remembered execution-state digest for each overflowing transaction hash.
    states: Mutex<HashMap<TxHash, B256>>,
}

impl ZkOverflowMemory {
    /// Remembers that `tx` overflowed at `state`, replacing any earlier state for it.
    pub fn record(&self, tx: TxHash, state: B256) {
        self.lock().insert(tx, state);
    }

    /// Returns the state `tx` last overflowed at, if it is remembered.
    pub fn state(&self, tx: &TxHash) -> Option<B256> {
        self.lock().get(tx).copied()
    }

    /// Drops the entry for `tx`, if any.
    pub fn forget(&self, tx: &TxHash) {
        self.lock().remove(tx);
    }

    /// Keeps only the entries whose transaction hash satisfies `keep`.
    pub fn retain(&self, keep: impl Fn(&TxHash) -> bool) {
        self.lock().retain(|tx, _| keep(tx));
    }

    /// Returns the number of remembered transactions.
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.lock().len()
    }

    /// Locks the map. Every operation leaves the map consistent, so a lock poisoned by a
    /// panicking holder is recovered instead of propagated.
    fn lock(&self) -> MutexGuard<'_, HashMap<TxHash, B256>> {
        self.states.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Returns the digest of the execution state selection starts from: keccak256 over the parent hash
/// and every field of the next block's environment.
///
/// A change in any field can change what a transaction costs (`extra_data` through fee sharing, the
/// beacon root through the EIP-4788 system call), so it leads to a re-run rather than a skip.
/// Integers are encoded as 8-byte big-endian, `extra_data` is length-prefixed and the beacon root
/// is preceded by a presence byte.
pub fn selection_state_seed(parent_hash: B256, env: &TaikoNextBlockEnvAttributes) -> B256 {
    // Destructured so that a new environment field fails to compile until it is hashed here.
    let TaikoNextBlockEnvAttributes {
        timestamp,
        suggested_fee_recipient,
        prev_randao,
        gas_limit,
        extra_data,
        base_fee_per_gas,
        parent_beacon_block_root,
    } = env;

    let mut hasher = Keccak256::new();
    hasher.update(parent_hash);
    hasher.update(timestamp.to_be_bytes());
    hasher.update(suggested_fee_recipient);
    hasher.update(prev_randao);
    hasher.update(gas_limit.to_be_bytes());
    hasher.update(base_fee_per_gas.to_be_bytes());
    hasher.update((extra_data.len() as u64).to_be_bytes());
    hasher.update(extra_data);
    match parent_beacon_block_root {
        Some(root) => {
            hasher.update([1u8]);
            hasher.update(root);
        }
        None => hasher.update([0u8]),
    }
    hasher.finalize()
}

/// Returns the execution-state digest after `tx` is committed on top of `state`:
/// keccak256(`state ‖ tx`).
pub fn advance_selection_state(state: B256, tx: TxHash) -> B256 {
    let mut hasher = Keccak256::new();
    hasher.update(state);
    hasher.update(tx);
    hasher.finalize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_primitives::{Address, Bytes};

    /// Returns a distinct transaction hash for tests.
    fn tx_hash(byte: u8) -> TxHash {
        TxHash::with_last_byte(byte)
    }

    fn test_env() -> TaikoNextBlockEnvAttributes {
        TaikoNextBlockEnvAttributes {
            timestamp: 1,
            suggested_fee_recipient: Address::with_last_byte(2),
            prev_randao: B256::with_last_byte(3),
            gas_limit: 4,
            extra_data: Bytes::from_static(&[5]),
            base_fee_per_gas: 6,
            parent_beacon_block_root: Some(B256::with_last_byte(7)),
        }
    }

    #[test]
    fn state_seed_changes_with_every_input() {
        let parent = B256::with_last_byte(1);
        let env = test_env();
        let seed = selection_state_seed(parent, &env);
        assert_ne!(selection_state_seed(B256::with_last_byte(9), &env), seed);

        let changes: [fn(&mut TaikoNextBlockEnvAttributes); 8] = [
            |env| env.timestamp += 1,
            |env| env.suggested_fee_recipient = Address::with_last_byte(9),
            |env| env.prev_randao = B256::with_last_byte(9),
            |env| env.gas_limit += 1,
            |env| env.extra_data = Bytes::from_static(&[5, 0]),
            |env| env.base_fee_per_gas += 1,
            |env| env.parent_beacon_block_root = None,
            |env| env.parent_beacon_block_root = Some(B256::ZERO),
        ];
        let variants = changes.map(|change| {
            let mut env = test_env();
            change(&mut env);
            selection_state_seed(parent, &env)
        });
        for (i, variant) in variants.iter().enumerate() {
            assert_ne!(*variant, seed, "change {i} left the seed unchanged");
        }
        // A missing beacon root and a zero one are told apart.
        assert_ne!(variants[6], variants[7]);
    }

    #[test]
    fn advance_selection_state_is_order_sensitive() {
        let start = B256::with_last_byte(1);
        let a_then_b =
            advance_selection_state(advance_selection_state(start, tx_hash(2)), tx_hash(3));
        let b_then_a =
            advance_selection_state(advance_selection_state(start, tx_hash(3)), tx_hash(2));

        assert_ne!(a_then_b, b_then_a);
    }
}
