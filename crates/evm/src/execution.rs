//! reth execution boundaries for the native Taiko host.
use alloy_primitives::Address;
use evm2::{
    AccountInfo, Evm, ExecutedTx, Inspector, TxResult, TxResultWithState,
    block::map_handler_error,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    evm::{Cache, DynDatabase, NonStaticAny, PendingState},
    precompiles::{MovePrecompileError, PrecompileId},
    registry::HandlerResult,
};
use reth_evm::BlockExecutionError;

use crate::{
    evm::{TaikoEvm, TaikoEvmTypes},
    zk_gas::adapter::ZkGasInspector,
};

/// Executes one transaction with a borrowed tracer, keeping Unzen metering active.
fn inspect<'tx, 'a>(
    host: &'tx mut Evm<'a, TaikoEvmTypes>,
    tx: &RecoveredTxEnvelope,
    inspector: &mut dyn Inspector<TaikoEvmTypes>,
) -> HandlerResult<ExecutedTx<'tx, 'a, TaikoEvmTypes>> {
    if host.ext().meter.is_some() {
        host.transact_with_inspector(tx, &mut ZkGasInspector::new(inspector))
    } else {
        host.transact_with_inspector(tx, inspector)
    }
}

impl<'a> TaikoEvm<'a> {
    /// Takes ownership of the supplied tracer without replacing the consensus gas meter.
    pub fn set_inspector(&mut self, inspector: impl Inspector<TaikoEvmTypes> + 'static) {
        self.inspector = Some(Box::new(inspector));
    }

    /// Borrows the active caller-supplied inspector if it has the requested concrete type.
    pub fn inspector_mut<I: Inspector<TaikoEvmTypes> + 'static>(&mut self) -> Option<&mut I> {
        let inspector: &mut (dyn NonStaticAny + 'static) = self.inspector.as_deref_mut()?;
        inspector.downcast_mut()
    }

    /// Prefers the per-transaction tracer over the installed tracer. Unmetered system calls
    /// bypass both tracing and zk gas metering. Only `std` builds switch to a dedicated stack.
    fn run<'tx>(
        &'tx mut self,
        tx: &RecoveredTxEnvelope,
        inspector: Option<&mut dyn Inspector<TaikoEvmTypes>>,
    ) -> HandlerResult<ExecutedTx<'tx, 'a, TaikoEvmTypes>> {
        let host = &mut self.inner;
        let installed = &mut self.inspector;
        let run = move || {
            if host.ext().unmetered_system_call {
                return host.transact_with_inspector(tx, &mut evm2::NoopInspector::default());
            }
            if let Some(inspector) = inspector {
                inspect(host, tx, inspector)
            } else if let Some(inspector) = installed.as_deref_mut() {
                inspect(host, tx, inspector)
            } else {
                host.transact(tx)
            }
        };
        #[cfg(feature = "std")]
        {
            corosensei::on_stack(&mut self.stack, run)
        }
        #[cfg(not(feature = "std"))]
        {
            run()
        }
    }

    /// Runs a transaction, retaining evm2's explicit commit, detach or discard choice.
    pub fn transact(
        &mut self,
        tx: &RecoveredTxEnvelope,
    ) -> HandlerResult<ExecutedTx<'_, 'a, TaikoEvmTypes>> {
        self.run(tx, None)
    }

    /// Inspects a single transaction without replacing the persistent inspector.
    pub fn transact_with_inspector(
        &mut self,
        tx: &RecoveredTxEnvelope,
        inspector: &mut dyn Inspector<TaikoEvmTypes>,
    ) -> HandlerResult<ExecutedTx<'_, 'a, TaikoEvmTypes>> {
        self.run(tx, Some(inspector))
    }

    /// Simulates one transaction without accepting its writes.
    pub fn call_tx(&mut self, tx: &RecoveredTxEnvelope) -> HandlerResult<TxResult<TaikoEvmTypes>> {
        self.transact(tx).map(ExecutedTx::discard)
    }
}

