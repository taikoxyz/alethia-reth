//! Per-phase timing and unique-key counts for prunes.
//!
//! Both are exported as histograms labelled by operation, phase and table, so the cost of each
//! phase can be compared per block and per unique key. Phases are timed inside the uncommitted
//! write transaction, so they leave out proof window updates and the commit, and a batch whose
//! commit then fails has still been recorded.

use std::time::{Duration, Instant};

/// Table label for the account trie tables.
pub(super) const ACCOUNT_TRIE: &str = "account_trie";
/// Table label for the storage trie tables.
pub(super) const STORAGE_TRIE: &str = "storage_trie";
/// Table label for the hashed account tables.
pub(super) const HASHED_ACCOUNTS: &str = "hashed_accounts";
/// Table label for the hashed storage tables.
pub(super) const HASHED_STORAGES: &str = "hashed_storages";

/// What a stretch of work cost the thread that did it.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Cost {
    /// Time spent.
    pub(super) duration: Duration,
    /// Major page faults: pages the thread had to wait to read from disk.
    pub(super) major_faults: u64,
}

/// Unique keys touched on one table in one phase, and what that cost.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct TableStats {
    /// Unique keys touched.
    pub(super) keys: usize,
    /// Time spent and disk reads.
    pub(super) cost: Cost,
}

/// [`TableStats`] for each of the four data types in one phase.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct PhaseStats {
    /// Work attributed to the account trie tables.
    pub(super) account_trie: TableStats,
    /// Work attributed to the storage trie tables.
    pub(super) storage_trie: TableStats,
    /// Work attributed to the hashed account tables.
    pub(super) hashed_accounts: TableStats,
    /// Work attributed to the hashed storage tables.
    pub(super) hashed_storages: TableStats,
}

impl PhaseStats {
    /// Pair each table family with its metrics label in a stable order.
    const fn tables(&self) -> [(&'static str, TableStats); 4] {
        [
            (ACCOUNT_TRIE, self.account_trie),
            (STORAGE_TRIE, self.storage_trie),
            (HASHED_ACCOUNTS, self.hashed_accounts),
            (HASHED_STORAGES, self.hashed_storages),
        ]
    }

    /// Total time spent across the four tables.
    pub(super) fn total(&self) -> Duration {
        self.tables().iter().map(|(_, stats)| stats.cost.duration).sum()
    }

    /// Total major page faults across the four tables.
    pub(super) fn major_faults(&self) -> u64 {
        self.tables().iter().map(|(_, stats)| stats.cost.major_faults).sum()
    }

    /// Records each table's duration and major page faults for `phase` of `op`.
    pub(super) fn record_cost(&self, op: &'static str, phase: &'static str) {
        for (table, stats) in self.tables() {
            let labels = [("operation", op), ("phase", phase), ("table", table)];
            record(
                "optimism_trie.storage.phase_duration_seconds",
                "Time one phase of a batch write or prune spent on one table",
                &labels,
                stats.cost.duration.as_secs_f64(),
            );
            record(
                "optimism_trie.storage.phase_major_faults",
                "Major page faults of the persistence thread in one phase of a batch write or \
                 prune, on one table",
                &labels,
                stats.cost.major_faults as f64,
            );
        }
    }

    /// Records how many unique keys `op` touched in each table's history bitmaps.
    pub(super) fn record_unique_keys(&self, op: &'static str) {
        for (table, stats) in self.tables() {
            let labels = [("operation", op), ("table", table)];
            record(
                "optimism_trie.storage.history_unique_keys",
                "Unique keys whose history bitmaps a batch write or prune touched in one table",
                &labels,
                stats.keys as f64,
            );
        }
    }
}

/// Runs `f` and returns its result and what it cost the calling thread.
pub(super) fn timed<T>(f: impl FnOnce() -> T) -> (T, Cost) {
    let faults_before = thread_major_faults();
    let start = Instant::now();
    let result = f();
    let duration = start.elapsed();
    let major_faults = thread_major_faults().saturating_sub(faults_before);
    (result, Cost { duration, major_faults })
}

/// Major page faults so far on the calling thread, or `0` where the count is unavailable.
///
/// Persistence reads the memory-mapped database, so each major fault is a page read from disk
/// that the thread waited on.
///
/// The count is only read on Linux.
#[cfg_attr(not(target_os = "linux"), allow(clippy::missing_const_for_fn))]
fn thread_major_faults() -> u64 {
    #[cfg(target_os = "linux")]
    {
        // Field 12 of `/proc/thread-self/stat`. The comm field before it may contain spaces, so
        // count fields from the closing parenthesis, which ends it.
        std::fs::read_to_string("/proc/thread-self/stat")
            .ok()
            .and_then(|stat| stat.rsplit_once(')')?.1.split_whitespace().nth(9)?.parse().ok())
            .unwrap_or(0)
    }
    #[cfg(not(target_os = "linux"))]
    0
}

/// Records `value` in the histogram `name` with `labels`. The histogram is exported with `help`
/// as its help text.
fn record(
    name: &'static str,
    help: &'static str,
    labels: &[(&'static str, &'static str)],
    value: f64,
) {
    metrics::describe_histogram!(name, help);
    metrics::histogram!(name, labels).record(value);
}

#[cfg(test)]
mod tests {
    use super::*;
    use metrics_util::debugging::DebuggingRecorder;
    use std::collections::BTreeSet;

    // A histogram is exported with help text only if it was described. One recorded without a
    // description shows up with no word on what it measures.
    #[test]
    fn every_histogram_is_recorded_with_help_text() {
        let recorder = DebuggingRecorder::new();
        let snapshotter = recorder.snapshotter();
        metrics::with_local_recorder(&recorder, || {
            let stats = PhaseStats::default();
            stats.record_cost("prune", "history");
            stats.record_unique_keys("prune");
        });

        let mut described = BTreeSet::new();
        for (key, _, help, _) in snapshotter.snapshot().into_vec() {
            let name = key.key().name().to_string();
            assert!(help.is_some_and(|help| !help.is_empty()), "{name} has no help text");
            described.insert(name);
        }
        assert_eq!(
            described.into_iter().collect::<Vec<_>>(),
            [
                "optimism_trie.storage.history_unique_keys",
                "optimism_trie.storage.phase_duration_seconds",
                "optimism_trie.storage.phase_major_faults",
            ]
        );
    }
}
