# alethia-reth

For Rust changes, run `just ci` locally before requesting review.
It checks the reth pin and `Cargo.lock`, then runs formatting checks, clippy with doc-lint, and nextest.
`just fmt` formats with nightly rustfmt.

The checks cannot judge these:
- Doc comments state an item's purpose and contract (units, invariants, errors, side effects);
  they never restate its name.
- New logic comes with a targeted test. Use deterministic data and reuse fixtures from
  `crates/chainspec/src/genesis/` when possible.
- When changing network or RPC code, verify that authentication hooks and Engine API behavior
  remain compatible with upstream reth.
- A PR description states the behavior change, the issue it addresses, and the commands run.
