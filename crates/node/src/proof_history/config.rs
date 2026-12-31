//! Proof-history configuration.

use std::{path::PathBuf, time::Duration};

/// Default proof-history retention window in blocks.
pub const DEFAULT_PROOF_HISTORY_WINDOW: u64 = 1_296_000;

/// Default interval, in blocks, between proof-history consistency checks.
pub const DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL: u64 = 1024;

/// Default safety threshold for automatic proof-history pruning on startup.
///
/// Startup refuses to prune more than this many blocks (e.g. after the retention window was
/// lowered) unless the operator raises the limit explicitly, so a fat-fingered window cannot
/// silently destroy retained history.
pub const DEFAULT_PROOF_HISTORY_MAX_STARTUP_PRUNE_BLOCKS: u64 = 1000;

/// Configuration for the optional proof-history execution extension.
#[derive(Debug, Clone)]
pub struct ProofHistoryConfig {
    /// Filesystem path for the MDBX proof-history database.
    pub storage_path: PathBuf,
    /// Number of recent blocks retained in proof-history storage.
    pub window: u64,
    /// Whether empty proof-history storage waits until the finalized retention window starts and
    /// then backfills the retained window from reth changesets.
    pub backfill_window_only: bool,
    /// Wall-clock interval between proof-history prune passes.
    pub prune_interval: Duration,
    /// Block interval between proof-history consistency checks; zero disables verification.
    pub verification_interval: u64,
    /// Maximum number of blocks startup reconciliation may prune automatically.
    pub max_startup_prune_blocks: u64,
}
