//! Checked zk gas accounting for a single metered block execution.

use alloy_primitives::Address;

use super::schedule::ZkGasSchedule;
#[cfg(any(test, feature = "zk-gas-trace"))]
use super::trace::{ZkGasTraceEvent, ZkGasTraceSink};

/// Outcome used when zk gas charging exceeds the active block budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZkGasOutcome {
    /// Charging this operation would exceed the zk gas limit or overflow `u64` arithmetic.
    LimitExceeded,
}

/// Checked zk gas accounting for a single metered block execution.
pub struct ZkGasMeter<'a> {
    /// Consensus-owned schedule that defines multipliers and the block limit.
    schedule: &'a ZkGasSchedule,
    /// Finalized zk gas accumulated from fully committed transactions.
    block_zk_gas_used: u64,
    /// Block budget at transaction start, less any subsequent reservations. Always at
    /// least the remaining budget, so their difference gives the in-flight charge.
    tx_budget: u64,
    /// Remaining block zk gas budget after finalized and in-flight transaction charges.
    remaining_zk_gas: u64,
    /// Test-only receiver of every zk gas event; see [`super::trace`].
    #[cfg(any(test, feature = "zk-gas-trace"))]
    trace: Option<Box<dyn ZkGasTraceSink>>,
}

impl<'a> ZkGasMeter<'a> {
    /// Creates a new meter for the provided consensus schedule.
    pub const fn new(schedule: &'a ZkGasSchedule) -> Self {
        Self {
            schedule,
            block_zk_gas_used: 0,
            tx_budget: schedule.block_limit,
            remaining_zk_gas: schedule.block_limit,
            #[cfg(any(test, feature = "zk-gas-trace"))]
            trace: None,
        }
    }

    /// Test-only constructor that seeds finalized and in-flight usage directly.
    ///
    /// The charge path caps in-flight usage at the remaining block budget, so boundary states
    /// around (and past) the block limit cannot be reached through public charging — this
    /// bypass exists to pin [`Self::commit_would_exceed_block_limit`] against
    /// [`Self::commit_transaction`].
    #[cfg(test)]
    pub(crate) const fn with_usage_for_tests(
        schedule: &'a ZkGasSchedule,
        block_zk_gas_used: u64,
        tx_zk_gas_used: u64,
    ) -> Self {
        let remaining_zk_gas =
            schedule.block_limit.saturating_sub(block_zk_gas_used).saturating_sub(tx_zk_gas_used);
        Self {
            schedule,
            block_zk_gas_used,
            tx_budget: remaining_zk_gas + tx_zk_gas_used,
            remaining_zk_gas,
            trace: None,
        }
    }

    /// Resets the in-flight zk gas for the current transaction.
    pub fn reset_transaction(&mut self) {
        self.remaining_zk_gas = self.tx_budget;
        #[cfg(any(test, feature = "zk-gas-trace"))]
        self.trace_event(ZkGasTraceEvent::TxReset);
    }

    /// Promotes the current transaction's zk gas into the finalized block total.
    pub fn commit_transaction(&mut self) -> Result<(), ZkGasOutcome> {
        let next_block = self
            .block_zk_gas_used
            .checked_add(self.tx_zk_gas_used())
            .ok_or(ZkGasOutcome::LimitExceeded)?;
        if next_block > self.schedule.block_limit {
            return Err(ZkGasOutcome::LimitExceeded);
        }
        #[cfg(any(test, feature = "zk-gas-trace"))]
        self.trace_event(ZkGasTraceEvent::TxCommit { tx_zk: self.tx_zk_gas_used() });
        self.block_zk_gas_used = next_block;
        self.tx_budget = self.remaining_zk_gas;
        Ok(())
    }

    /// Reserves finalized block zk gas without charging the in-flight transaction.
    ///
    /// This is intended for simulations that must account for a mandatory transaction they
    /// cannot execute directly. The reservation is rejected without mutation when it exceeds
    /// the remaining block budget or overflows the finalized block total.
    pub fn reserve_block_budget(&mut self, amount: u64) -> Result<(), ZkGasOutcome> {
        let next_block =
            self.block_zk_gas_used.checked_add(amount).ok_or(ZkGasOutcome::LimitExceeded)?;
        if next_block > self.schedule.block_limit || amount > self.remaining_zk_gas {
            return Err(ZkGasOutcome::LimitExceeded);
        }
        self.block_zk_gas_used = next_block;
        self.tx_budget -= amount;
        self.remaining_zk_gas -= amount;
        Ok(())
    }

