# Historical proof storage

This crate comes from [Optimism's trie crate at af8db35](https://github.com/ethereum-optimism/optimism/tree/af8db35fad7263d3ba826c14d3b8ce7377d744bd/rust/op-reth/crates/trie).
The source is covered by [Optimism's MIT license](LICENSE) and [Reth's MIT license](LICENSE-MIT).

Alethia uses the MDBX store, trie cursors, historical proof provider, initialization and
backfill jobs, and pruning code. The node owns live execution and the pruning schedule, so the
OP engine module, its live test, and the background prune task are excluded. The in-memory
store, the snapshot backfill, prefetching, and resumable initialization are excluded too.
The shared storage tests live in `tests/storage.rs`.

The manifest resolves reth through the Alethia workspace. The provider accepts
`TrieInputSorted` and the proof methods use the upstream reth signatures.
Table names and codecs retain the OP proof database format. The remaining changes
adapt test fixtures, metrics wrappers, constructors, and documentation to this workspace.

When updating this copy, compare against the linked revision and retain the local API changes.
Run `cargo nextest run --locked -p reth-optimism-trie --all-features` and the node's
`etna_engine` tests. Check that a store written by the previous version can be reopened,
reorganized, and read again by that version.
