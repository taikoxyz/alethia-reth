//! Non-enforcing benchmark observations alongside stock Ethereum execution.

use super::{
    GuardCollector, GuardTransaction, UnzenGuardError, UnzenGuardInput, bn254_work_units,
    observe_step,
};
use crate::zk_gas::{
    adapter::{ZkGasMeteringState, precompile_gas_used},
    schedule::ZkGasSchedule,
    unzen::UNZEN_ZK_GAS_SCHEDULE,
};
use alloy_evm::eth::EthEvmContext;
use alloy_primitives::Address;
use reth_revm::{
    Database, Inspector,
    context::{JournalTr, TxEnv},
    handler::FrameResult,
    interpreter::{
        CallInputs, CallOutcome, FrameInput, Interpreter,
        interpreter::EthInterpreter,
        interpreter_types::{Jumps, LoopControl},
    },
    state::EvmState,
};

/// Benchmark observation uses the consensus prices across the full representable raw score.
static ETHEREUM_OBSERVATION_SCHEDULE: ZkGasSchedule =
    ZkGasSchedule { block_limit: u64::MAX, ..UNZEN_ZK_GAS_SCHEDULE };

/// Opaque transaction observations captured before the stock handler initializes its journal.
pub struct PreparedEthereumUnzenTransaction(
    /// Access-list observations and storage keys seeded from the pre-execution journal.
    Box<GuardTransaction>,
);

/// Non-enforcing Unzen benchmark inspector for one Ethereum block.
///
/// Install as the stock Ethereum factory's sole inspector. Bracket each included transaction with
/// [`Self::prepare`], [`Self::start`], [`Self::finish`] and [`Self::commit`]. Keep system calls
/// outside this bracket. Drop the observer if canonical block execution fails. The inspector
/// only reads execution callbacks. Diagnostic failures are reported by [`Self::report`].
pub struct EthereumUnzenObserver {
    /// Checked raw meter shared with Taiko's inspected path.
    raw: ZkGasMeteringState,
    /// Progressive account and storage populations for this block.
    collector: GuardCollector,
    /// Execution callbacks are observed only while a signed transaction is active.
    active: Option<Box<GuardTransaction>>,
    /// The signed transaction entered the stock inspector frame loop.
    observed_frame: bool,
    /// A finalized transaction awaits acceptance by the Ethereum executor.
    pending: bool,
    /// Reduced scalar units captured at CALL entry while shared memory is still live.
    scalar: Option<u64>,
    /// First arithmetic or lifecycle failure, retained for the lifetime of the block.
    error: Option<UnzenGuardError>,
}

impl Default for EthereumUnzenObserver {
    /// Starts an empty block observation, initially idle for system transitions.
    fn default() -> Self {
        Self {
            raw: ZkGasMeteringState::new(&ETHEREUM_OBSERVATION_SCHEDULE),
            collector: GuardCollector::default(),
            active: None,
            observed_frame: false,
            pending: false,
            scalar: None,
            error: None,
        }
    }
}

impl EthereumUnzenObserver {
    /// Captures the exact transaction's access list and the physical pre-execution journal.
    pub fn prepare<DB: Database>(
        tx: &TxEnv,
        ctx: &EthEvmContext<DB>,
    ) -> PreparedEthereumUnzenTransaction {
        let mut observation = Box::new(GuardTransaction::new(tx));
        observation.seed(ctx);
        PreparedEthereumUnzenTransaction(observation)
    }

