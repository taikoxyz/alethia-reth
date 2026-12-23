//! Stateless, hash-addressed witness transport for the proof-history debug API.
//! Each result wraps a single binary RLP list in standard padded base64 for JSON-RPC.

use alloy_primitives::{B256, Bytes, keccak256};
use alloy_rlp::{Encodable, Header, RlpEncodable};
use alloy_rpc_types_debug::ExecutionWitness;
use base64::{Engine, engine::general_purpose::STANDARD};
use jsonrpsee_types::{ErrorObject, error::OVERSIZED_RESPONSE_CODE};
use reth_rpc_eth_types::EthApiError;
use std::collections::BTreeSet;

/// Maximum binary code page size in bytes, including RLP framing.
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
/// Limit reads independently of the byte budget, including for very small contracts.
const MAX_HASHES: usize = 256;
/// EIP-1474 "resource unavailable", distinct from the code for an unknown block.
const MISSING_CODE_ERROR: i32 = -32002;

/// Reports a permanent size failure with the code of an oversized JSON-RPC response.
fn oversized(message: &'static str) -> EthApiError {
    EthApiError::other(ErrorObject::borrowed(OVERSIZED_RESPONSE_CODE, message, None))
}

/// The field order defines the V1 RLP wire format. All list elements are byte strings.
#[derive(RlpEncodable)]
struct Manifest {
    /// Hash of the block replayed to produce this witness.
    block_hash: B256,
    /// Hash of the parent whose state was used to replay the block.
    parent_hash: B256,
    /// Ancestor headers, each carried as its original RLP bytes.
    headers: Vec<Bytes>,
    /// Canonical trie node preimages required for execution.
    state: Vec<Bytes>,
    /// Unhashed account and storage keys from the canonical execution record.
    keys: Vec<Bytes>,
    /// Keccak digests of nonempty codes in canonical witness order.
    code_hashes: Vec<B256>,
}

/// Replaces the canonical code list with references while preserving every other witness field.
/// Only the RPC server's response limit bounds the size, so the operator controls it.
pub(super) fn manifest(block_hash: B256, parent_hash: B256, witness: ExecutionWitness) -> String {
    let ExecutionWitness { headers, state, keys, codes } = witness;
    let manifest = Manifest {
        block_hash,
        parent_hash,
        headers,
        state,
        keys,
        code_hashes: codes.into_iter().map(keccak256).collect(),
    };
    STANDARD.encode(alloy_rlp::encode(manifest))
}

/// Reject malformed page requests before acquiring a permit or opening a state snapshot.
pub(super) fn validate_hashes(hashes: &[B256]) -> Result<(), EthApiError> {
    if !(1..=MAX_HASHES).contains(&hashes.len()) {
        return Err(EthApiError::InvalidParams("expected 1 to 256 code hashes".into()));
    }
    if hashes.iter().collect::<BTreeSet<_>>().len() != hashes.len() {
        return Err(EthApiError::InvalidParams("duplicate code hash".into()));
    }
    Ok(())
}

