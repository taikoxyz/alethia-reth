//! Creates Taiko executors that share the block context with the assembler.
use std::{
    borrow::Cow,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

use alethia_reth_evm::evm::{TaikoEvm, TaikoEvmTypes};
use alloy_consensus::Header;
use alloy_primitives::{B256, Bytes, U256};
use alloy_rpc_types_eth::Withdrawals;
use reth_chainspec::EthChainSpec;
use reth_ethereum_primitives::{Receipt, TransactionSigned};
use reth_evm::{BlockExecutorFactory, DynDatabase};
use reth_evm_ethereum::{EthEvmEnv, RethReceiptBuilder};

use crate::executor::TaikoBlockExecutor;
use alethia_reth_chainspec::spec::{TaikoChainSpec, TaikoExecutorSpec};
use alethia_reth_evm::factory::TaikoEvmFactory;

/// Context for Taiko block execution.
#[derive(Debug, Clone)]
pub struct TaikoBlockExecutionCtx<'a> {
    /// Parent block hash.
    pub parent_hash: B256,
    /// Parent beacon block root.
    pub parent_beacon_block_root: Option<B256>,
    /// Block ommers
    pub ommers: &'a [Header],
    /// Block withdrawals.
    pub withdrawals: Option<Cow<'a, Withdrawals>>,
    /// Block base fee per gas.
    pub basefee_per_gas: u64,
    /// Block extra data.
    pub extra_data: Bytes,
    /// Whether Unzen-or-later header rules (zero blob gas, empty requests hash) apply to this
    /// block.
    pub is_unzen_active: bool,
    /// Imported-header difficulty expected after recomputing finalized block zk gas.
    pub expected_difficulty: Option<U256>,
    /// Finalized block zk gas accumulated from fully committed post Unzen transactions.
    pub finalized_block_zk_gas: Arc<AtomicU64>,
}

impl<'a> TaikoBlockExecutionCtx<'a> {
    /// Stores the finalized block zk gas value that should be written into the Unzen header.
    pub fn set_finalized_block_zk_gas(&self, zk_gas: u64) {
        self.finalized_block_zk_gas.store(zk_gas, Ordering::Relaxed);
    }

    /// Returns the finalized block zk gas accumulated from fully committed transactions.
    pub fn finalized_block_zk_gas(&self) -> u64 {
        self.finalized_block_zk_gas.load(Ordering::Relaxed)
    }

    /// Returns the imported-header difficulty expected during Unzen validation, if any.
    pub fn expected_difficulty(&self) -> Option<U256> {
        self.expected_difficulty
    }
}

/// Taiko block executor factory.
#[derive(Debug, Clone, Default)]
pub struct TaikoBlockExecutorFactory<
    R = RethReceiptBuilder,
    Spec = Arc<TaikoChainSpec>,
    EvmFactory = TaikoEvmFactory,
> {
    /// Receipt builder.
    receipt_builder: R,
    /// Chain specification.
    spec: Spec,
    /// EVM factory.
    evm_factory: EvmFactory,
}

impl<R, Spec, EvmFactory> TaikoBlockExecutorFactory<R, Spec, EvmFactory> {
    /// Binds the chain rules and receipt builder to the EVM factory.
    pub const fn new(receipt_builder: R, spec: Spec, evm_factory: EvmFactory) -> Self {
        Self { receipt_builder, spec, evm_factory }
    }

    /// Exposes the receipt builder.
    pub const fn receipt_builder(&self) -> &R {
        &self.receipt_builder
    }

    /// Exposes the chain specification.
    pub const fn spec(&self) -> &Spec {
        &self.spec
    }

    /// Exposes the EVM factory.
    pub const fn evm_factory(&self) -> &EvmFactory {
        &self.evm_factory
    }
}

impl<Spec> BlockExecutorFactory
    for TaikoBlockExecutorFactory<RethReceiptBuilder, Spec, TaikoEvmFactory>
where
    Spec: TaikoExecutorSpec + EthChainSpec + Clone,
    Self: 'static,
{
    /// The EVM factory used by the executor.
    type EvmFactory = TaikoEvmFactory;
    /// Execution rules and transaction format used by the Taiko EVM.
    type EvmTypes = TaikoEvmTypes;
    /// Header-dependent runtime configuration.
    type EvmEnv = EthEvmEnv<TaikoEvmTypes>;
    /// The EVM may borrow its database for the lifetime of the block.
    type Evm<'a> = TaikoEvm<'a>;
    /// Context shared between execution and header assembly.
    type ExecutionCtx<'a> = TaikoBlockExecutionCtx<'a>;
    /// Signed Ethereum transaction accepted by Taiko.
    type Transaction = TransactionSigned;
    /// Canonical typed receipt for a committed transaction.
    type Receipt = Receipt;
    /// Executor tracking this block's gas and state.
    type Executor<'a> = TaikoBlockExecutor<'a, Spec>;

    /// Reference to the EVM factory used by the executor.
    fn evm_factory(&self) -> &Self::EvmFactory {
        &self.evm_factory
    }

    /// Builds an EVM over the caller's database with Taiko execution rules.
    fn evm_with_env<'a, DB>(&self, db: DB, env: Self::EvmEnv) -> Self::Evm<'a>
    where
        DB: DynDatabase + 'a,
    {
        self.evm_factory.create_evm(db, env)
    }

    /// Starts a new block on the supplied EVM and execution context.
    fn create_executor<'a>(
        &'a self,
        evm: Self::Evm<'a>,
        ctx: Self::ExecutionCtx<'a>,
    ) -> Self::Executor<'a>
    where
        Self: 'a,
    {
        TaikoBlockExecutor::new(evm, ctx, self.spec.clone(), self.receipt_builder)
            .with_anchor_replay()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reth_evm_ethereum::RethReceiptBuilder;
    use std::sync::Arc;

    #[test]
    fn test_taiko_block_executor_factory_creation() {
        let receipt_builder = RethReceiptBuilder::default();
        let spec = Arc::new(TaikoChainSpec::default());
        let evm_factory = TaikoEvmFactory;

        TaikoBlockExecutorFactory::new(receipt_builder, spec.clone(), evm_factory);
    }
}