    /// Starts callbacks and charges the schedule's intrinsic once, including for EVM reverts/halts.
    pub fn start(&mut self, tx: PreparedEthereumUnzenTransaction) {
        if self.active.is_some() || self.pending {
            self.error.get_or_insert(UnzenGuardError::InvalidInput("unfinished_transaction"));
        }
        self.raw.reset_transaction();
        if self.raw.meter.charge_tx_intrinsic().is_err() {
            self.error.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
        self.active = Some(tx.0);
        self.pending = false;
        self.observed_frame = false;
        self.scalar = None;
    }

    /// Captures the canonical execution's final physical state before the executor commits it.
    pub fn finish(&mut self, state: &EvmState) {
        if self.active.is_none() {
            self.error.get_or_insert(UnzenGuardError::InvalidInput("missing_transaction"));
            return;
        }
        if !self.observed_frame {
            self.error.get_or_insert(UnzenGuardError::InvalidInput("missing_execution_callbacks"));
        }
        self.collector.finish(self.active.take(), state, true);
        self.pending = true;
    }

    /// Promotes a finalized signed transaction after canonical acceptance by the block executor.
    pub fn commit(&mut self) {
        if !self.pending {
            self.error.get_or_insert(UnzenGuardError::InvalidInput("missing_transaction"));
            return;
        }
        if self.raw.meter.commit_transaction().is_err() {
            self.error.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
        self.collector.commit();
        self.pending = false;
    }

    /// Returns the committed block's checked raw score and unpriced reserves for either profile.
    pub fn report(&self) -> Result<UnzenGuardInput, UnzenGuardError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if self.active.is_some() || self.pending {
            return Err(UnzenGuardError::InvalidInput("unfinished_transaction"));
        }
        Ok(UnzenGuardInput {
            raw_unzen: self.raw.meter.block_zk_gas_used(),
            reserves: self.collector.committed()?,
        })
    }

    #[cfg(test)]
    pub(crate) fn with_raw_usage_for_tests(usage: u64) -> Self {
        let mut observer = Self::default();
        observer.raw.meter.reserve_block_budget(usage).unwrap();
        observer
    }
}

impl<DB: Database> Inspector<EthEvmContext<DB>> for EthereumUnzenObserver {
    /// Confirms that inspection is active even for a transfer or top-level precompile without
    /// opcodes.
    fn frame_start(
        &mut self,
        _: &mut EthEvmContext<DB>,
        _: &mut FrameInput,
    ) -> Option<FrameResult> {
        self.observed_frame = self.active.is_some();
        None
    }

    /// Captures pre-step gas and the existing physical map without loading any accounts or slots.
    fn step(&mut self, interp: &mut Interpreter<EthInterpreter>, ctx: &mut EthEvmContext<DB>) {
        if let Some(tx) = &mut self.active &&
            !interp.bytecode.is_end()
        {
            self.raw.begin_step(
                ctx.journaled_state.depth(),
                interp.bytecode.opcode(),
                interp.gas.remaining(),
            );
            observe_step(tx, interp, ctx);
        }
    }

    /// Charges measured gas or the selected spawn estimate, preserving the interpreter action.
    fn step_end(&mut self, interp: &mut Interpreter<EthInterpreter>, ctx: &mut EthEvmContext<DB>) {
        if self.active.is_some() {
            let step = self.raw.finish_step(ctx.journaled_state.depth(), interp);
            if self.raw.charge_finished_step(step).is_err() {
                self.error.get_or_insert(UnzenGuardError::ArithmeticOverflow);
            }
        }
    }

    /// Reads an ECMUL scalar before the provider can release or reuse its input memory.
    fn call(
        &mut self,
        ctx: &mut EthEvmContext<DB>,
        inputs: &mut CallInputs,
    ) -> Option<CallOutcome> {
        if self.active.is_some() && inputs.bytecode_address == Address::with_last_byte(7) {
            let bytes = inputs.input.as_bytes(ctx);
            self.scalar = (bytes.len() == inputs.input.len()).then(|| bn254_work_units(&bytes));
        }
        None
    }

    /// Charges every completed provider call and additionally counts scalar work on real success.
    fn call_end(
        &mut self,
        _: &mut EthEvmContext<DB>,
        inputs: &CallInputs,
        outcome: &mut CallOutcome,
    ) {
        let Some(tx) = self.active.as_deref_mut() else { return };
        let Some(gas) = precompile_gas_used(inputs, outcome) else { return };
        if self.raw.meter.charge_precompile(&inputs.bytecode_address, gas).is_err() {
            self.error.get_or_insert(UnzenGuardError::ArithmeticOverflow);
        }
        if inputs.bytecode_address == Address::with_last_byte(7) && outcome.result.result.is_ok() {
            if let Some(units) = self.scalar.take() {
                tx.add_scalar(units);
            } else {
                self.error.get_or_insert(UnzenGuardError::InvalidInput("missing_ecmul_input"));
            }
        }
    }
}
