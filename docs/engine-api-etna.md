# Etna fork and Engine API driver guide

This guide defines alethia-reth's side of the anchorless `Etna` fork: the block rules the execution
layer enforces and the Engine API wire contract drivers use. Every built-in network leaves Etna
unscheduled (`ForkCondition::Never`). The rules follow taiko-mono's
[Etna `SPEC.md`](https://github.com/taikoxyz/taiko-mono/blob/e740a4f64ca7d30d7119142cc520184440537470/packages/protocol/docs/etna/SPEC.md)
and
[`ANCHORLESS.md`](https://github.com/taikoxyz/taiko-mono/blob/e740a4f64ca7d30d7119142cc520184440537470/packages/protocol/docs/etna/ANCHORLESS.md)
at `e740a4f64`.

## Etna wire constants

| Constant | Value |
| --- | --- |
| Block byte limit | 124,000 bytes |
| Extra data length | 29 bytes |
| Extra data byte 0 (base-fee sharing) | 100 |
| Block-start caller | `0xfffffffffffffffffffffffffffffffffffffffe` |
| Block-start selector | `0xea987592` |
| Block-start calldata length | 68 bytes |
| Block-start frame gas | 30,000,000 gas |
| Staking proxy for canonical devnet (167001) | `0x1670010000000000000000000000000000010003` |
| Parent state pruned error code | `-38100` |
| Parent state pruned error message | `cannot build on parent` |

## Block rules

Etna keeps Osaka execution, the Unzen zk-gas schedule, fee sharing, EIP-4396 base fees and strict
post-Shasta timestamp ordering. It removes the anchor transaction: no transaction position is
reserved, golden-touch transactions are ordinary, and a block may be empty. EIP-2935 and EIP-4788
run in every block. Imports execute the complete committed body.

### Header commitments

| Field                          | Non-genesis Etna rule                                                               |
| ------------------------------ | ----------------------------------------------------------------------------------- |
| `parentBeaconBlockRoot`        | Nonzero: the execution state root of the L1 block at the final `anchorBlockNumber`. |
| `extraData`                    | `[basefeeSharingPctg(1) \| generation(6) \| anchorBlockNumber(6) \| missBitmap(16)]`. |
| `withdrawalsRoot`              | The empty withdrawals root; the body carries no withdrawals.                        |
| `blobGasUsed`, `excessBlobGas` | `0`.                                                                                |
| `requestsHash`                 | `sha256("")`.                                                                       |
| `difficulty`                   | The block's zk gas (`0` for an empty block).                                        |

Offsets are zero-based: byte 0 is `basefeeSharingPctg`, bytes 1–6 `generation`, bytes 7–12
`anchorBlockNumber` and bytes 13–28 `missBitmap`. Integers are big-endian; in `missBitmap` seat s is
bit s, so seat 0 is the low bit of byte 28. The EL checks only that the root is nonzero and that
the length and first byte of `extraData` match the [Etna wire constants](#etna-wire-constants).
It decodes `generation` and `missBitmap` only for the block-start call. The Etna client derives and
checks the other fields, and provers authenticate the anchor. Shasta and Unzen headers keep the
7-byte `[basefeeSharingPctg | proposalId]` layout.
An Etna-at-genesis chain has a zero root at genesis; the Etna layout begins at block 1.

### Block-start staking call

Every non-genesis Etna block calls `onBlockStart(uint48 generation, uint128 missBitmap)` on the
chain's `EtnaStaking` proxy once, after the EIP-2935 and EIP-4788 writes and before the first
transaction.

- The calldata starts with the selector, followed by the two values from the block's `extraData`
  as 32-byte words. See the [Etna wire constants](#etna-wire-constants) for the caller, selector,
  calldata length and frame gas.
- The call has no intrinsic gas, EIP-7825 cap, fee, nonce or balance change.
- Transient storage starts empty. The caller, the proxy, active precompiles and the coinbase start
  warm; what the call touches is cold again for the first transaction.
- A revert or exceptional halt discards the call's state and keeps the block valid. A call to an
  address without code succeeds and runs no code. A node storage fault during the call is an
  internal error, never a payload status.
- The call is outside `gasUsed`, `difficulty`, receipts and `logsBloom`. Its reads enter the
  execution witness.

| Chain id                                  | `EtnaStaking` proxy address                                                       |
| ----------------------------------------- | --------------------------------------------------------------------------------- |
| 167001 (canonical devnet)                 | See [Etna wire constants](#etna-wire-constants)                                  |
| 167000 (mainnet) and 167013 (Taiko Hoodi) | None                                                                              |
| Every other chain id                      | `getConstantAddress(chainId, 10003)`: the decimal chain id, zero padding, `10003` |

`alethia-reth node` refuses to start when its final chain spec schedules Etna on a chain without an
address.

### Gas limits and base fee

Etna targets carry no 1,000,000-gas anchor reserve in `blockMetadata.gasLimit` or `taikoAuth`'s
`blockMaxGasLimit`. EIP-4396 uses the raw parent `gasLimit` and `gasUsed`. The block-time target is
the child block's: 4 seconds for every Etna block, the first included, and 2 seconds before Etna.
The builder uses the attributes' `baseFeePerGas`; import checks the EIP-4396 value.

`eth_call` and `eth_estimateGas` on an Etna block charge the 243,000 intrinsic zk gas against the
full block budget and answer `Revm error: zk gas limit exceeded` when it is exceeded.

The zk-gas rules follow taiko-mono's `zk_gas_spec.md` at `f47f1f3bd`, checked in CI against
[`zk-gas-vectors.ref`](../zk-gas-vectors.ref). Its values equal those of `ce31a49`, which SPEC.md
section 3.1 pins.

## Engine API methods

| Operation                                             | Before Etna                                                  | Etna                         |
| ----------------------------------------------------- | ------------------------------------------------------------ | ---------------------------- |
| Start a build, or set the head with `null` attributes | `engine_forkchoiceUpdatedV2` or `engine_forkchoiceUpdatedV3` | `engine_forkchoiceUpdatedV3` |
| Read a build                                          | `engine_getPayloadV2` or `engine_getPayloadV5`               | `engine_getPayloadV5`        |
| Import a payload                                      | `engine_newPayloadV2` or `engine_newPayloadV4`               | `engine_newPayloadV4`        |

V2 has no field for the Etna root, so it rejects Etna payloads and build attributes with `-38005`;
a head-only FCUv2 still works. V3, V4 and V5 follow the standard Osaka rules; Taiko activates Osaka
at Unzen, so they reject targets before Unzen.
`getPayload` checks the built block's own timestamp. An ID stays retrievable only while reth's
payload store retains it, which is until another build succeeds.

Successful Unzen builds publish L1-origin and proposal metadata. Etna builds, including
forced-inclusion singleton trials, leave those tables untouched. Non-`VALID` FCU results return
their payload status.

### Payload IDs

A pre-Etna ID uses version byte 2 and hashes no root, so a V2 request without a root keeps its
earlier ID and an FCUv3 request with the zero root gets the same one.
An Etna ID uses the same preimage plus the nonzero `parentBeaconBlockRoot`, hashed between the
withdrawals and the transaction-list hash. taiko-client-rs computes IDs with `payload_id_taiko`.

### V5 normalization and V4 import

`getPayloadV5.blockValue` carries the block's zk gas. The V4 payload carries it as
`headerDifficulty`, a required decimal JSON number:

```text
root := the root sent with the FCU that returned this payload ID
payload := getPayloadV5.executionPayload
payload.headerDifficulty := getPayloadV5.blockValue as a decimal JSON number, including 0
newPayloadV4(payload, [], root, [])
```

The payload allows exactly the 17 standard V3 properties plus `headerDifficulty`; legacy Taiko
properties such as `txHash`, `withdrawalsHash`, `taikoBlock` and `slotNumber` are rejected, even
when `null`. The transaction array is required. Both side arrays must be empty. The V5 envelope has
empty blob and request fields and does not include the root.

### Error contract

| Condition                                                                                                             | Response                            |
| --------------------------------------------------------------------------------------------------------------------- | ----------------------------------- |
| An Etna target on a V2 method, or a target before Unzen on V3, V4 or V5                                               | `-38005`                            |
| Unknown or evicted payload ID, or `getPayload` for a failed build                                                     | `-38001`                            |
| FCUv3 attributes without `withdrawals` or `parentBeaconBlockRoot`, or with `slotNumber`                               | `-38003`                            |
| `targetGasLimit`, a `blockMetadata.timestamp` other than `payloadAttributes.timestamp`, or a nonzero root before Etna | `-32602`                            |
| Invalid Etna attributes: a zero root, a bad `extraData`, or a `txList` that does not decode                           | `-32602`                            |
| Malformed V4 arguments, or an Etna payload with a zero root, withdrawals, blob gas or nonempty side arrays            | `-32602`                            |
| An Unzen payload with withdrawals, blob gas or nonempty side arrays                                                   | `INVALID`                           |
| A bad Etna `extraData` on import, a block-hash mismatch, or Etna zk-gas exhaustion/mismatch                           | `INVALID`                           |
| Unzen zk-gas exhaustion or mismatch                                                                                   | `-32603`                            |
| A block-start call that reverts, halts or finds no code                                                               | Not an error                        |
| A node storage fault during the block-start call                                                                      | `-32603`                            |
| An Etna build that fails on a parent whose state is pruned                                                            | Parent state pruned error. See [Etna wire constants](#etna-wire-constants). |
| Any other failed build, from the FCU that started it                                                                  | `-32603` (`missing payload`)        |

The parent state pruned error is definitive: the node cannot build on that parent, so the client
must halt rather than retry. `getPayload` never answers it.

### FCU attributes

Every FCU with attributes sends a `blockMetadata.timestamp` equal to `payloadAttributes.timestamp`.
FCUv3 also sends `withdrawals: []` and a `parentBeaconBlockRoot`: zero before Etna, the anchor state
root on Etna. An Etna target sends no `anchorTransaction` and includes the block's own
`blockMetadata.extraData` (Base64, as before) using the Etna header layout above.

`blockMetadata.txList` selects the build mode: present (even empty) means a given-list build, absent
means a pool build. A given list uses Ethereum's block-body encoding. On Etna it must be exactly one
complete RLP list; before Etna an undecodable list builds an empty block.

### Build modes

Every Etna build, the forced-inclusion singleton included, starts after the block-start processing
with the full gas, zk-gas and byte budgets. A left-out transaction leaves no state, receipt or fee
behind; an ordinary revert or out-of-gas is included.

- **Given list.** The list runs in order. A transaction is left out for a transaction-level reason:
  an unsupported type, the byte budget, nonce, balance, base fee, intrinsic gas, the remaining gas,
  or the zk-gas limit. On Etna the rest of the list still runs; before Etna a zk-gas overflow ends
  the list. A build of `[tx]` returns a block holding `tx` or an empty block.
- **Pool.** The builder selects by effective tip within the budgets. A transaction above the
  zk-gas limit is dropped with its sender's later nonces.

The driver owns forced inclusion and sends `[FI, ordinary…]` as a given list. Only a completed empty
build of `[FI]` alone on the same parent and attributes is skip evidence.

### Byte limit

Every Etna build keeps `rlp([header, [tx…]])` within the block byte limit in the
[Etna wire constants](#etna-wire-constants), with every transaction counted as an RLP byte string
of its EIP-2718 bytes (a legacy transaction also counts that string header). The builder reserves
room for the largest header the job can seal, so a block may stop up to 16 bytes short; it never
exceeds the bound.

## `taikoAuth` methods

`taikoAuth_txPoolContent` and `taikoAuth_txPoolContentWithMinTip` simulate under the parent's fork
rules without pre-execution system calls. On an Etna parent they drop the 2,000,000 zk-gas anchor
reserve. Results are estimates and ignore the byte limit.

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
