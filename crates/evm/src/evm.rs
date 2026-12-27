//! Native evm2 type family and block-local state for Taiko execution.
use std::ops::{Deref, DerefMut};

use alloy_primitives::Address;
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
    /// Set by the anchor marker, replay derivation, or the Etna factory.
    pub(crate) context: Option<TaikoEvmExtraExecutionCtx>,
    /// Only Unzen uses a proving budget. The meter survives inspector replacement.
    pub meter: Option<ZkGasMeter<'static>>,
    /// Replay may infer the legacy anchor nonce. Block execution requires the marker.
    pub(crate) derive_anchor_ctx: bool,
    /// Raw RPC transactions start fresh. The block executor manages its own intrinsic charge.
    pub(crate) reset_zk_gas_per_transact: bool,
    /// One-shot request to execute an internal message without transaction-level side effects.
    pub(crate) unmetered_system_call: bool,
}

impl Default for TaikoExecutionState {
    /// Starts in replay mode until the block executor takes ownership of the meter and anchor.
    fn default() -> Self {
        Self {
            context: None,
            meter: None,
            derive_anchor_ctx: true,
            reset_zk_gas_per_transact: true,
            unmetered_system_call: false,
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

/// Extra context for Taiko EVM execution, used to provide additional
/// context for Anchor transaction pre-execution checks and base fee sharing.
#[derive(Debug, Clone, Default)]
pub struct TaikoEvmExtraExecutionCtx {
    /// Base-fee share percentage paid to coinbase.
    base_fee_share_pctg: u64,
    /// Anchor caller address used to detect anchor transactions.
    anchor_caller_address: Address,
    /// Anchor caller nonce used to detect anchor transactions.
    anchor_caller_nonce: u64,
    /// Whether the fee percentage is authoritative: the legacy anchor system call's, or Etna's
    /// fixed share. Derived legacy replay contexts have none and must not redistribute base fees.
    authoritative_fee_context: bool,
    /// Whether the stored caller identity is eligible for legacy anchor exemptions.
    legacy_anchor_eligible: bool,
}

impl TaikoEvmExtraExecutionCtx {
    /// Creates the authoritative context of a pre-Etna block from its fee share and anchor nonce.
    pub fn new(
        base_fee_share_pctg: u64,
        anchor_caller_address: Address,
        anchor_caller_nonce: u64,
    ) -> Self {
        Self {
            base_fee_share_pctg,
            anchor_caller_address,
            anchor_caller_nonce,
            authoritative_fee_context: true,
            legacy_anchor_eligible: true,
        }
    }

    /// Creates a context derived from database state for replay-style execution paths that
    /// never issue the anchor system call (RPC tracing and transaction replay).
    ///
    /// The derived context carries the anchor caller identity needed for the anchor
    /// exemptions, but no basefee-share percentage: that value comes from block extra data,
    /// which replay paths do not have. [`Self::has_authoritative_fee_context`] returns `false` so
    /// fee-sharing logic can tell the two apart.
    pub fn derived(anchor_caller_address: Address, anchor_caller_nonce: u64) -> Self {
        Self {
            base_fee_share_pctg: 0,
            anchor_caller_address,
            anchor_caller_nonce,
            authoritative_fee_context: false,
            legacy_anchor_eligible: true,
        }
    }

    /// Creates authoritative block fee context without granting legacy anchor exemptions.
    pub fn for_anchorless_block(base_fee_share_pctg: u64) -> Self {
        Self { base_fee_share_pctg, authoritative_fee_context: true, ..Self::default() }
    }

    /// Returns whether this transaction matches an eligible legacy anchor identity.
    pub fn matches_legacy_anchor(
        &self,
        caller: Address,
        nonce: u64,
        to: Option<Address>,
        treasury: Address,
    ) -> bool {
        self.legacy_anchor_eligible &&
            self.anchor_caller_address == caller &&
            self.anchor_caller_nonce == nonce &&
            to == Some(treasury)
    }

    /// Returns whether the fee percentage is authoritative, including an explicit zero.
    pub fn has_authoritative_fee_context(&self) -> bool {
        self.authoritative_fee_context
    }

    /// Returns the base fee share percentage.
    #[inline]
    pub fn base_fee_share_pctg(&self) -> u64 {
        self.base_fee_share_pctg
    }
}

#[cfg(test)]
mod test {
    use alloy_consensus::{TxLegacy, transaction::Recovered};
    use alloy_primitives::TxKind;
    use evm2::{AccountInfo, evm::InMemoryDB, registry::HandlerError};

    use super::*;
    use crate::{
        alloy::{TAIKO_GOLDEN_TOUCH_ADDRESS, TaikoAnchorEvm},
        factory::TaikoEvmFactory,
    };

    #[test]
    fn anchorless_context_is_not_legacy_anchor_eligible() {
        // The default caller identity (ZERO, nonce 0) must not be treated as the anchor.
        let treasury = Address::with_last_byte(9);
        assert!(!TaikoEvmExtraExecutionCtx::for_anchorless_block(25).matches_legacy_anchor(
            Address::ZERO,
            0,
            Some(treasury),
            treasury,
        ));
    }

    #[test]
    fn test_transact_one_with_extra_execution_context() {
        let golden = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let mut db = InMemoryDB::default();
        db.insert_account_info(&golden, AccountInfo { nonce: 1, ..Default::default() });
        let mut evm = TaikoEvmFactory.create_evm(db, Default::default());
        evm.set_anchor_context(25).unwrap();
        let tx = |nonce| {
            Recovered::new_unchecked(
                TxEnvelope::Legacy(TxLegacy {
                    nonce,
                    gas_limit: 1_000_000,
                    gas_price: 1,
                    to: TxKind::Call(golden),
                    ..Default::default()
                }),
                golden,
            )
        };
        assert!(matches!(evm.transact(&tx(0)), Err(HandlerError::InvalidNonce { .. })));
        assert!(matches!(evm.transact(&tx(1)), Err(HandlerError::InsufficientFunds { .. })));
    }
}
