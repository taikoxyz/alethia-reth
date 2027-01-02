//! Native evm2 type family and block-local state for Taiko execution.
use std::ops::{Deref, DerefMut};

use evm2::{Evm, EvmTypesHost, Inspector, ethereum::TxEnvelope};

use crate::{factory::TaikoConfigSelector, spec::TaikoSpecId, zk_gas::meter::ZkGasMeter};

/// Taiko shares Ethereum's transaction envelope, message format and transaction receipts.
#[derive(Clone, Copy, Debug, Default)]
pub struct TaikoEvmTypes;

impl EvmTypesHost for TaikoEvmTypes {
    /// Selects the Ethereum instruction table and any Taiko fork overrides.
    type ConfigSelector = TaikoConfigSelector;
    /// The Taiko fork remains available even when several forks share a base specification.
    type SpecId = TaikoSpecId;
    /// Signed transactions arrive as recovered Ethereum envelopes.
    type Tx = TxEnvelope;
    /// Anchor identity, fee policy and proving budget for this EVM.
    type EvmExt = TaikoExecutionState;
    /// Messages need no chain-specific metadata.
    type MessageExt = ();
    /// Call results use Ethereum's gas and return data.
    type MessageResultExt = ();
    /// Transaction-global opcode inputs use Ethereum's layout.
    type TxEnvExt = ();
    /// The block executor reads zk gas from the meter separately from Ethereum receipts.
    type TxResultExt = ();
    /// All Taiko block metadata lives in the block executor or EVM extension.
    type BlockEnvExt = ();
    /// The native host owns the database and the transaction journal.
    type Host<'a> = Evm<'a, Self>;
}

/// Taiko state shared by transaction handlers and inspectors for one block.
pub struct TaikoExecutionState {
    /// Set by the block executor or a standalone anchor before Etna, or by the factory for Etna.
    pub(crate) context: Option<TaikoEvmExtraExecutionCtx>,
    /// Only Unzen uses a proving budget. The meter survives inspector replacement.
    pub meter: Option<ZkGasMeter<'static>>,
    /// True until a block executor takes over. A standalone transaction, as raw RPC replay runs
    /// it, starts with a fresh meter and can read the anchor nonce from state.
    pub(crate) standalone: bool,
    /// One-shot request to execute an internal message without transaction-level side effects.
    pub(crate) unmetered_system_call: bool,
    /// Etna's cold account surcharge in evm2's intrinsic gas for the current recipient.
    pub(crate) recipient_surcharge: u64,
}

impl Default for TaikoExecutionState {
    /// Starts standalone, without a context or a meter.
    fn default() -> Self {
        Self {
            context: None,
            meter: None,
            standalone: true,
            unmetered_system_call: false,
            recipient_surcharge: 0,
        }
    }
}

/// Native EVM with a separately replaceable reth inspector. Replacing it cannot remove metering.
pub struct TaikoEvm<'a> {
    /// Executes transactions and owns the block-local state.
    pub(crate) inner: Evm<'a, TaikoEvmTypes>,
    /// Optional user-supplied tracer, borrowed for one transaction at a time.
    pub(crate) inspector: Option<Box<dyn Inspector<TaikoEvmTypes>>>,
    /// Reusable native stack for recursive calls up to the protocol depth limit.
    #[cfg(feature = "std")]
    pub(crate) stack: corosensei::stack::DefaultStack,
}

impl<'a> Deref for TaikoEvm<'a> {
    /// Expose native database, environment, state and precompile accessors.
    type Target = Evm<'a, TaikoEvmTypes>;

    /// Borrows the native execution host.
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl DerefMut for TaikoEvm<'_> {
    /// Lets block execution reattach a detached transaction and commit its state.
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

/// Block-wide inputs for base fee sharing and the pre-Etna anchor fee exemption.
#[derive(Debug, Clone)]
pub struct TaikoEvmExtraExecutionCtx {
    /// Percentage of the base fee paid to the coinbase. The treasury receives the rest. `None` in
    /// a standalone replay, which has no block extra data and shares nothing.
    pub base_fee_share_pctg: Option<u64>,
    /// Golden Touch nonce of the block's anchor transaction, or `None` in anchorless blocks.
    pub anchor_nonce: Option<u64>,
}
