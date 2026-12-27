/// Pruning results and storage failures.
mod error;
pub use error::{OpProofStoragePrunerResult, PrunerError, PrunerOutput};

/// Window selection and deletion of obsolete history.
mod pruner;
pub use pruner::OpProofStoragePruner;

/// Counters for completed prune passes.
mod metrics;
