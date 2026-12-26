/// Pruning results and storage failures.
mod error;
pub use error::{OpProofStoragePrunerResult, PrunerError, PrunerOutput};

/// Window selection and deletion of obsolete history.
mod pruner;
pub use pruner::OpProofStoragePruner;

#[cfg(feature = "metrics")]
/// Counters for completed prune passes.
mod metrics;

/// Periodic scheduling and graceful shutdown.
mod task;
pub use task::OpProofStoragePrunerTask;
