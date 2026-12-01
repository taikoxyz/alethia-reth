# Unzen guard block quotes

The prover helper `execute_derived_block_with_unzen_guard` accepts
`UnzenGuardMode::Shadow` to collect raw observations. The default constructor
uses `Disabled` and allocates no observation ledger. Collection errors appear
in the diagnostic receipts. Transaction admission and header difficulty use the
ordinary fork meter.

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
unavailable observation makes its receipt an explicit error.
