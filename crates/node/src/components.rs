//! Reth component builders for the Taiko node.
use std::{
    fmt::Debug,
    future,
    sync::{Arc, atomic::Ordering},
};

use alethia_reth_block::config::TaikoEvmConfig;
use alethia_reth_chainspec::{
    hardfork::{TaikoHardfork, TaikoHardforks},
    spec::TaikoChainSpec,
};
use alethia_reth_consensus::validation::{TaikoBeaconConsensus, TaikoBlockReader};
use alethia_reth_primitives::engine::TaikoEngineTypes;
use alloy_primitives::B256;
use futures_util::StreamExt;
use reth::{
    args::JitArgs,
    network::{EthNetworkPrimitives, NetworkHandle, PeersInfo},
    transaction_pool::{PoolTransaction, TransactionPool},
};
use reth_ethereum::{EthPrimitives, PooledTransactionVariant};
use reth_node_api::{FullNodeTypes, NodeTypes, TxTy};
use reth_node_builder::{
    BuilderContext,
    components::{ConsensusBuilder, ExecutorBuilder, NetworkBuilder, PoolBuilder},
};
use reth_node_ethereum::node::EthereumPoolBuilder;
use reth_primitives_traits::{AlloyBlockHeader, Block};
use reth_provider::{BlockReader, BlockReaderIdExt, CanonStateSubscriptions};
use tracing::info;

/// A builder for the Taiko block executor.
#[derive(Debug, Clone, Default)]
pub struct TaikoExecutorBuilder;

/// Rejects reth's `--jit` flag (present upstream since v2.4.0).
///
/// Alethia executes exclusively through the interpreter, so a JIT request fails loudly rather
/// than being silently ignored. Shared by the node's [`ExecutorBuilder`] and by CLI subcommands
/// that parse their own `JitArgs` but execute blocks outside the node builder (`re-execute`).
pub fn reject_jit_args(jit: &JitArgs) -> eyre::Result<()> {
    if jit.enabled {
        return Err(eyre::eyre!(
            "JIT compilation was requested with --jit, but alethia-reth does not support revmc JIT execution"
        ));
    }
    Ok(())
}

impl<Types, Node> ExecutorBuilder<Node> for TaikoExecutorBuilder
where
    Types: NodeTypes<
            Primitives = EthPrimitives,
            ChainSpec = TaikoChainSpec,
            Payload = TaikoEngineTypes,
        >,
    Node: FullNodeTypes<Types = Types>,
{
    /// The EVM config to use.
    type EVM = TaikoEvmConfig;

    /// Creates the EVM config, rejecting `--jit` via [`reject_jit_args`].
    fn build_evm(
        self,
        ctx: &BuilderContext<Node>,
    ) -> impl future::Future<Output = eyre::Result<Self::EVM>> + Send {
        future::ready(
            reject_jit_args(&ctx.config().jit).map(|()| TaikoEvmConfig::new(ctx.chain_spec())),
        )
    }
}

/// Uses Etna activation for the pool's Amsterdam intrinsic gas check. The Ethereum
/// hardfork stays unscheduled because it would also require block access lists.
#[derive(Debug, Default, Clone, Copy)]
pub struct TaikoPoolBuilder;

impl<Node> PoolBuilder<Node, TaikoEvmConfig> for TaikoPoolBuilder
where
    Node: FullNodeTypes<Types: NodeTypes<ChainSpec = TaikoChainSpec, Primitives = EthPrimitives>>,
{
    /// The standard Ethereum transaction pool and validator.
    type Pool = <EthereumPoolBuilder as PoolBuilder<Node, TaikoEvmConfig>>::Pool;

    /// Initializes the pool at the current tip and follows canonical changes across Etna.
    async fn build_pool(
        self,
        ctx: &BuilderContext<Node>,
        evm_config: TaikoEvmConfig,
    ) -> eyre::Result<Self::Pool> {
        let pool = EthereumPoolBuilder::default().build_pool(ctx, evm_config).await?;
        let etna = ctx.chain_spec().taiko_fork_activation(TaikoHardfork::Etna);
        let Some(activation) = etna.as_timestamp() else { return Ok(pool) };

        let validator = Arc::clone(&pool.validator().validator);
        let tracker = validator.fork_tracker();
        tracker.amsterdam.store(tracker.tip_timestamp() >= activation, Ordering::Relaxed);
        if activation == 0 {
            return Ok(pool);
        }

        let mut updates = ctx.provider().canonical_state_stream();
        ctx.task_executor().spawn_task(async move {
            let tracker = validator.fork_tracker();
            while let Some(update) = updates.next().await {
                let timestamp = match update.tip_checked() {
                    Some(tip) => tip.timestamp(),
                    None => {
                        let Ok(Some(head)) = validator.client().latest_header() else { continue };
                        head.timestamp
                    }
                };
                tracker.amsterdam.store(timestamp >= activation, Ordering::Relaxed);
            }
        });
        Ok(pool)
    }
}

