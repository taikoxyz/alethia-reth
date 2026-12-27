//! Stores the historical account and storage trie nodes that reth discards after each state root
//! update, so the node can serve state proofs for past blocks. Copied from OP; see README.md.

pub mod api;
pub use api::{
    BlockStateDiff, OpProofsBackfillProvider, OpProofsBackfillStore, OpProofsInitProvider,
    OpProofsProviderRO, OpProofsProviderRw, OpProofsStore, ProofWindowRange,
};

pub mod initialize;
pub use initialize::{InitializationJob, RethTrieStorageLayout};

pub mod backfill;
pub use backfill::{BackfillError, BackfillJob, DEFAULT_BACKFILL_BATCH_SIZE};

pub mod db;
pub use db::MdbxProofsStorage;

pub mod metrics;
pub use metrics::{OpProofsStorage, StorageMetrics};

pub mod proof;

pub mod provider;

pub mod cursor_factory;
pub use cursor_factory::{OpProofsHashedAccountCursorFactory, OpProofsTrieCursorFactory};

pub mod error;
pub use error::{OpProofsStorageError, OpProofsStorageResult};

/// Trim history while respecting the persisted state frontier.
mod prune;
pub use prune::{OpProofStoragePruner, OpProofStoragePrunerResult, PrunerError, PrunerOutput};

#[cfg(test)]
pub(crate) mod test_utils;
