# Etna fork and Engine API driver guide

This guide defines alethia-reth's side of the anchorless `Etna` fork: the block rules the execution
layer enforces and the Engine API wire contract drivers use. Every built-in network leaves Etna
unscheduled (`ForkCondition::Never`). The rules follow taiko-mono's
[Etna `SPEC.md`](https://github.com/taikoxyz/taiko-mono/blob/4984e9ced7e4de816eeb26de03ef1768083ac4f5/packages/protocol/docs/etna/SPEC.md)
and
[`ANCHORLESS.md`](https://github.com/taikoxyz/taiko-mono/blob/4984e9ced7e4de816eeb26de03ef1768083ac4f5/packages/protocol/docs/etna/ANCHORLESS.md)
at `4984e9ce`.

## Block rules

Etna activates Amsterdam execution, headers and payloads together. Unzen keeps Osaka rules.
The last Unzen block, or the genesis header on a new chain, keeps its original hash.
`SLOTNUM` returns the absolute L2 height even across a change of generation.

Etna keeps EIP-4396 base fees and strict post-Shasta timestamp ordering. It removes
zk gas metering and the anchor transaction. Golden-touch transactions are ordinary and a block
may be empty. EIP-2935 and EIP-4788 run in every block. Imports execute the complete committed body.

### Header commitments

| Field                          | Non-genesis Etna rule                                                               |
| ------------------------------ | ----------------------------------------------------------------------------------- |
| `parentBeaconBlockRoot`        | Nonzero: the execution state root of the L1 block at the final `anchorBlockNumber`. |
| `extraData`                    | 29 bytes: `[100(1) \| generation(6) \| anchorBlockNumber(6) \| missBitmap(16)]`.    |
| `withdrawalsRoot`              | The empty withdrawals root; the body carries no withdrawals.                        |
| `blobGasUsed`, `excessBlobGas` | `0`.                                                                                |
| `slotNumber`                   | The block number.                                                                   |
| `blockAccessListHash`          | Keccak-256 of the RLP-encoded EIP-7928 block access list.                            |
| `requestsHash`                 | `sha256("")`.                                                                       |
| `difficulty`                   | `0`.                                                                                |

Offsets are zero-based: byte 0 is `basefeeSharingPctg`, bytes 1–6 `generation`, bytes 7–12
`anchorBlockNumber` and bytes 13–28 `missBitmap`. Integers are big-endian; in `missBitmap` seat s is
bit s, so seat 0 is the low bit of byte 28. The EL checks only that the root is nonzero, that
`extraData` has 29 bytes and that byte 0 is 100. It decodes `generation` and `missBitmap` only for
the block-start call. The Etna client derives and checks the other fields, and provers authenticate
the anchor. Shasta and Unzen headers keep the 7-byte `[basefeeSharingPctg | proposalId]` layout.
An Etna-at-genesis chain has a zero root at genesis; the Etna layout begins at block 1.

### Block-start staking call

Every non-genesis Etna block calls `onBlockStart(uint48 generation, uint128 missBitmap)` on the
chain's `EtnaStaking` proxy once, after the EIP-2935 and EIP-4788 writes and before the first
transaction.

- The caller is `0xfffffffffffffffffffffffffffffffffffffffe`. The calldata is the selector
  `0xea987592` and the two values from the block's `extraData` as 32-byte words (68 bytes).
- Execution and state share 40,000,000 gas. The reservoir starts empty. The call has no intrinsic
  gas, EIP-7825 cap, fee, nonce or balance change.
- Transient storage starts empty. The caller, the proxy, active precompiles and the coinbase start
  warm; what the call touches is cold again for the first transaction.
- A revert or exceptional halt discards the call's state and keeps the block valid. A call to an
  address without code succeeds and runs no code. A node storage fault during the call is an
  internal error, never a payload status.
- The call is outside `gasUsed`, receipts and `logsBloom`. Its reads enter the execution witness.

| Chain id                                  | `EtnaStaking` proxy address                                                       |
| ----------------------------------------- | --------------------------------------------------------------------------------- |
| 167001 (canonical devnet)                 | `0x1670010000000000000000000000000000010003`                                      |
| 167000 (mainnet) and 167013 (Taiko Hoodi) | None                                                                              |
| Every other chain id                      | `getConstantAddress(chainId, 10003)`: the decimal chain id, zero padding, `10003` |

`alethia-reth node` refuses to start when its final chain spec schedules Etna on a chain without an
address.

### Gas limits and base fee

Etna tracks execution and state gas separately (CONS-3.1-16, EIP-8037 and EIP-7778). Both start
at zero. A transaction with gas limit `L` must fit `min(L, 2^24)` in the remaining execution budget
and all of `L` in the remaining state budget. Each budget starts at the block gas limit.

Execution gas counts the greater of pre-refund execution cost and the calldata floor. State gas
counts net state creation after refills. The header's `gasUsed` is the larger of the two block
totals. Receipts accumulate gas charged after refunds and the calldata floor. Their cumulative
gas can exceed the block gas limit. For example, a transfer creating an account costs 21,000
execution gas and 183,600 state gas. Alone it gives a header of 183,600 and a receipt of 204,600.

Etna targets carry no 1,000,000-gas anchor reserve in `blockMetadata.gasLimit` or `taikoAuth`'s
`blockMaxGasLimit`. EIP-4396 uses the raw parent `gasLimit` and `gasUsed`. The block-time target is
the child block's: 4 seconds for every Etna block, the first included, and 2 seconds before Etna.
The builder uses the attributes' `baseFeePerGas`; import checks the EIP-4396 value.

## Engine API methods

| Operation                           | Before Etna                                                  | Etna                                                         |
| ----------------------------------- | ------------------------------------------------------------ | ------------------------------------------------------------ |
| Start a build                       | `engine_forkchoiceUpdatedV2`                                 | `engine_forkchoiceUpdatedV4`                                 |
| Set the head with `null` attributes | `engine_forkchoiceUpdatedV2` or `engine_forkchoiceUpdatedV4` | `engine_forkchoiceUpdatedV2` or `engine_forkchoiceUpdatedV4` |
| Read a build                        | `engine_getPayloadV2`                                        | `engine_getPayloadV6`                                        |
| Import a payload                    | `engine_newPayloadV2`                                        | `engine_newPayloadV5`                                        |

V2 has no field for the Etna root, so it rejects Etna payloads and build attributes with `-38005`.
V4, V5 and V6 serve Etna only, so they reject earlier targets with `-38005`. `newPayloadV5` and
`getPayloadV6` use the standard Amsterdam types. FCUv4 attributes keep Taiko's `baseFeePerGas`,
`blockMetadata` and `l1Origin` (see [FCU attributes](#fcu-attributes)). A head-only FCU works on
either version for any head. On Unzen, `getPayloadV2.blockValue` carries the header difficulty (the
block's zk gas), and the `newPayloadV2` payload returns it as `headerDifficulty`.
`getPayload` checks the built block's own timestamp. An ID stays retrievable only while reth's
payload store retains it, which is until another build succeeds.

Successful Unzen builds publish L1-origin and proposal metadata. Etna builds leave those tables
untouched. Non-`VALID` FCU results return their payload status.

### Payload IDs

A pre-Etna ID uses version byte 2 and hashes no root, so a V2 request keeps its earlier ID with or
without the zero root.
For Etna, `payload_id_taiko` hashes the nonzero `parentBeaconBlockRoot`, `slotNumber` and
`targetGasLimit` in that order between the withdrawals and the transaction-list hash.
Both integers are eight-byte big-endian values.

### V5 import

An Etna import is `newPayloadV5(getPayloadV6.executionPayload, [], root, [])`, where `root` is the
one sent with the FCU that returned the payload ID: the V6 envelope does not include it. Both side
arrays must be empty. `getPayloadV6.blockValue` sums the priority fees and the full base fees
charged on receipt gas. An empty block pays zero.

The V4 execution payload carries `slotNumber` and `blockAccessList` (RLP bytes). Only the list's
hash appears in the header. To import a block from Comet or landing, rebuild it on its parent
with the exact transaction list. Compare the complete header and transactions before passing
the rebuilt payload to `newPayloadV5`. A filtered or truncated result cannot validate that block.
For `reth_newPayload` block RLP imports, supply the list alongside the block in `bal`.

[EIP-7928](https://eips.ethereum.org/EIPS/eip-7928) assigns index 0 to the block-start calls and
index 1 to the first included transaction. The list, including system accesses, is limited to
`gasLimit / 2000` items. A pool build past that limit fails. A given-list build past it still
returns the block, and `newPayloadV5` answers `INVALID`. The block's 124,000-byte limit counts the
hash and slot in the header and excludes the list itself.

The beneficiary receives all base fees and tips. Fee accounting skips the zero treasury credit.
Etna skips the EIP-7002 and EIP-7251 request calls after transactions, even for an empty block.
The list includes the treasury or either queue only if execution otherwise accesses it.

### Error contract

| Condition                                                                                                             | Response                            |
| --------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| An Etna target on a V2 method, or a target before Etna on V4, V5 or V6                                                | `-38005`                            |
| Unknown or evicted payload ID, or `getPayload` for a failed build                                                     | `-38001`                            |
| FCUv4 attributes missing `withdrawals`, `parentBeaconBlockRoot` or `slotNumber`                                       | `-38003`                            |
| Invalid or missing Etna `targetGasLimit`, inconsistent timestamps, or a nonzero root before Etna                      | `-32602`                            |
| Invalid Etna attributes: a zero root, a bad `extraData`, or a `txList` that does not decode                           | `-32602`                            |
| Malformed V5 arguments, zero root, withdrawals, blob gas or nonempty side arrays                                      | `-32602`                            |
| Bad Etna `extraData`, slot, block hash, execution commitment or access-list size on import                            | `INVALID`                           |
| Unzen zk-gas exhaustion or mismatch                                                                                   | `-32603`                            |
| A block-start call that reverts, halts or finds no code                                                               | Not an error                        |
| A node storage fault during the block-start call                                                                      | `-32603`                            |
| An Etna build that fails on a parent whose state is pruned                                                            | `-38100` (`cannot build on parent`) |
| Any other failed build, from the FCU that started it                                                                  | `-32603` (`missing payload`)        |

`-38100` is definitive: the node cannot build on that parent, so the client must halt rather than
retry. `getPayload` never answers it.

### FCU attributes

Every FCU with attributes sends a `blockMetadata.timestamp` equal to `payloadAttributes.timestamp`.
FCUv4 also sends `withdrawals: []`, the anchor state root as `parentBeaconBlockRoot`, the parent
number plus one as `slotNumber` and `blockMetadata.gasLimit` as `targetGasLimit`. Etna requires the
block's own 29-byte `blockMetadata.extraData` (Base64) and omits `anchorTransaction`.
The application checks the configured L2 block gas limit. The EL checks agreement between
the two gas limit attributes.

`blockMetadata.txList` selects the build mode: present (even empty) means a given-list build, absent
means a pool build. A given list uses Ethereum's block-body encoding. On Etna it must be exactly one
complete RLP list; before Etna an undecodable list builds an empty block.

### Build modes

Every Etna build starts after the block-start processing with the full gas and byte budgets. A
left-out transaction leaves no state, receipt or fee behind; an ordinary revert or out-of-gas is
included.

- **Given list.** The list runs in order. A transaction is left out for a transaction-level reason:
  an unsupported type, the byte budget, nonce, balance, base fee, intrinsic gas, the remaining gas,
  or, before Etna, the zk-gas limit. The rest of the list still runs, except that a zk-gas overflow
  ends it. A build of `[tx]` returns a block holding `tx` or an empty block.
- **Pool.** The builder selects by effective tip within the budgets. Before Etna, a transaction
  above the zk-gas limit is dropped with its sender's later nonces.

### Local code budget for Etna pool builds

When `blockMetadata.txList` is absent, the Etna builder budgets **64 MiB (67,108,864 bytes)**
for distinct contract code. It counts original byte lengths once per code hash, starting with
the mandatory block-start calls. Reads from reverted calls and `EXTCODESIZE` count too.
For EIP-7702 the builder counts both the replaced delegation and its replacement.
Mandatory calls always run. If they exhaust the budget, the pool can add only transactions
that need no additional code.

The builder executes each candidate before deciding whether to commit it. An exact fit is
allowed. On overflow, the builder skips the candidate and its sender's later nonces for this
selection. Other senders can still fit. The existing overflow retry allowances bound repeated
work. A transaction that exceeds 64 MiB by itself may never be picked by this builder.

This policy applies only to local transaction selection. It does not change fees, gas accounting,
RPC preselection, given-list builds, or import. A valid block from another proposer can exceed
the budget. The limit covers code bytes only and does not bound total witness size or proving cost.

### Byte limit

Every Etna build keeps `rlp([header, [tx…]])` within 124,000 bytes (`ETNA_MAX_BLOCK_BYTES`), with
every transaction counted as an RLP byte string of its EIP-2718 bytes (a legacy transaction also
counts that string header). Pool selection reserves the largest header the job can seal and may stop
up to 8 bytes short. A given-list build counts the actual encoded `gasUsed` before committing each
transaction, so BAL replay preserves a block that fills all 124,000 bytes. Both modes check the
completed block against the same limit.

## `taikoAuth` methods

`taikoAuth_txPoolContent` and `taikoAuth_txPoolContentWithMinTip` simulate under the parent's fork
rules without pre-execution system calls. Results are estimates and ignore the byte limit.

`taikoAuth_etnaStakingAddress` takes no parameters and returns the built-in `EtnaStaking` proxy
address, or `null` on a chain without one.

## Devnet flags

`--devnet-etna-timestamp <TIMESTAMP>` (`ALETHIA_RETH_DEVNET_ETNA_TIMESTAMP`) schedules Etna on
canonical Taiko devnet or a custom genesis that differs from it only in `alloc`; on any other chain
it fails startup. `0` activates Etna at genesis. A usable Etna devnet needs an `alloc` that
predeploys EIP-2935, EIP-4788, an L2 `SignalService` with `usesBeaconRoots = true` and the
`EtnaStaking` proxy, and works only with `0`. Offline commands such as `stage run` and `re-execute`
do not apply the override. `--devnet-unzen-timestamp` is unchanged and applies only to canonical devnet. A nonzero value
combined with `--devnet-etna-timestamp` fails startup.
