# alethia-reth

`just ci` runs the reth pin check, the `Cargo.lock` check, fmt, clippy with doc-lint, and nextest.
`just fmt` formats with nightly rustfmt.

The checks cannot judge these:
- Doc comments state an item's purpose and contract (units, invariants, errors, side effects);
  they never restate its name.
- New logic comes with a targeted test.
- A PR description states the behavior change, the issue it addresses, and the commands run.