    /// Returns `true` when [`Self::commit_transaction`] would fail: committing the in-flight
    /// transaction zk gas would exceed the block budget or overflow `u64` arithmetic.
    pub const fn commit_would_exceed_block_limit(&self) -> bool {
        match self.block_zk_gas_used.checked_add(self.tx_zk_gas_used()) {
            Some(next_block) => next_block > self.schedule.block_limit,
            None => true,
        }
    }

    /// Returns `true` when the block budget left after finalized usage can still pay one more
    /// transaction's intrinsic zk gas (see [`Self::charge_tx_intrinsic`]).
    ///
    /// In-flight usage is ignored: the check is meant for the point between transactions, after
    /// the previous transaction's zk gas was committed or discarded.
    pub const fn can_fit_tx_intrinsic(&self) -> bool {
        self.schedule.block_limit.saturating_sub(self.block_zk_gas_used) >=
            self.schedule.tx_intrinsic_zk_gas
    }

    /// Returns the finalized zk gas from fully committed transactions.
    pub const fn block_zk_gas_used(&self) -> u64 {
        self.block_zk_gas_used
    }

    /// Returns the consensus schedule that backs this meter.
    pub const fn schedule(&self) -> &'a ZkGasSchedule {
        self.schedule
    }

    /// Returns the in-flight zk gas accumulated for the current transaction.
    pub const fn tx_zk_gas_used(&self) -> u64 {
        self.tx_budget - self.remaining_zk_gas
    }

    /// Charge a measured step. When gas and the remaining budget fit in one guest word,
    /// a product overflowing that word necessarily exceeds the budget.
    #[inline(always)]
    pub(super) fn charge_step(
        &mut self,
        opcode: u8,
        before: u64,
        after: u64,
    ) -> Result<(), ZkGasOutcome> {
        if cfg!(any(test, target_pointer_width = "32")) &&
            let (Ok(before), Ok(after), Ok(left)) = (
                u32::try_from(before),
                u32::try_from(after),
                u32::try_from(self.remaining_zk_gas),
            )
        {
            let Some(raw) = before.checked_sub(after) else { return Ok(()) };
            let multiplier = u32::from(self.schedule.opcode_multipliers[usize::from(opcode)]);
            let charge = raw.checked_mul(multiplier).ok_or(ZkGasOutcome::LimitExceeded)?;
            self.remaining_zk_gas =
                u64::from(left.checked_sub(charge).ok_or(ZkGasOutcome::LimitExceeded)?);
            return Ok(());
        }
        self.charge_opcode(opcode, before.saturating_sub(after))
    }

    /// Charges zk gas for a single opcode execution.
    #[inline(always)]
    pub fn charge_opcode(&mut self, opcode: u8, raw_gas: u64) -> Result<(), ZkGasOutcome> {
        let multiplier = u64::from(self.schedule.opcode_multipliers[usize::from(opcode)]);
        let charge = raw_gas.checked_mul(multiplier).ok_or(ZkGasOutcome::LimitExceeded)?;
        self.charge_amount(charge)
    }

    /// Charges a CALL/CREATE-family opcode that dispatched child work.
    #[inline(always)]
    pub fn charge_spawn_opcode(&mut self, opcode: u8) -> Result<(), ZkGasOutcome> {
        self.charge_opcode(opcode, spawn_estimate(self.schedule, opcode))
    }

    /// Charges zk gas for a single precompile execution.
    #[inline(always)]
    pub fn charge_precompile(
        &mut self,
        address: &Address,
        gas_used: u64,
    ) -> Result<(), ZkGasOutcome> {
        let multiplier = u64::from(self.schedule.precompile_multiplier(address));
        let charge = gas_used.checked_mul(multiplier).ok_or(ZkGasOutcome::LimitExceeded)?;
        self.charge_amount(charge)
    }

    /// Charges the fixed per-transaction intrinsic zk gas defined by the active schedule.
    ///
    /// Mirrors `TX_INTRINSIC_ZK_GAS` from the Unzen zk gas spec: the charge accumulates into the
    /// in-flight transaction total and is only promoted into the block total when the transaction
    /// commits. A schedule value of `0` makes this a no-op.
    pub fn charge_tx_intrinsic(&mut self) -> Result<(), ZkGasOutcome> {
        #[cfg(any(test, feature = "zk-gas-trace"))]
        let zk_before = self.tx_zk_gas_used();
        let charge = self.charge_amount(self.schedule.tx_intrinsic_zk_gas);
        #[cfg(any(test, feature = "zk-gas-trace"))]
        {
            let zk_charge =
                self.traced_charge(zk_before, charge, self.schedule.tx_intrinsic_zk_gas);
            self.trace_event(ZkGasTraceEvent::TxIntrinsic { zk_charge, ok: charge.is_ok() });
        }
        charge
    }

    /// Applies a checked zk gas charge against the current transaction and block budget.
    #[inline(always)]
    fn charge_amount(&mut self, charge: u64) -> Result<(), ZkGasOutcome> {
        self.remaining_zk_gas =
            self.remaining_zk_gas.checked_sub(charge).ok_or(ZkGasOutcome::LimitExceeded)?;
        Ok(())
    }
}