impl reth_evm::Evm for TaikoEvm<'_> {
    /// Keeps the Taiko fork ID and proving budget available to inspectors.
    type EvmTypes = TaikoEvmTypes;
    /// All supported transaction types use Ethereum envelopes.
    type Transaction = TxEnvelope;

    /// Detaches the transaction result for a later commit or tracing callback.
    fn transact(
        &mut self,
        tx: &RecoveredTxEnvelope,
    ) -> Result<TxResultWithState<Self::EvmTypes>, BlockExecutionError> {
        self.transact(tx).map(ExecutedTx::detach).map_err(map_handler_error)
    }

    /// Accepts transaction changes in the block overlay.
    fn transact_commit(
        &mut self,
        tx: &RecoveredTxEnvelope,
    ) -> Result<TxResult<Self::EvmTypes>, BlockExecutionError> {
        self.transact(tx).map(ExecutedTx::commit).map_err(map_handler_error)
    }

    /// Returns only the outcome of a simulation.
    fn transact_result(
        &mut self,
        tx: &RecoveredTxEnvelope,
    ) -> Result<TxResult<Self::EvmTypes>, BlockExecutionError> {
        self.call_tx(tx).map_err(map_handler_error)
    }

    /// Returns the tracer with the detached transaction state, including Taiko fee transfers.
    fn transact_with_inspector<I: Inspector<TaikoEvmTypes> + 'static>(
        &mut self,
        tx: &RecoveredTxEnvelope,
        mut inspector: I,
    ) -> Result<(I, TxResultWithState<Self::EvmTypes>), BlockExecutionError> {
        let result =
            self.transact_with_inspector(tx, &mut inspector).map_err(map_handler_error)?.detach();
        Ok((inspector, result))
    }

    /// Replaces only the caller-supplied tracer.
    fn set_inspector<I: Inspector<TaikoEvmTypes> + 'static>(&mut self, inspector: I) {
        self.set_inspector(inspector);
    }

    /// Applies the observer only when the installed tracer has the requested type.
    unsafe fn with_inspector<I, R>(&mut self, f: impl FnOnce(&mut I) -> R) -> Option<R>
    where
        I: Inspector<TaikoEvmTypes> + 'static,
    {
        self.inspector_mut().map(f)
    }

    /// Removes the caller's tracer without disturbing the consensus meter.
    fn take_inspector(&mut self) -> Option<Box<dyn Inspector<TaikoEvmTypes> + '_>> {
        self.inspector.take().map(|inspector| inspector as _)
    }

    /// The accepted writes and backing database used during execution.
    fn state_db_mut(&mut self) -> &mut dyn DynDatabase {
        self.inner.state_db_mut()
    }

    /// Accepts writes detached by a tracing callback.
    fn commit_state(&mut self, state: &PendingState) {
        self.inner.commit_state(state);
    }

    /// Transfers block-local reads and writes to the next execution context.
    fn take_state_cache(&mut self) -> Cache {
        self.inner.take_state_cache()
    }

    /// Returns all precompiles available under the selected fork.
    fn precompile_ids(&self) -> Vec<(Address, PrecompileId)> {
        self.inner.precompile_ids()
    }

    /// Checks the precompile table, including any RPC overrides.
    fn has_precompile(&self, address: &Address) -> bool {
        self.inner.has_precompile(address)
    }

    /// Reads an account through the accepted overlay without warming it.
    fn account_info(
        &mut self,
        address: &Address,
    ) -> Result<Option<AccountInfo>, BlockExecutionError> {
        self.inner.account_info(address)
    }

    /// Applies RPC precompile relocations to the native provider.
    fn move_precompiles(
        &mut self,
        moves: impl IntoIterator<Item = (Address, Address)>,
    ) -> Result<(), MovePrecompileError> {
        self.inner.move_precompiles(moves)
    }

    /// Lets the callback inspect transaction state in place, then discards it.
    fn transact_and_discard<R>(
        &mut self,
        tx: &RecoveredTxEnvelope,
        observe: impl FnOnce(&ExecutedTx<'_, '_, TaikoEvmTypes>) -> R,
    ) -> Result<R, BlockExecutionError> {
        let executed = self.transact(tx).map_err(map_handler_error)?;
        Ok(observe(&executed))
    }
}
