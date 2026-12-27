//! Creates Taiko executors that share the block context with the assembler.
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use alethia_reth_evm::evm::{TaikoEvm, TaikoEvmTypes};
use alloy_primitives::{B256, Bytes, U256};
use reth_ethereum_primitives::{Receipt, TransactionSigned};
use reth_evm::{BlockExecutorFactory, DynDatabase};
use reth_evm_ethereum::{EthEvmEnv, RethReceiptBuilder};

use crate::executor::TaikoBlockExecutor;
use alethia_reth_chainspec::spec::TaikoChainSpec;
use alethia_reth_evm::factory::TaikoEvmFactory;

/// Context for Taiko block execution.
#[derive(Debug, Clone)]
pub struct TaikoBlockExecutionCtx {
    /// Parent block hash.
    pub parent_hash: B256,
    /// Parent beacon block root.
    pub parent_beacon_block_root: Option<B256>,
    /// Block extra data.
    pub extra_data: Bytes,
    /// Imported-header difficulty expected after recomputing finalized block zk gas.
    pub expected_difficulty: Option<U256>,
    /// Finalized block zk gas accumulated from fully committed post Unzen transactions.
    pub finalized_block_zk_gas: Arc<AtomicU64>,
}

impl TaikoBlockExecutionCtx {
    /// Stores the finalized block zk gas value that should be written into the Unzen header.
    pub fn set_finalized_block_zk_gas(&self, zk_gas: u64) {
        self.finalized_block_zk_gas.store(zk_gas, Ordering::Relaxed);
    }

    /// Returns the finalized block zk gas accumulated from fully committed transactions.
    pub fn finalized_block_zk_gas(&self) -> u64 {
        self.finalized_block_zk_gas.load(Ordering::Relaxed)
    }
}

/// Taiko block executor factory.
#[derive(Debug, Clone, Default)]
pub struct TaikoBlockExecutorFactory {
    /// Receipt builder.
    receipt_builder: RethReceiptBuilder,
    /// Chain specification.
    spec: Arc<TaikoChainSpec>,
}

impl TaikoBlockExecutorFactory {
    /// Creates the factory for the given chain specification.
    pub fn new(spec: Arc<TaikoChainSpec>) -> Self {
        Self { receipt_builder: RethReceiptBuilder::default(), spec }
    }

    /// Exposes the receipt builder.
    pub const fn receipt_builder(&self) -> &RethReceiptBuilder {
        &self.receipt_builder
    }

    /// Exposes the chain specification.
    pub const fn spec(&self) -> &Arc<TaikoChainSpec> {
        &self.spec
    }

    /// Exposes the EVM factory.
    pub const fn evm_factory(&self) -> &TaikoEvmFactory {
        &TaikoEvmFactory
    }
}

impl BlockExecutorFactory for TaikoBlockExecutorFactory {
    /// The EVM factory used by the executor.
    type EvmFactory = TaikoEvmFactory;
    /// Execution rules and transaction format used by the Taiko EVM.
    type EvmTypes = TaikoEvmTypes;
    /// Header-dependent runtime configuration.
    type EvmEnv = EthEvmEnv<TaikoEvmTypes>;
    /// The EVM may borrow its database for the lifetime of the block.
    type Evm<'a> = TaikoEvm<'a>;
    /// Context shared between execution and header assembly.
    type ExecutionCtx<'a> = TaikoBlockExecutionCtx;
    /// Signed Ethereum transaction accepted by Taiko.
    type Transaction = TransactionSigned;
    /// Canonical typed receipt for a committed transaction.
    type Receipt = Receipt;
    /// Executor tracking this block's gas and state.
    type Executor<'a> = TaikoBlockExecutor<'a>;

    /// Reference to the EVM factory used by the executor.
    fn evm_factory(&self) -> &Self::EvmFactory {
        &TaikoEvmFactory
    }

    /// Builds an EVM over the caller's database with Taiko execution rules.
    fn evm_with_env<'a, DB>(&self, db: DB, env: Self::EvmEnv) -> Self::Evm<'a>
    where
        DB: DynDatabase + 'a,
    {
        TaikoEvmFactory.create_evm(db, env)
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
    }
}
