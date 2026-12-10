toolchain := "1.99.0"
fmt_toolchain := "nightly"
doc_lint_manifest := "--manifest-path tools/doc-lint/Cargo.toml"
doc_lint := doc_lint_manifest + " --target-dir target/doc-lint"

fmt:
  rustup toolchain install {{fmt_toolchain}} --component rustfmt && \
  cargo +{{fmt_toolchain}} fmt && \
  cargo +{{fmt_toolchain}} fmt {{doc_lint_manifest}} && \
  cargo sort --workspace --grouped

fmt-check:
  rustup toolchain install {{fmt_toolchain}} --component rustfmt && \
  { cargo +{{fmt_toolchain}} fmt --check && cargo +{{fmt_toolchain}} fmt --check {{doc_lint_manifest}}; } || \
  { echo "error: run \`just fmt\`; stable \`cargo fmt\` ignores the nightly rustfmt.toml options" >&2; exit 1; }

clippy:
  rustup toolchain install {{toolchain}} && \
  cargo +{{toolchain}} clippy --workspace --all-features --no-deps -- -D warnings -D missing_docs -D clippy::missing_docs_in_private_items && \
  cargo +{{toolchain}} test --quiet {{doc_lint}} && \
  cargo +{{toolchain}} run --quiet {{doc_lint}} -- .

clippy-fix:
  rustup toolchain install {{toolchain}} && \
  cargo +{{toolchain}} clippy --fix --workspace --all-features --no-deps --allow-dirty --allow-staged -- -D warnings

udeps:
  rustup toolchain install nightly && \
  cargo +nightly udeps --all-targets

test:
  rustup toolchain install {{toolchain}} && \
  cargo +{{toolchain}} nextest -v run \
    --workspace --all-features

# Every check CI runs on a pull request.
ci: fmt-check clippy test
  .github/scripts/check_reth_pin.sh
  cargo metadata --locked --format-version 1 > /dev/null
