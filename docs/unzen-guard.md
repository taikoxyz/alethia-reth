# Unzen guard block quotes

## Compile-time configuration

The `unzen-guard` Cargo feature is off by default in `alethia-reth-evm` and
`alethia-reth-block`. The block feature forwards to the EVM feature. The
`prover` feature independently exposes the ordinary derived-block API. Enable
`prover` and `unzen-guard` together for the diagnostic derived-block APIs and
their receipt fields. An EVM-only collector can enable `alethia-reth-evm`'s
`unzen-guard` feature directly.

Feature-off builds use the ordinary frame and opcode metering paths with no
guard callbacks, collector fields, or guard receipt fields. Feature-on builds
start in `Disabled` mode and collect only when a caller requests `Shadow`.
System calls stay outside the collection scope. The feature controls
observability independently of the fork meter and the quote arithmetic.
An ordinary block executor clears any previous guard scope on the EVM it
receives, including when a downstream consumer enables only the EVM feature.

### Implementation and verification

1. Check the EVM feature resolved from the block crate with `prover,serde`,
   then with `prover,serde,unzen-guard`. The guard should resolve only with the
   explicit opt-in.
2. Compile out transaction, inspector, and frame observation hooks. Share the
   opcode execution and charge body across builds. Keep the direct revm path
   for feature-off frames without a meter.
3. Share block initialization and derived-block execution across ordinary
   and diagnostic entry points. Preserve the committed and attempted prefixes,
   the fresh-meter callback, and the explicit missing-meter receipt errors.
4. Run the focused EVM and block tests and lints with the feature off and on.
   Check ordinary prover compilation with default features off and keep the
   existing zk gas vectors and guard receipt tests in CI.
   The independent consumer under `.github/tests/unzen-guard-scope` exercises
   ordinary block construction with only the EVM guard feature enabled.

## Collection and pricing

The prover helper `execute_derived_block_with_unzen_guard` accepts
`UnzenGuardMode::Shadow` to collect raw observations. The default constructor
uses `Disabled` and allocates no observation ledger. Collection errors appear
in the diagnostic receipts. Transaction admission and header difficulty use the
ordinary fork meter. The explicit
`execute_derived_block_with_unzen_guard_and_meter` hook can override that
fresh meter's schedule before system calls and transactions; an override can
change candidate selection and must be identified as a separate execution
profile. Calling the ordinary helper leaves the active fork schedule unchanged.

Each quote is in PGU-equivalent units. Convert the committed raw Unzen score
with `ceil(raw_unzen * 33858680912 / 8514368607)`, then add the integer reserves
below. Sum the already-rounded block totals for a proposal. The frozen
experimental reference is commit `661e2da5219d104bf79990d0a2f0d9958a388be3`.

| Raw observation | PGU-equivalent per unit |
| --- | ---: |
| Successful ECMUL reduced scalar bit length plus popcount | 572936 |
| Effective access-list address item | 8192 |
| Raw storage key occurrence | 913612 for linear-key, 0 for pair-aware |
| Key pair under one owner sharing low 32 bits | 384 |
| Other key pair under one owner | 96 |
| Raw address item pair | 128 |
| Persistent and transient storage journal work | 384 |
| Account journal work | 128 |
| Progressive account-cache work | 128 |
| Progressive storage-transition work | 384 |

Raw list pairs are formed within each transaction before deduplication.
Account and storage journal work uses physical populations and potential
lookup counts. Cache and transition work use separate progressive populations
for the committed and attempted block prefixes. These are empirical work
estimates. Successful ECMUL work survives enclosing EVM reverts. Synthetic
inspector results and system calls contribute no observations.

The attempted receipt includes execution that entered the EVM and was then
discarded, including invalid nonce or a failed executor commit predicate.
Native or intrinsic budget rejections before the EVM bracket do not enter that
scope. Only the committed receipt pairs with the committed raw Unzen total.
Both receipt fields are absent when disabled. In shadow mode any required but
unavailable observation makes its receipt an explicit error. In particular,
the block executor and derived-block helpers return
`InvalidInput("missing_zk_gas_meter")` for the committed receipt and the
separate attempted receipt when execution has no fork meter, including an
empty block. The attempted count remains available. The EVM raw reserve
collector remains usable independently on pre-Unzen forks, including SHASTA;
those counters alone cannot supply a missing raw Unzen score. The existing raw
`finalized_block_zk_gas: u64` field keeps its legacy zero when no meter exists,
so it is usable for a quote only alongside a valid
receipt from the requested execution profile. Never replace missing or failed
receipts with `UnzenGuardReserves::default()`; that value represents a known
empty observation, not unavailable data.

## Ethereum workload benchmarks

With the EVM crate's `unzen-guard` feature, install a fresh
`zk_gas::unzen_guard::EthereumUnzenObserver` as the sole inspector in the stock Alloy
`EthEvmFactory::create_evm_with_inspector` for each block. The observer
measures the work of the Ethereum handler with the frozen Unzen tariffs.
The intended benchmark covers Cancun through Osaka. Prices are
counterfactual on Ethereum, and total work depends on the active Ethereum fork.

Bracket each included signed transaction, including transactions that revert or halt.

1. Call `EthereumUnzenObserver::prepare(&tx_env, evm.ctx())` with the exact
   decoded transaction environment before executing it. Pass the returned value
   to `evm.inspector_mut().start(prepared)` to charge the fixed Unzen intrinsic.
2. Execute the transaction using the normal Ethereum block executor. Call
   `evm.inspector_mut().finish(&result.state)` with the canonical finalized
   state before the executor consumes it.
3. After the executor commits that transaction, call `evm.inspector_mut().commit()`.
   Run pre-block and post-block system transitions outside this bracket.
4. Once canonical block verification succeeds, use `observer.report()?` as
   the common input to `UnzenGuardProfile::LinearKey.quote_block(input)` and
   `UnzenGuardProfile::PairAware.quote_block(input)`. Preserve failures as
   unavailable observations. Discard the observer when block execution aborts.

Raw accumulation uses checked `u64` arithmetic across the block. Crossing
100 million raw units is observable. A diagnostic overflow leaves the Ethereum
transaction outcome, logs, gas, and changeset intact.