/// A basic Taiko network builder service.
#[derive(Debug, Default, Clone, Copy)]
pub struct TaikoNetworkBuilder;

impl<Node, Pool> NetworkBuilder<Node, Pool> for TaikoNetworkBuilder
where
    Node: FullNodeTypes<Types: NodeTypes<ChainSpec = TaikoChainSpec, Primitives = EthPrimitives>>,
    Pool: TransactionPool<
            Transaction: PoolTransaction<
                Consensus = TxTy<Node::Types>,
                Pooled = PooledTransactionVariant,
            >,
        > + Unpin
        + 'static,
{
    /// The network built.
    type Network = NetworkHandle<EthNetworkPrimitives>;

    /// Launches the network implementation and returns the handle to it.
    async fn build_network(
        self,
        ctx: &BuilderContext<Node>,
        pool: Pool,
    ) -> eyre::Result<Self::Network> {
        let network = ctx.network_builder().await?;
        let handle = ctx.start_network(network, pool);
        info!(target: "reth::taiko::cli", enode=%handle.local_node_record(), "P2P networking initialized");
        Ok(handle)
    }
}

/// Adapter that exposes a `reth_provider::BlockReader` as a Taiko block reader.
#[derive(Debug)]
pub struct ProviderTaikoBlockReader<T>(pub T);

impl<T> TaikoBlockReader for ProviderTaikoBlockReader<T>
where
    T: BlockReader + Debug + Send + Sync,
    T::Block: Block,
{
    fn block_timestamp_by_hash(&self, hash: B256) -> Option<u64> {
        self.0.block_by_hash(hash).ok().flatten().map(|block| block.header().timestamp())
    }
}

/// A basic Taiko consensus builder.
#[derive(Debug, Default, Clone)]
pub struct TaikoConsensusBuilder;

impl<Node> ConsensusBuilder<Node> for TaikoConsensusBuilder
where
    Node: FullNodeTypes<
        Types: NodeTypes<
            Primitives = EthPrimitives,
            ChainSpec = TaikoChainSpec,
            Payload = TaikoEngineTypes,
        >,
    >,
{
    /// The consensus implementation to build.
    type Consensus = Arc<TaikoBeaconConsensus>;

    /// Creates the TaikoBeaconConsensus implementation.
    async fn build_consensus(self, ctx: &BuilderContext<Node>) -> eyre::Result<Self::Consensus> {
        let block_reader = Arc::new(ProviderTaikoBlockReader(ctx.provider().clone()));
        Ok(Arc::new(TaikoBeaconConsensus::new(ctx.chain_spec(), block_reader)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alethia_reth_chainspec::TAIKO_MAINNET;
    use reth_storage_api::noop::NoopProvider;

    #[test]
    fn taiko_executor_builder_is_zero_sized() {
        assert_eq!(std::mem::size_of::<TaikoExecutorBuilder>(), 0);
    }

    #[test]
    fn taiko_network_builder_is_zero_sized() {
        assert_eq!(std::mem::size_of::<TaikoNetworkBuilder>(), 0);
    }

    #[test]
    fn provider_reader_returns_none_for_missing_block_hash() {
        let provider = NoopProvider::<TaikoChainSpec, EthPrimitives>::new(TAIKO_MAINNET.clone());
        let reader = ProviderTaikoBlockReader(provider);
        assert_eq!(reader.block_timestamp_by_hash(B256::ZERO), None);
    }
}