/// Test-only trace hooks; see [`super::trace`].
#[cfg(any(test, feature = "zk-gas-trace"))]
impl ZkGasMeter<'_> {
    /// Installs (or, with `None`, removes) the receiver of every zk gas event of this meter: the
    /// intrinsic charge, commit and reset it performs itself, and the step and precompile charges
    /// its call sites report.
    pub fn set_trace_sink(&mut self, sink: Option<Box<dyn ZkGasTraceSink>>) {
        self.trace = sink;
    }

    /// Returns `true` when a trace sink is installed.
    pub(crate) fn is_tracing(&self) -> bool {
        self.trace.is_some()
    }

    /// Hands `event` to the trace sink, if one is installed.
    pub(crate) fn trace_event(&mut self, event: ZkGasTraceEvent) {
        if let Some(sink) = &mut self.trace {
            sink.on_event(event);
        }
    }

    /// The zk gas of a charge that ran when the in-flight total was `zk_before`: what it added
    /// to the total when it succeeded, else `attempted`, the amount it tried to charge.
    fn traced_charge(
        &self,
        zk_before: u64,
        charge: Result<(), ZkGasOutcome>,
        attempted: u64,
    ) -> u64 {
        match charge {
            Ok(()) => self.tx_zk_gas_used() - zk_before,
            Err(ZkGasOutcome::LimitExceeded) => attempted,
        }
    }

    /// Reports an opcode step charged by [`Self::charge_step`] or, when `spawned`,
    /// [`Self::charge_spawn_opcode`]; `zk_before` is the in-flight total before the charge.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn trace_step(
        &mut self,
        depth: usize,
        pc: usize,
        opcode: u8,
        gas_before: u64,
        gas_after: u64,
        spawned: bool,
        zk_before: u64,
        charge: Result<(), ZkGasOutcome>,
    ) {
        let multiplier = u64::from(self.schedule.opcode_multipliers[usize::from(opcode)]);
        let raw_gas = if spawned {
            spawn_estimate(self.schedule, opcode)
        } else {
            gas_before.saturating_sub(gas_after)
        };
        let zk_charge = self.traced_charge(zk_before, charge, raw_gas.saturating_mul(multiplier));
        self.trace_event(ZkGasTraceEvent::Step {
            depth,
            pc,
            opcode,
            gas_before,
            gas_after,
            spawned,
            zk_charge,
            ok: charge.is_ok(),
        });
    }

    /// Reports a precompile run charged by [`Self::charge_precompile`]: it was given `supplied`
    /// gas and had `left`; `zk_before` is the in-flight total before the charge.
    pub(crate) fn trace_precompile(
        &mut self,
        address: Address,
        supplied: u64,
        left: u64,
        success: bool,
        zk_before: u64,
        charge: Result<(), ZkGasOutcome>,
    ) {
        let multiplier = u64::from(self.schedule.precompile_multiplier(&address));
        let attempted = supplied.saturating_sub(left).saturating_mul(multiplier);
        let zk_charge = self.traced_charge(zk_before, charge, attempted);
        self.trace_event(ZkGasTraceEvent::Precompile {
            address,
            supplied,
            left,
            success,
            zk_charge,
            ok: charge.is_ok(),
        });
    }
}

/// Returns `true` when `opcode` belongs to the CALL/CREATE spawn-opcode set.
#[inline(always)]
pub(crate) fn is_spawn_opcode(opcode: u8) -> bool {
    matches!(opcode, 0xf0 | 0xf1 | 0xf2 | 0xf4 | 0xf5 | 0xfa)
}

/// Returns the fixed raw-gas estimate used when a spawn opcode opens child work.
#[inline(always)]
fn spawn_estimate(schedule: &ZkGasSchedule, opcode: u8) -> u64 {
    match opcode {
        0xf1 => schedule.spawn_estimates.call,
        0xf2 => schedule.spawn_estimates.callcode,
        0xf4 => schedule.spawn_estimates.delegatecall,
        0xfa => schedule.spawn_estimates.staticcall,
        0xf0 => schedule.spawn_estimates.create,
        0xf5 => schedule.spawn_estimates.create2,
        _ => unreachable!("spawn estimate requested for non-spawn opcode: {opcode:#x}"),
    }
}