/// Encodes the longest complete prefix of the requested preimages that fits a page.
/// A successful response always advances the caller by at least one hash.
pub(super) fn codes(
    hashes: &[B256],
    mut lookup: impl FnMut(&B256) -> Result<Option<Bytes>, EthApiError>,
) -> Result<String, EthApiError> {
    let mut page = Vec::with_capacity(hashes.len());
    let mut payload_length = 0;
    for hash in hashes {
        let code = lookup(hash)?.filter(|bytes| !bytes.is_empty()).ok_or_else(|| {
            let message = format!("missing witness code for {hash}");
            EthApiError::other(ErrorObject::owned(MISSING_CODE_ERROR, message, None::<()>))
        })?;
        let next = Header { list: true, payload_length: payload_length + code.length() };
        if next.length_with_payload() > MAX_PAGE_BYTES {
            break;
        }
        if keccak256(&code) != *hash {
            return Err(EthApiError::EvmCustom(format!("witness code hash mismatch for {hash}")));
        }
        page.push(code);
        payload_length = next.payload_length;
    }
    if page.is_empty() {
        return Err(oversized("witness code exceeds 4 MiB page"));
    }
    Ok(STANDARD.encode(alloy_rlp::encode(page)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy_rlp::decode_exact;
    use jsonrpsee_core::server::{MethodResponse, ResponsePayload};
    use jsonrpsee_types::{Id, error::INTERNAL_ERROR_CODE};
    use reth_node_core::args::RpcServerArgs;
    use reth_rpc_builder::config::RethRpcServerConfig;

    /// Returns the JSON-RPC code a client sees for a failed request.
    fn code(result: Result<String, EthApiError>) -> i32 {
        ErrorObject::from(result.unwrap_err()).code()
    }

    #[test]
    fn manifest_carries_header_bytes_and_hashes_instead_of_code() {
        let block = B256::repeat_byte(1);
        let parent = B256::repeat_byte(2);
        let witness = ExecutionWitness {
            headers: vec![Bytes::from_static(&[0xc0])],
            state: vec![Bytes::from_static(&[0x12])],
            keys: vec![Bytes::from_static(&[0x34])],
            codes: vec![Bytes::from(vec![0x56; 24 * 1024])],
        };
        let raw = STANDARD.decode(manifest(block, parent, witness)).unwrap();
        let mut expected = vec![0xf8, 0x6b, 0xa0];
        expected.extend_from_slice(block.as_slice());
        expected.push(0xa0);
        expected.extend_from_slice(parent.as_slice());
        expected.extend_from_slice(&[0xc2, 0x81, 0xc0, 0xc1, 0x12, 0xc1, 0x34, 0xe1, 0xa0]);
        expected.extend_from_slice(keccak256(vec![0x56; 24 * 1024]).as_slice());
        assert_eq!(raw, expected);
    }

    #[test]
    fn only_the_server_response_limit_bounds_the_manifest() {
        const SIZE: usize = 32 * 1024 * 1024;
        let state = vec![Bytes::from(vec![0; SIZE])];
        let result =
            manifest(B256::ZERO, B256::ZERO, ExecutionWitness { state, ..Default::default() });
        // The server builds each response with this function and its configured limit.
        let error_code = |limit| {
            let payload = ResponsePayload::success_borrowed(&result);
            MethodResponse::response(Id::Null, payload, limit).as_error_code()
        };
        let default_limit = RpcServerArgs::default().rpc_max_response_size_bytes() as usize;
        assert_eq!(error_code(default_limit), None);
        assert_eq!(error_code(SIZE), Some(-32008));
    }

    #[test]
    fn page_request_rejects_empty_duplicate_and_excess_hashes() {
        let mut hashes: Vec<_> = (0..=255).map(B256::with_last_byte).collect();
        validate_hashes(&hashes).unwrap();
        hashes.push(B256::repeat_byte(1));
        for invalid in [&[][..], &[B256::ZERO, B256::ZERO], hashes.as_slice()] {
            assert!(matches!(validate_hashes(invalid), Err(EthApiError::InvalidParams(_))));
        }
    }

    #[test]
    fn page_fails_on_missing_empty_or_mismatched_code() {
        let valid = Bytes::from_static(&[0x60, 0x00]);
        let hashes = [keccak256(&valid), keccak256([0x01])];
        for (invalid, expected) in [
            (None, -32002),
            (Some(Bytes::new()), -32002),
            (Some(valid.clone()), INTERNAL_ERROR_CODE),
        ] {
            let result = codes(&hashes, |hash| {
                Ok(if *hash == hashes[0] { Some(valid.clone()) } else { invalid.clone() })
            });
            assert_eq!(code(result), expected);
        }
        assert_eq!(code(codes(&[keccak256([])], |_| Ok(Some(Bytes::new())))), -32002);
    }

    #[test]
    fn page_budget_includes_list_and_byte_string_headers() {
        // Both the byte string and the outer list have a four-byte header at this size.
        let full = Bytes::from(vec![0x42; MAX_PAGE_BYTES - 8]);
        let tail = Bytes::from_static(&[0x00]);
        let hashes = [keccak256(&full), keccak256(&tail)];
        let lookup =
            |hash: &B256| Ok(Some(if *hash == hashes[0] { full.clone() } else { tail.clone() }));
        let encoded = STANDARD.decode(codes(&hashes, lookup).unwrap()).unwrap();
        assert_eq!(encoded.len(), MAX_PAGE_BYTES);
        let first: Vec<Bytes> = decode_exact(&encoded).unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0], full);
        let next = STANDARD.decode(codes(&hashes[first.len()..], lookup).unwrap()).unwrap();
        assert_eq!(decode_exact::<Vec<Bytes>>(&next).unwrap(), [tail]);

        let oversized = Bytes::from(vec![0x42; MAX_PAGE_BYTES - 7]);
        assert_eq!(code(codes(&[keccak256(&oversized)], |_| Ok(Some(oversized.clone())))), -32008);
    }
}
