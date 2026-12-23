# Paged execution witnesses

Enable `--proofs-history` and the `debug` namespace on a trusted RPC endpoint.
The two V1 methods use the same proof-history providers and concurrency limit
as `debug_executionWitnessByBlockHash`. Existing witness methods still accept
their original arguments and return JSON objects.

Use these methods when the code in a block would make one JSON witness too
large. The node replays the block once for the manifest. Code requests read
by hash without replaying the block or retaining a cursor on the server.

## Get the manifest

Call `debug_executionWitnessManifestV1` with one parameter, the block hash as
a 32-byte hex string. Decode the result string as standard padded Base64,
then decode exactly one RLP list with these fields in order.

| Field | RLP value |
| --- | --- |
| `blockHash` | 32 bytes identifying the requested block |
| `parentHash` | 32 bytes identifying the parent used for replay |
| `headers` | List of byte strings, each containing an RLP header |
| `state` | List of trie node preimages as byte strings |
| `keys` | List of unhashed account and storage keys as byte strings |
| `codeHashes` | List of 32-byte Keccak-256 hashes in canonical witness code order |

The manifest corresponds to `debug_executionWitnessByBlockHash(blockHash, "canonical")`.
Check the block and parent against the expected header. Preserve header order.
State and key order can vary across replays.

Only the RPC server's response limit bounds the manifest size. The operator
sets it in MiB with `--rpc.max-response-size`. Base64 makes the response a
third larger than the binary manifest, so the default of 160 MiB carries about
120 MiB of RLP. A larger manifest fails with `-32008` until the operator raises
the flag. Set your client's own response limit to match.

## Fetch missing code

Call `debug_executionWitnessCodesV1` with the **executed block hash** and
an array of 1 to 256 distinct code hashes. Encode all hashes as 32-byte hex
strings. The executed block's state can include code created by the block.
The provider looks up code by content hash. A successful lookup alone does
not establish that a particular account used the code.

Decode the result string as standard padded Base64 and then as one RLP list
of raw code byte strings. Each response covers a nonempty prefix of the
requested hashes, up to 4 MiB including RLP framing. Base64 adds about a third
to the binary size. The RPC server's response limit also applies.

1. Skip hashes with a locally verified preimage. Request up to 256 remaining
   hashes in order using the same block hash for every page.
2. Require a nonempty result no longer than the submitted list. Verify each
   code's Keccak-256 against the corresponding hash before caching it.
3. Advance by the number of codes **returned**. Repeat until every hash has a
   verified preimage. Reconstruct the code list in manifest order.

Never replace a missing preimage with empty code. The methods use
these JSON-RPC error codes:

| Code | Cause |
| --- | --- |
| `-32001` | The block is unknown |
| `-32002` | The node has no code for a requested hash |
| `-32008` | The response exceeds the RPC server's limit, or a single code exceeds the 4 MiB page |
| `-32601` | The node does not serve paged witnesses |
| `-32602` | The parameters are invalid, such as an empty or duplicate hash list |

Other codes report node failures, such as unavailable state. On a temporary
failure, retry with the same block hash and the outstanding hashes. If the
target block changes, get a new manifest.

Repeating the same request does not clear `-32008`. The fix depends on what is
too large:

- **The manifest exceeds the server's response limit.** Ask the operator to
  raise `--rpc.max-response-size`.
- **A code page exceeds the server's response limit.** Request fewer hashes. If
  a single hash still fails, ask the operator to raise the limit. Every page
  fits a limit of 6 MiB or more.
- **A single code exceeds the 4 MiB page.** The page limit is fixed, so raising
  the server's limit does not help.
