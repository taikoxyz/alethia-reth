//! Taiko `eth` and `taikoAuth` namespace RPC extensions.
/// Authenticated Taiko RPC methods and tx-pool helpers.
pub mod auth;
pub mod error;
#[allow(clippy::module_inception)]
pub mod eth;
pub mod proofs;

#[cfg(test)]
mod tests {
    use alloy_eips::BlockId;
    use alloy_primitives::Address;
    use alloy_rpc_types_eth::EIP1186AccountProofResponse;
    use alloy_serde::JsonStorageKey;
    use jsonrpsee::core::RpcResult;

    use super::proofs::TaikoEthProofApiServer;

    struct EmptyProofApi;

    impl TaikoEthProofApiServer for EmptyProofApi {
        async fn get_proof(
            &self,
            _address: Address,
            _keys: Vec<JsonStorageKey>,
            _block_id: Option<BlockId>,
        ) -> RpcResult<EIP1186AccountProofResponse> {
            unreachable!("method registration test does not execute the handler")
        }
    }

    #[test]
    fn proof_history_eth_api_registers_get_proof_method() {
        let module = EmptyProofApi.into_rpc();

        assert!(module.method_names().any(|method| method == "eth_getProof"));
    }
}
