//! Block execution for provers and builds without reth's standard-library executor.

use alloy_eips::eip7928::BlockAccessList;
use evm2::{
    block::BundleSource,
    evm::{CacheDB, Db},
};
use reth_ethereum_primitives::{Block, EthPrimitives, Receipt};
use reth_evm::{
    BlockExecutionError, BlockExecutor, BlockExecutorFactory, BundleState, ConfigureEvm, Database,
    Executor, StateUpdate,
};
use reth_execution_types::BlockExecutionResult;
use reth_primitives_traits::RecoveredBlock;

use crate::config::TaikoEvmConfig;

/// Bridges the witness-backed database and Taiko's normal per-block executor.
pub(crate) struct GuestExecutor<'a, DB: Database> {
    /// Selects the fork and initializes the block context for each header.
    config: &'a TaikoEvmConfig,
    /// Successful earlier blocks are visible to the next block in a batch.
    db: CacheDB<Db<DB>>,
    /// Cumulative writes returned to the prover for state root calculation.
    state: BundleState,
    /// Access list of the last successful block, if requested and not yet taken.
    bal: Option<BlockAccessList>,
}

impl<'a, DB: Database> GuestExecutor<'a, DB> {
    /// Starts execution with an empty overlay on the witnessed parent state.
    pub(crate) fn new(config: &'a TaikoEvmConfig, db: DB) -> Self {
        Self { config, db: CacheDB::new(Db::new(db)), state: BundleState::default(), bal: None }
    }

    /// Extends the batch only after the entire block succeeds. The hook observes writes
    /// during execution, even if a later transaction or header check fails.
    fn execute_block(
        &mut self,
        block: &RecoveredBlock<Block>,
        hook: Option<impl FnMut(StateUpdate) + Send + 'static>,
    ) -> Result<BlockExecutionResult<Receipt>, BlockExecutionError> {
        let env = self.config.evm_env(block.header()).map_err(BlockExecutionError::other)?;
        let ctx = self
            .config
            .context_for_block(block.sealed_block())
            .map_err(BlockExecutionError::other)?;
        let factory = &self.config.executor_factory;
        let evm = factory.evm_with_env(&mut self.db, env);
        let mut executor = factory.create_executor(evm, ctx);
        if block.header().block_access_list_hash.is_some() {
            executor.enable_block_access_list_builder();
        }
        let filter_legacy = cfg!(feature = "prover") && hook.is_some();
        if let Some(hook) = hook {
            executor.set_state_hook(hook);
        }
        executor.execute_block_transactions(block.transactions_recovered(), filter_legacy)?;
        let (output, bal) = executor.finish_with_block_access_list()?;
        self.bal = bal;
        self.db.commit_source(&BundleSource(&output.state));
        self.state.extend(output.state);
        Ok(output.result)
    }
}

impl<DB: Database> Executor<DB> for GuestExecutor<'_, DB> {
    /// Ethereum-format blocks and receipts shared by the node and prover.
    type Primitives = EthPrimitives;
    /// Propagates the same validation and internal failures as the node.
    type Error = BlockExecutionError;

    /// Commits a block without streaming intermediate updates.
    fn execute_one(
        &mut self,
        block: &RecoveredBlock<Block>,
    ) -> Result<BlockExecutionResult<Receipt>, Self::Error> {
        self.execute_block(block, None::<fn(StateUpdate)>)
    }

    /// Prover hooks observe accepted legacy candidates. Committed Etna blocks remain strict.
    fn execute_one_with_state_hook<F: FnMut(StateUpdate) + Send + 'static>(
        &mut self,
        block: &RecoveredBlock<Block>,
        hook: F,
    ) -> Result<BlockExecutionResult<Receipt>, Self::Error> {
        self.execute_block(block, Some(hook))
    }

    /// Estimates the size of the accumulated bundle.
    fn size_hint(&self) -> usize {
        self.state.size_hint()
    }

    /// Returns the complete state changes of the accepted blocks.
    fn into_state(self) -> BundleState {
        self.state
    }

    /// Transfers the most recently built access list to the caller.
    fn take_bal(&mut self) -> Option<BlockAccessList> {
        self.bal.take()
    }
}
