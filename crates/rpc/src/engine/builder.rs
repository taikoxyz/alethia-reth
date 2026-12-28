//! Builder wiring for Taiko engine RPC module construction.
use alloy_rpc_types_engine::ClientVersionV1;
use reth::payload::PayloadStore;
use reth_node_api::{AddOnsContext, FullNodeComponents, NodeTypes};
use reth_node_builder::rpc::{EngineApiBuilder, PayloadValidatorBuilder};
use reth_node_core::version::{CLIENT_CODE, version_metadata};
use reth_rpc::EngineApi;

use alethia_reth_block::config::TaikoEvmConfig;
use alethia_reth_chainspec::spec::TaikoChainSpec;
use alethia_reth_primitives::engine::TaikoEngineTypes;
use reth_ethereum::EthPrimitives;

use crate::engine::{
    api::{TaikoEngineApi, taiko_engine_capabilities},
    validator::TaikoEngineValidatorBuilder,
};

/// Builds the [`TaikoEngineApi`] served on the authenticated engine endpoint.
#[derive(Debug, Default)]
pub struct TaikoEngineApiBuilder;

impl<N> EngineApiBuilder<N> for TaikoEngineApiBuilder
where
    N: FullNodeComponents<Evm = TaikoEvmConfig>,
    N::Types: NodeTypes<
            Primitives = EthPrimitives,
            ChainSpec = TaikoChainSpec,
            Payload = TaikoEngineTypes,
        >,
{
    /// The engine API RPC module.
    type EngineApi = TaikoEngineApi<N::Provider, N::Pool>;

    /// Builds the engine API instance given the provided [`AddOnsContext`].
    async fn build_engine_api(self, ctx: &AddOnsContext<'_, N>) -> eyre::Result<Self::EngineApi> {
        let engine_validator = TaikoEngineValidatorBuilder.build(ctx).await?;
        let client = ClientVersionV1 {
            code: CLIENT_CODE,
            name: version_metadata().name_client.to_string(),
            version: version_metadata().cargo_pkg_version.to_string(),
            commit: version_metadata().vergen_git_sha.to_string(),
        };
        let inner_engine_api = EngineApi::new(
            ctx.node.provider().clone(),
            ctx.config.chain.clone(),
            ctx.beacon_engine_handle.clone(),
            PayloadStore::new(ctx.node.payload_builder_handle().clone()),
            ctx.node.pool().clone(),
            ctx.node.task_executor().clone(),
            client,
            taiko_engine_capabilities(),
            engine_validator,
            ctx.config.engine.accept_execution_requests_hash,
            ctx.node.network().clone(),
        );

        Ok(TaikoEngineApi::new(
            inner_engine_api,
            ctx.node.provider().clone(),
            PayloadStore::new(ctx.node.payload_builder_handle().clone()),
        ))
    }
}
