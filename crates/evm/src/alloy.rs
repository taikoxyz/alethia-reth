//! Anchor setup, zk gas accounting and internal system calls for block execution.
use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U256};
use evm2::{
    EvmFeatures, ExecutionConfig, PendingState, TxResultWithState,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    interpreter::InstrStop,
    registry::{HandlerError, HandlerResult},
};

use crate::{
    evm::{TaikoEvm, TaikoEvmExtraExecutionCtx, TaikoEvmTypes},
    handler::get_treasury_address,
    spec::TaikoSpecId,
    zk_gas::meter::{ZkGasMeter, ZkGasOutcome},
};
pub use alethia_reth_primitives::addresses::TAIKO_GOLDEN_TOUCH_ADDRESS;

/// Maximum gas supplied to a legacy system transaction, including its intrinsic charge.
const MAX_SYSTEM_CALL_GAS_LIMIT: u64 = 16_777_216;

impl TaikoEvm<'_> {
    /// Returns the active proving budget on Unzen.
    pub fn meter(&self) -> Option<&ZkGasMeter<'static>> {
        self.ext().meter.as_ref()
    }

    /// Mutably borrows the same meter for both plain and inspected execution.
    pub fn meter_mut(&mut self) -> Option<&mut ZkGasMeter<'static>> {
        self.ext_mut().meter.as_mut()
    }
}

/// Configures the pre-Etna anchor identity for block execution and transaction replay.
pub trait TaikoAnchorEvm {
    /// Installs the pre-Etna fee share and the golden-touch nonce from state, recording both
    /// marker accounts for witnesses.
    fn set_anchor_context(&mut self, base_fee_share_pctg: u64) -> HandlerResult<()>;

    /// Allows replay to infer the anchor nonce from state. Block execution disables this
    /// fallback so only the anchor marker can grant fee exemptions.
    fn set_anchor_ctx_derivation_enabled(&mut self, enabled: bool);
}

impl TaikoAnchorEvm for TaikoEvm<'_> {
    /// Reads through the overlay so the witness sees both accounts without warming the next tx.
    fn set_anchor_context(&mut self, base_fee_share_pctg: u64) -> HandlerResult<()> {
        if !self.config_spec_id().is_enabled_in(TaikoSpecId::ETNA) {
            let caller = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
            let treasury = get_treasury_address(self.version().chain_id);
            let nonce = self.read_account_info(&caller)?.map_or(0, |account| account.nonce);
            self.read_account_info(&treasury)?;
            self.ext_mut().context =
                Some(TaikoEvmExtraExecutionCtx::new(base_fee_share_pctg, caller, nonce));
        }
        Ok(())
    }

    /// Enables or disables on-the-fly anchor context derivation for replay-style execution.
    fn set_anchor_ctx_derivation_enabled(&mut self, enabled: bool) {
        self.ext_mut().derive_anchor_ctx = enabled;
    }
}

/// EVM extension trait for reading and mutating the zk gas meter state.
pub trait TaikoZkGasEvm {
    /// Starts each RPC transaction with zero in-flight zk gas by default. The block executor
    /// disables this reset to preserve the intrinsic charge it applies before execution.
    fn set_per_transact_zk_gas_reset_enabled(&mut self, enabled: bool);

    /// Discards any in-flight zk gas recorded for the current transaction.
    fn reset_transaction_zk_gas(&mut self);

    /// Commits the current transaction's zk gas into the block total and returns the new total.
    fn commit_transaction_zk_gas(&mut self) -> Result<Option<u64>, ZkGasOutcome>;

    /// Returns `true` when committing the current transaction's zk gas would exceed the block
    /// budget, i.e. when [`Self::commit_transaction_zk_gas`] would fail. Always `false` when no
    /// meter is installed (every fork but Unzen).
    fn transaction_zk_gas_commit_would_exceed(&self) -> bool;

    /// Returns the finalized block zk gas that has already been committed.
    fn block_zk_gas_used(&self) -> Option<u64>;

    /// Returns `true` when the finalized block zk gas budget can still pay one more
    /// transaction's intrinsic charge (see [`Self::charge_tx_intrinsic_zk_gas`]). Always `true`
    /// when no meter is installed (every fork but Unzen).
    fn can_fit_tx_intrinsic_zk_gas(&self) -> bool;

    /// Reserves finalized block zk gas without executing a transaction.
    ///
    /// Returns the new finalized block total, or `None` when no meter is installed.
    fn reserve_block_zk_gas(&mut self, amount: u64) -> Result<Option<u64>, ZkGasOutcome>;

    /// Charges the fixed per-transaction intrinsic zk gas defined by the active schedule.
    ///
    /// Returns `Ok(())` when the EVM has no meter installed (every fork but Unzen).
    fn charge_tx_intrinsic_zk_gas(&mut self) -> Result<(), ZkGasOutcome>;
}

impl TaikoZkGasEvm for TaikoEvm<'_> {
    /// Transfers control of the transaction boundary to or from the block executor.
    fn set_per_transact_zk_gas_reset_enabled(&mut self, enabled: bool) {
        self.ext_mut().reset_zk_gas_per_transact = enabled;
    }

    /// Clears unfinished transaction charges without changing finalized block gas.
    fn reset_transaction_zk_gas(&mut self) {
        if let Some(meter) = self.meter_mut() {
            meter.reset_transaction();
        }
    }

    /// Commits the current transaction's zk gas into the block total and returns the new total.
    fn commit_transaction_zk_gas(&mut self) -> Result<Option<u64>, ZkGasOutcome> {
        let Some(meter) = self.meter_mut() else {
            return Ok(None);
        };
        meter.commit_transaction()?;
        Ok(Some(meter.block_zk_gas_used()))
    }

    /// Returns whether committing the current transaction's zk gas would exceed the budget.
    fn transaction_zk_gas_commit_would_exceed(&self) -> bool {
        self.meter().is_some_and(|m| m.commit_would_exceed_block_limit())
    }

    /// Returns the finalized block zk gas that has already been committed.
    fn block_zk_gas_used(&self) -> Option<u64> {
        self.meter().map(|m| m.block_zk_gas_used())
    }

    /// Returns whether the finalized block budget can pay one more transaction intrinsic charge.
    fn can_fit_tx_intrinsic_zk_gas(&self) -> bool {
        self.meter().is_none_or(|m| m.can_fit_tx_intrinsic())
    }

    /// Reserves finalized block zk gas through the active meter.
    fn reserve_block_zk_gas(&mut self, amount: u64) -> Result<Option<u64>, ZkGasOutcome> {
        let Some(meter) = self.meter_mut() else {
            return Ok(None);
        };
        meter.reserve_block_budget(amount)?;
        Ok(Some(meter.block_zk_gas_used()))
    }

    /// Charges the fixed per-transaction intrinsic zk gas through the meter.
    fn charge_tx_intrinsic_zk_gas(&mut self) -> Result<(), ZkGasOutcome> {
        let Some(meter) = self.meter_mut() else {
            return Ok(());
        };
        meter.charge_tx_intrinsic()
    }
}

/// Internal calls return an uncommitted changeset for the block executor to accept.
pub trait TaikoSystemCallEvm {
    /// Records a legacy anchor marker or executes an ordinary protocol contract write.
    fn transact_system_call(
        &mut self,
        caller: Address,
        contract: Address,
        data: Bytes,
    ) -> HandlerResult<TxResultWithState<TaikoEvmTypes>>;

    /// Executes a message with no intrinsic charge, state-gas subsidy, fee transfer,
    /// nonce increment or inspector callbacks. The transaction warm set still applies.
    fn transact_unmetered_system_call(
        &mut self,
        caller: Address,
        contract: Address,
        data: Bytes,
        gas_limit: u64,
    ) -> HandlerResult<TxResultWithState<TaikoEvmTypes>>;
}

/// Builds the zero-value message shared by both internal execution paths.
fn system_transaction(
    caller: Address,
    contract: Address,
    data: Bytes,
    gas_limit: u64,
) -> RecoveredTxEnvelope {
    Recovered::new_unchecked(
        TxEnvelope::Legacy(TxLegacy {
            to: TxKind::Call(contract),
            input: data,
            gas_limit,
            ..Default::default()
        }),
        caller,
    )
}

impl TaikoSystemCallEvm for TaikoEvm<'_> {
    /// Keeps only the target contract's changes. Legacy calls have transaction semantics but
    /// their synthetic caller and beneficiary must not enter the block access list.
    fn transact_system_call(
        &mut self,
        caller: Address,
        contract: Address,
        data: Bytes,
    ) -> HandlerResult<TxResultWithState<TaikoEvmTypes>> {
        let spec = self.config_spec_id();
        if !spec.is_enabled_in(TaikoSpecId::ETNA) &&
            caller == Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS) &&
            contract == get_treasury_address(self.version().chain_id)
        {
            let (share, _) = decode_anchor_system_call_data(&data).ok_or_else(|| {
                HandlerError::Fatal("invalid encoded anchor system call data".into())
            })?;
            self.set_anchor_context(share)?;
            let mut marker = TxResultWithState::default();
            marker.result.status = true;
            marker.result.stop = InstrStop::Return;
            return Ok(marker);
        }
        let block = *self.block();
        let version = *self.version();
        let mut call_block = block;
        call_block.gas_limit = U256::from(MAX_SYSTEM_CALL_GAS_LIMIT);
        call_block.basefee = U256::ZERO;
        let mut call_version = version;
        call_version.features.remove(EvmFeatures::NONCE_CHECK);
        self.set_block_and_execution_config_within_spec(
            call_block,
            ExecutionConfig::for_spec_and_version(spec, call_version),
        );
        let tx = system_transaction(caller, contract, data, MAX_SYSTEM_CALL_GAS_LIMIT);
        let result = self.transact(&tx).map(|executed| executed.detach());
        self.set_block_and_execution_config_within_spec(
            block,
            ExecutionConfig::for_spec_and_version(spec, version),
        );
        let mut result = result?;
        let mut changes = PendingState::default();
        if let Some(target) = result.pending_state.account_changes_for(&contract) {
            changes.insert_account(contract, target.original.cloned(), target.current.cloned());
            for (&slot, value) in &target.storage.slots {
                changes.insert_storage(contract, slot, value.value.original, value.value.current);
            }
        }
        result.pending_state = changes;
        Ok(result)
    }

    /// Dispatches a one-shot message through the registry so evm2 finalizes state even on errors.
    fn transact_unmetered_system_call(
        &mut self,
        caller: Address,
        contract: Address,
        data: Bytes,
        gas_limit: u64,
    ) -> HandlerResult<TxResultWithState<TaikoEvmTypes>> {
        let tx = system_transaction(caller, contract, data, gas_limit);
        self.ext_mut().unmetered_system_call = true;
        self.transact(&tx).map(|executed| executed.detach())
    }
}

/// Decode encoded anchor system-call bytes into `(base_fee_share_pctg, caller_nonce)`.
#[inline]
pub fn decode_anchor_system_call_data(bytes: &Bytes) -> Option<(u64, u64)> {
    if bytes.len() != 16 {
        return None;
    }
    let base_fee_share_pctg = u64::from_be_bytes(bytes[0..8].try_into().ok()?);
    let caller_nonce = u64::from_be_bytes(bytes[8..16].try_into().ok()?);
    Some((base_fee_share_pctg, caller_nonce))
}

#[cfg(test)]
mod tests {
    use alethia_reth_primitives::etna::ETNA_BLOCK_START_CALL_GAS;
    use alloy_consensus::{TxEip1559, TxEip7702};
    use alloy_eips::{
        eip2935::HISTORY_STORAGE_ADDRESS,
        eip4788::{BEACON_ROOTS_ADDRESS, BEACON_ROOTS_CODE},
        eip7702::{Authorization, SignedAuthorization},
    };
    use alloy_primitives::B256;
    use evm2::{
        AccountInfo, Inspector, NoopInspector,
        bytecode::Bytecode,
        evm::{InMemoryDB, SYSTEM_ADDRESS},
        interpreter::{Interpreter, Message, MessageResult, op as opcode},
    };
    use reth_evm_ethereum::EthEvmEnv;

    use super::*;
    use crate::{factory::TaikoEvmFactory, spec::TaikoSpecId};

    fn encode_anchor_system_call_data(base_fee_share_pctg: u64, caller_nonce: u64) -> Bytes {
        let mut bytes = Vec::with_capacity(16);
        bytes.extend_from_slice(&base_fee_share_pctg.to_be_bytes());
        bytes.extend_from_slice(&caller_nonce.to_be_bytes());
        bytes.into()
    }

    #[test]
    fn anchor_system_call_records_witness_accounts_without_warming_next_tx() {
        let golden_touch = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let chain_id = 167_000;
        let treasury = get_treasury_address(chain_id);

        let mut db = InMemoryDB::default();
        db.insert_account_info(
            &golden_touch,
            AccountInfo { nonce: 7, balance: U256::ZERO, ..Default::default() },
        );
        db.insert_account_info(
            &treasury,
            AccountInfo { nonce: 0, balance: U256::ZERO, ..Default::default() },
        );

        let mut evm = TaikoEvmFactory.create_evm(db, replay_env(chain_id));
        let marker = evm
            .transact_system_call(golden_touch, treasury, encode_anchor_system_call_data(25, 7))
            .expect("anchor system call should short-circuit successfully");
        assert!(marker.pending_state.is_empty());
        for address in [golden_touch, treasury] {
            assert!(
                evm.overlay_db().cache.accounts.contains_key(&address),
                "{address} must be recorded for witness generation"
            );
            assert!(
                !evm.state_mut().account(&address).unwrap().is_warm(),
                "{address} must be cold for the first real transaction"
            );
        }
    }

    #[test]
    fn errored_transaction_finalizes_the_journal_for_the_next_transaction() {
        let broke_caller = Address::with_last_byte(0xBC);
        let mut evm = TaikoEvmFactory.create_evm(InMemoryDB::default(), Default::default());
        // A balance failure happens after the journal has loaded the caller.
        let tx = |value| {
            Recovered::new_unchecked(
                TxEnvelope::Legacy(TxLegacy {
                    to: TxKind::Call(Address::ZERO),
                    value,
                    gas_limit: 21_000,
                    ..Default::default()
                }),
                broke_caller,
            )
        };
        assert!(matches!(
            evm.transact(&tx(U256::ONE)),
            Err(HandlerError::InsufficientFunds { .. })
        ));
        assert!(evm.state().loaded_accounts().next().is_none());
        let next = evm.transact(&tx(U256::ZERO)).unwrap().detach();
        assert!(next.result.is_success());
        assert_eq!(next.pending_state.account_info(&broke_caller).unwrap().nonce, 1);
    }

    /// Golden-touch dust balance observed on mainnet: non-zero, but far below the anchor's
    /// upfront cost of `gas_limit * gas_price` (`1_000_000 * 10_000_000 = 1e13` wei).
    const GOLDEN_TOUCH_DUST_BALANCE: u64 = 316_794_861_226;

    /// Basefee used by the replay tests, matching the anchor's gas price (wei).
    const REPLAY_BASEFEE: u64 = 10_000_000;

    fn replay_env(chain_id: u64) -> EthEvmEnv<TaikoEvmTypes> {
        fork_env(chain_id, TaikoSpecId::PACAYA)
    }

    fn fork_env(chain_id: u64, spec: TaikoSpecId) -> EthEvmEnv<TaikoEvmTypes> {
        let mut env = TaikoEvmFactory.evm_env(spec, Default::default(), chain_id);
        env.block.basefee = U256::from(REPLAY_BASEFEE);
        env.block.gas_limit = U256::from(30_000_000);
        env
    }

    fn anchor_tx(treasury: Address, nonce: u64) -> RecoveredTxEnvelope {
        let tx = TxLegacy {
            to: TxKind::Call(treasury),
            nonce,
            gas_limit: 1_000_000,
            gas_price: u128::from(REPLAY_BASEFEE),
            ..Default::default()
        };
        Recovered::new_unchecked(TxEnvelope::Legacy(tx), Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS))
    }

    fn user_tx(caller: Address, nonce: u64) -> RecoveredTxEnvelope {
        let tx = TxLegacy {
            to: TxKind::Call(Address::with_last_byte(0xB0)),
            nonce,
            gas_limit: 21_000,
            gas_price: u128::from(REPLAY_BASEFEE),
            ..Default::default()
        };
        Recovered::new_unchecked(TxEnvelope::Legacy(tx), caller)
    }

    /// Seeds a database with the golden-touch account at the given nonce plus an empty
    /// treasury account, mirroring on-chain pre-block state.
    fn replay_db(golden_touch_nonce: u64, treasury: Address) -> InMemoryDB {
        let mut db = InMemoryDB::default();
        db.insert_account_info(
            &Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS),
            AccountInfo {
                nonce: golden_touch_nonce,
                balance: U256::from(GOLDEN_TOUCH_DUST_BALANCE),
                ..Default::default()
            },
        );
        db.insert_account_info(&treasury, AccountInfo::default());
        db
    }

    #[test]
    fn etna_golden_touch_requires_funds_in_both_factories() {
        let chain_id = 167_000;
        let treasury = get_treasury_address(chain_id);
        let golden = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        for inspected in [false, true] {
            let env = fork_env(chain_id, TaikoSpecId::ETNA);
            let mut evm = if inspected {
                TaikoEvmFactory.create_evm_with_inspector(
                    replay_db(7, treasury),
                    env,
                    NoopInspector::default(),
                )
            } else {
                TaikoEvmFactory.create_evm(replay_db(7, treasury), env)
            };
            // The legacy marker call cannot restore the anchor exemption either.
            evm.transact_system_call(golden, treasury, encode_anchor_system_call_data(25, 7))
                .unwrap();
            let err =
                evm.transact(&anchor_tx(treasury, 7)).expect_err("Etna has no anchor exemption");
            assert!(matches!(err, HandlerError::InsufficientFunds { .. }));
        }
    }

    #[test]
    fn etna_funded_golden_touch_pays_fees_only_on_used_gas() {
        let chain_id = 167_000;
        let golden = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(chain_id);
        let beneficiary = Address::with_last_byte(0xBB);
        let balance = U256::from(1_000_000_000_000_000u64);
        let gas_price = u128::from(REPLAY_BASEFEE) + 1;
        let tx = Recovered::new_unchecked(
            TxEnvelope::Legacy(TxLegacy {
                gas_price,
                gas_limit: 20_000_000,
                nonce: 7,
                to: TxKind::Call(treasury),
                ..Default::default()
            }),
            golden,
        );
        let env = fork_env(chain_id, TaikoSpecId::UNZEN);
        let mut db = replay_db(7, treasury);
        db.insert_account_info(&golden, AccountInfo { balance, nonce: 7, ..Default::default() });
        let mut unzen = TaikoEvmFactory.create_evm(db.clone(), env);
        assert!(matches!(unzen.transact(&tx), Err(HandlerError::TxGasLimitGreaterThanCap { .. })));

        // At Etna the excess above the regular cap goes into the state gas reservoir.
        // This zero-value call only pays the sender base and cold recipient access.
        let fee = U256::from(15_000 * gas_price);
        let mut outcomes = Vec::new();
        for inspected in [false, true] {
            let mut env = fork_env(chain_id, TaikoSpecId::ETNA);
            env.block.beneficiary = beneficiary;
            let mut evm = if inspected {
                TaikoEvmFactory.create_evm_with_inspector(db.clone(), env, NoopInspector::default())
            } else {
                TaikoEvmFactory.create_evm(db.clone(), env)
            };
            let result = evm.transact(&tx).expect("funded ordinary call").detach();
            assert!(result.result.is_success());
            assert_eq!(result.result.tx_gas_used(), 15_000);
            assert_eq!(result.pending_state.account_info(&golden).unwrap().balance, balance - fee);
            // EIP-161 removes the touched empty treasury when finalizing native state.
            let recipient =
                result.pending_state.account_changes_for(&treasury).expect("treasury loaded");
            assert_eq!(recipient.current.map_or(U256::ZERO, |info| info.balance), U256::ZERO);
            assert_eq!(result.pending_state.account_info(&beneficiary).unwrap().balance, fee);
            outcomes.push(result);
        }
        assert_eq!(outcomes[0], outcomes[1]);
    }

    #[test]
    fn replayed_anchor_transaction_executes_without_prior_system_call() {
        // RPC trace/replay paths (`debug_trace*`, `trace_*`) create the EVM straight from the
        // factory and never issue the anchor system call, so the anchor exemption must be
        // derivable from the transaction itself plus database state.
        let chain_id = 167_000;
        let golden_touch = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(chain_id);

        for spec in [TaikoSpecId::PACAYA, TaikoSpecId::SHASTA, TaikoSpecId::UNZEN] {
            for inspected in [false, true] {
                let env = fork_env(chain_id, spec);
                let mut evm = if inspected {
                    TaikoEvmFactory.create_evm_with_inspector(
                        replay_db(7, treasury),
                        env,
                        NoopInspector::default(),
                    )
                } else {
                    TaikoEvmFactory.create_evm(replay_db(7, treasury), env)
                };

                let result = evm
                    .transact(&anchor_tx(treasury, 7))
                    .unwrap_or_else(|err| {
                        panic!(
                            "{spec:?} inspected={inspected}: anchor replay must execute: {err:?}"
                        )
                    })
                    .detach();
                assert!(result.result.is_success(), "{spec:?}: {:?}", result.result);

                let golden_touch_state = result
                    .pending_state
                    .account_info(&golden_touch)
                    .expect("golden touch must appear in the state");
                assert_eq!(
                    golden_touch_state.balance,
                    U256::from(GOLDEN_TOUCH_DUST_BALANCE),
                    "{spec:?}: anchor must not pay fees during replay"
                );
                assert_eq!(golden_touch_state.nonce, 8, "anchor must bump the nonce");
            }
        }
    }

    #[test]
    fn derived_anchor_context_only_exempts_the_snapshot_nonce() {
        // The derived context snapshots the golden-touch nonce before the anchor runs. A
        // crafted golden-touch -> treasury transaction later in the same block is a normal
        // transaction under consensus, so the replay must apply the balance check to it.
        let chain_id = 167_000;
        let treasury = get_treasury_address(chain_id);

        let mut evm = TaikoEvmFactory.create_evm(replay_db(7, treasury), replay_env(chain_id));

        assert!(
            evm.transact(&anchor_tx(treasury, 7))
                .expect("anchor must execute during replay")
                .commit()
                .is_success()
        );

        let err = evm
            .transact(&anchor_tx(treasury, 8))
            .expect_err("a follow-up golden-touch tx must not inherit the anchor exemption");
        assert!(
            matches!(err, HandlerError::InsufficientFunds { .. }),
            "expected a balance-check failure, got: {err:?}"
        );
    }

    #[test]
    fn derived_anchor_context_does_not_apply_base_fee_sharing() {
        // The basefee-share percentage comes from block extra data, which only the
        // authoritative anchor system call knows. A derived replay context must keep the
        // pre-existing replay behavior of not redistributing basefee income.
        let chain_id = 167_000;
        let treasury = get_treasury_address(chain_id);
        let alice = Address::with_last_byte(0xA1);

        let mut db = replay_db(7, treasury);
        db.insert_account_info(
            &alice,
            AccountInfo { balance: U256::from(10).pow(U256::from(18)), ..Default::default() },
        );
        let mut evm = TaikoEvmFactory.create_evm(db, replay_env(chain_id));

        assert!(
            evm.transact(&anchor_tx(treasury, 7))
                .expect("anchor must execute during replay")
                .commit()
                .is_success()
        );

        let result =
            evm.transact(&user_tx(alice, 0)).expect("funded user tx must execute").detach();
        assert!(result.result.is_success(), "user tx must succeed: {:?}", result.result);
        assert!(
            result
                .pending_state
                .account_info(&treasury)
                .is_none_or(|account| account.balance.is_zero()),
            "derived context must not route basefee income to the treasury"
        );
    }

    #[test]
    fn fresh_replay_evm_still_exempts_crafted_golden_touch_tx_after_anchor() {
        // KNOWN LIMITATION, deliberately pinned: reth's tracing helpers create a fresh EVM per
        // transaction (`debug_traceBlock*`) or for the traced target (`debug_traceTransaction`),
        // sharing only the database between instances. A fresh EVM created after the real
        // anchor committed sees the advanced golden-touch nonce and re-derives the anchor
        // context from it, so a deliberately crafted golden-touch -> treasury transaction
        // placed later in the block is wrongly exempted here, while consensus executes it as a
        // fee-paying normal transaction. Real anchors are unaffected in every topology: the
        // anchor system-call marker commits no state, so a block-start EVM always sees the
        // pre-anchor nonce.
        //
        // Closing this requires the block-start golden-touch nonce (block-position metadata)
        // to be carried through the EVM environment. When that lands, this test must flip to
        // assert that the balance check applies to the crafted transaction again.
        let chain_id = 167_000;
        let golden_touch = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(chain_id);

        // EVM #1 replays the real anchor (nonce 7) and commits it, advancing the golden-touch
        // nonce to 8 in the shared database.
        let mut evm = TaikoEvmFactory.create_evm(replay_db(7, treasury), replay_env(chain_id));
        assert!(
            evm.transact(&anchor_tx(treasury, 7))
                .expect("anchor must execute during replay")
                .commit()
                .is_success()
        );
        let env = replay_env(chain_id);
        let db = evm.overlay_db_mut();

        // EVM #2 mirrors tracing a later crafted golden-touch -> treasury transaction: a fresh
        // instance over the same database. The snapshot protection covered by
        // `derived_anchor_context_only_exempts_the_snapshot_nonce` does not carry over.
        let mut fresh_evm = TaikoEvmFactory.create_evm(db, env);
        let result = fresh_evm
            .transact(&anchor_tx(treasury, 8))
            .expect("fresh EVM wrongly exempts the crafted tx (see known limitation above)")
            .detach();
        assert!(result.result.is_success(), "crafted tx executes: {:?}", result.result);
        assert_eq!(
            result.pending_state.account_info(&golden_touch).expect("golden touch state").balance,
            U256::from(GOLDEN_TOUCH_DUST_BALANCE),
            "fresh EVM grants the fee exemption; consensus would charge gas fees here"
        );
    }

    #[test]
    fn system_call_context_shares_base_fee_for_regular_transactions() {
        // The authoritative context installed by the anchor system call must keep sharing
        // basefee income between coinbase and treasury for non-anchor transactions.
        let chain_id = 167_000;
        let golden_touch = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(chain_id);
        let alice = Address::with_last_byte(0xA1);

        let mut db = replay_db(7, treasury);
        db.insert_account_info(
            &alice,
            AccountInfo { balance: U256::from(10).pow(U256::from(18)), ..Default::default() },
        );
        let mut evm = TaikoEvmFactory.create_evm(db, replay_env(chain_id));

        evm.transact_system_call(golden_touch, treasury, encode_anchor_system_call_data(25, 7))
            .expect("anchor system call must succeed");

        let result =
            evm.transact(&user_tx(alice, 0)).expect("funded user tx must execute").detach();
        assert!(result.result.is_success(), "user tx must succeed: {:?}", result.result);

        let base_fee_income = U256::from(21_000u64) * U256::from(REPLAY_BASEFEE);
        let coinbase_share = base_fee_income * U256::from(25u64) / U256::from(100u64);
        assert_eq!(
            result
                .pending_state
                .account_info(&treasury)
                .expect("treasury must be rewarded")
                .balance,
            base_fee_income - coinbase_share,
            "treasury must receive the non-coinbase share of the basefee income"
        );
    }

    const PROBE: Address = Address::with_last_byte(0xC0);

    /// `GAS PUSH1 0 SSTORE STOP`: stores the gas left after `GAS` in slot 0.
    const GAS_PROBE: [u8; 5] = [opcode::GAS, opcode::PUSH1, 0, opcode::SSTORE, opcode::STOP];

    fn etna_env() -> EthEvmEnv<TaikoEvmTypes> {
        fork_env(167_001, TaikoSpecId::ETNA)
    }

    fn insert_code(db: &mut InMemoryDB, address: Address, code: impl Into<Bytes>) {
        db.insert_account_info(
            &address,
            AccountInfo::default().with_code(Bytecode::new_raw(code.into())),
        );
    }

    fn slot_value(result: &TxResultWithState<TaikoEvmTypes>, address: Address, slot: u64) -> U256 {
        result
            .pending_state
            .account_changes_for(&address)
            .unwrap()
            .storage
            .slots
            .get(&U256::from(slot))
            .unwrap_or_else(|| panic!("slot {slot} of {address} was not accessed"))
            .value
            .current
    }

    #[derive(Debug, Default)]
    struct CountingInspector {
        calls: usize,
        steps: usize,
    }

    impl Inspector<TaikoEvmTypes> for CountingInspector {
        fn step(&mut self, _interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
            self.steps += 1;
        }

        fn call(
            &mut self,
            _interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
            _inputs: &mut Message<TaikoEvmTypes>,
        ) -> Option<MessageResult<TaikoEvmTypes>> {
            self.calls += 1;
            None
        }
    }

    #[test]
    fn delegation_and_authorization_match_pre_migration_execution() {
        let caller = Address::repeat_byte(0xaa);
        let delegate = Address::repeat_byte(0xbb);
        let auth = SignedAuthorization::new_unchecked(
            Authorization { chain_id: U256::from(167_001), address: delegate, nonce: 0 },
            0,
            U256::ONE,
            U256::from(2),
        );
        let target = auth.recover_authority().unwrap();

        for (spec, existing, expected_gas) in [
            (TaikoSpecId::SHASTA, true, 21_016),
            (TaikoSpecId::SHASTA, false, 0),
            (TaikoSpecId::UNZEN, true, 21_016),
            (TaikoSpecId::UNZEN, false, 46_016),
            (TaikoSpecId::ETNA, true, 18_016),
            (TaikoSpecId::ETNA, false, 253_622),
        ] {
            let mut db = InMemoryDB::default();
            db.insert_account_info(
                &caller,
                AccountInfo::default().with_balance(U256::from(10u64.pow(18))),
            );
            insert_code(&mut db, delegate, "0x602a5f5260205ff3".parse::<Bytes>().unwrap());
            let envelope = if existing {
                db.insert_account_info(
                    &target,
                    AccountInfo::default().with_code(Bytecode::new_eip7702(delegate)),
                );
                TxEnvelope::Eip1559(TxEip1559 {
                    chain_id: 167_001,
                    to: TxKind::Call(target),
                    gas_limit: 2_000_000,
                    max_fee_per_gas: u128::from(REPLAY_BASEFEE),
                    ..Default::default()
                })
            } else {
                TxEnvelope::from(TxEip7702 {
                    chain_id: 167_001,
                    to: target,
                    gas_limit: 2_000_000,
                    max_fee_per_gas: u128::from(REPLAY_BASEFEE),
                    authorization_list: vec![auth.clone()],
                    ..Default::default()
                })
            };
            let mut evm = TaikoEvmFactory.create_evm(db, fork_env(167_001, spec));
            let tx = Recovered::new_unchecked(envelope, caller);
            let result = evm.transact(&tx).map(|tx| tx.discard());
            if spec == TaikoSpecId::SHASTA && !existing {
                assert!(matches!(result, Err(HandlerError::UnsupportedTransactionType(4))));
                continue;
            }
            let result = result.unwrap();
            assert!(result.is_success());
            assert_eq!(result.tx_gas_used(), expected_gas, "{spec:?} existing={existing}");
            assert_eq!(result.output.as_ref(), U256::from(42).to_be_bytes::<32>());
            assert_eq!(
                evm.meter().map(|meter| meter.tx_zk_gas_used()),
                (spec == TaikoSpecId::UNZEN).then_some(280),
            );
        }
    }

    #[test]
    fn unzen_gas_refunds_logs_and_fee_split_match_pre_migration_execution() {
        // Expected gas, refunds and balances come from the same transactions on 284fcd72.
        // Clear slot zero, emit LOG1(0xaa, 42), then return, revert or halt.
        let caller = Address::with_last_byte(0xA1);
        let beneficiary = Address::with_last_byte(0xBB);
        let treasury = get_treasury_address(167_001);
        let tx = Recovered::new_unchecked(
            TxEnvelope::Eip1559(TxEip1559 {
                chain_id: 167_001,
                to: TxKind::Call(PROBE),
                value: U256::from(17),
                gas_limit: 600_000,
                max_fee_per_gas: 5_000,
                max_priority_fee_per_gas: 17,
                ..Default::default()
            }),
            caller,
        );
        for (stop, suffix, gas, refund, zk, reward, treasury_fee) in [
            (InstrStop::Return, "60205ff3", 22_234, 4_800, 271_430, 939_386, 1_684_226),
            (InstrStop::Revert, "60205ffd", 27_034, 0, 271_430, 1_142_186, 2_047_826),
            (InstrStop::InvalidFEOpcode, "fe", 600_000, 0, 271_377, 25_350_000, 45_450_000),
        ] {
            let code = format!("0x5f5f55602a5f5260aa60205fa1{suffix}").parse::<Bytes>().unwrap();
            for inspected in [false, true] {
                let mut db = InMemoryDB::default();
                db.insert_account_info(
                    &caller,
                    AccountInfo { balance: U256::from(10u64.pow(18)), ..Default::default() },
                );
                db.insert_account_info(
                    &PROBE,
                    AccountInfo { balance: U256::from(4_096), ..Default::default() }
                        .with_code(Bytecode::new_raw(code.clone())),
                );
                db.insert_account_storage(&PROBE, &U256::ZERO, &U256::from(0x1234));
                insert_code(&mut db, treasury, [opcode::STOP]);

                let mut env = fork_env(167_001, TaikoSpecId::UNZEN);
                env.block.basefee = U256::from(101);
                env.block.beneficiary = beneficiary;
                let mut evm = TaikoEvmFactory.create_evm(db, env);
                if inspected {
                    reth_evm::Evm::set_inspector(&mut evm, NoopInspector::default());
                }
                evm.set_anchor_context(25).unwrap();
                evm.set_per_transact_zk_gas_reset_enabled(false);
                evm.charge_tx_intrinsic_zk_gas().unwrap();
                let result = evm.transact(&tx).unwrap().commit();
                assert_eq!(evm.commit_transaction_zk_gas().unwrap(), Some(zk));
                assert_eq!(result.stop, stop);
                assert_eq!(result.tx_gas_used(), gas);
                assert_eq!(result.final_refunded(), refund);
                assert_eq!(result.total_gas_spent, gas + refund);
                let success = stop == InstrStop::Return;
                assert_eq!(result.is_success(), success);
                assert_eq!(result.logs.len(), usize::from(success));
                if success {
                    let log = &result.logs[0];
                    assert_eq!(log.address, PROBE);
                    assert_eq!(log.data.topics(), &[B256::with_last_byte(0xAA)]);
                    assert_eq!(log.data.data, result.output);
                }
                if stop == InstrStop::InvalidFEOpcode {
                    assert!(result.output.is_empty());
                } else {
                    assert_eq!(result.output.as_ref(), B256::with_last_byte(42).as_slice());
                }
                let value = if success { 17 } else { 0 };
                let sender = evm.read_account_info(&caller).unwrap().unwrap();
                assert_eq!(sender.nonce, 1);
                assert_eq!(sender.balance, U256::from(10u64.pow(18) - gas * 118 - value));
                for (address, balance) in
                    [(PROBE, 4_096 + value), (beneficiary, reward), (treasury, treasury_fee)]
                {
                    assert_eq!(
                        evm.read_account_info(&address).unwrap().unwrap().balance,
                        U256::from(balance)
                    );
                }
                let slot = evm.state_mut().read_committed_storage(&PROBE, &U256::ZERO).unwrap();
                assert_eq!(slot, if success { U256::ZERO } else { U256::from(0x1234) });
            }
        }
    }

    #[test]
    fn etna_caps_regular_gas_but_allows_a_larger_state_reservoir() {
        // Use a synthetic high-limit block to distinguish Etna from Ethereum's 2^32 - 1 cap.
        let gas_limit = 1u64 << 32;
        let mut env = TaikoEvmFactory.evm_env(TaikoSpecId::ETNA, Default::default(), 167_001);
        env.block.gas_limit = U256::from(gas_limit);
        assert_eq!(env.version.tx_gas_caps(), (u64::MAX, 1 << 24));
        let mut db = InMemoryDB::default();
        insert_code(&mut db, PROBE, [opcode::STOP]);
        let mut evm = TaikoEvmFactory.create_evm(db, env);
        let tx = Recovered::new_unchecked(
            TxEnvelope::Legacy(TxLegacy {
                gas_limit,
                to: TxKind::Call(PROBE),
                ..Default::default()
            }),
            Address::with_last_byte(0xA1),
        );
        let result = evm.transact(&tx).unwrap().commit();
        assert!(result.is_success());
        assert_eq!(result.tx_gas_used(), 15_000);
    }

    #[test]
    fn reth_inspector_replacement_preserves_unzen_metering() {
        let caller = Address::with_last_byte(0xA1);
        let mut db = InMemoryDB::default();
        insert_code(&mut db, PROBE, GAS_PROBE);
        db.insert_account_info(
            &caller,
            AccountInfo { balance: U256::from(10u64.pow(18)), ..Default::default() },
        );
        let mut evm = TaikoEvmFactory.create_evm(db, fork_env(167_000, TaikoSpecId::UNZEN));
        let tx = Recovered::new_unchecked(
            TxEnvelope::Legacy(TxLegacy {
                to: TxKind::Call(PROBE),
                gas_limit: 100_000,
                gas_price: u128::from(REPLAY_BASEFEE),
                ..Default::default()
            }),
            caller,
        );
        let plain = reth_evm::Evm::transact(&mut evm, &tx).unwrap();
        let zk = evm.meter().unwrap().tx_zk_gas_used();
        assert!(plain.result.is_success() && zk > 0);

        reth_evm::Evm::set_inspector(&mut evm, CountingInspector::default());
        let (borrowed, result) =
            reth_evm::Evm::transact_with_inspector(&mut evm, &tx, CountingInspector::default())
                .unwrap();
        assert!(borrowed.steps > 0);
        assert_eq!(result, plain);
        assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), zk);
        assert_eq!(evm.inspector_mut::<CountingInspector>().unwrap().steps, 0);

        assert_eq!(reth_evm::Evm::transact(&mut evm, &tx).unwrap(), plain);
        assert_eq!(evm.inspector_mut::<CountingInspector>().unwrap().steps, borrowed.steps);
        assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), zk);
        assert!(reth_evm::Evm::take_inspector(&mut evm).is_some());
        assert_eq!(reth_evm::Evm::transact(&mut evm, &tx).unwrap(), plain);
        assert_eq!(evm.meter().unwrap().tx_zk_gas_used(), zk);
    }

    #[test]
    fn anchor_bytecode_observes_the_real_caller_balance_and_price() {
        let chain_id = 167_000;
        let treasury = get_treasury_address(chain_id);
        let mut db = replay_db(7, treasury);
        // Return the caller's balance and effective gas price in two words.
        insert_code(
            &mut db,
            treasury,
            [
                opcode::CALLER,
                opcode::BALANCE,
                opcode::PUSH0,
                opcode::MSTORE,
                opcode::GASPRICE,
                opcode::PUSH1,
                32,
                opcode::MSTORE,
                opcode::PUSH1,
                64,
                opcode::PUSH0,
                opcode::RETURN,
            ],
        );
        let mut evm = TaikoEvmFactory.create_evm(db, fork_env(chain_id, TaikoSpecId::UNZEN));
        evm.set_anchor_context(25).unwrap();
        let output = evm.call_tx(&anchor_tx(treasury, 7)).unwrap();
        assert!(output.is_success());
        assert_eq!(
            U256::from_be_slice(&output.output[..32]),
            U256::from(GOLDEN_TOUCH_DUST_BALANCE)
        );
        assert_eq!(U256::from_be_slice(&output.output[32..]), U256::from(REPLAY_BASEFEE));
    }

    #[test]
    fn etna_zero_treasury_credit_does_not_create_an_access() {
        let chain_id = 167_000;
        let caller = Address::with_last_byte(0xA1);
        let mut db = InMemoryDB::default();
        db.insert_account_info(
            &caller,
            AccountInfo { balance: U256::from(10u64.pow(18)), ..Default::default() },
        );
        let mut evm = TaikoEvmFactory.create_evm(db, fork_env(chain_id, TaikoSpecId::ETNA));
        let result = evm.transact(&user_tx(caller, 0)).unwrap().detach();
        assert!(result.result.is_success());
        assert!(
            result.pending_state.account_changes_for(&get_treasury_address(chain_id)).is_none()
        );
    }

    #[test]
    fn etna_unmetered_call_has_no_ethereum_system_reservoir() {
        let mut db = InMemoryDB::default();
        insert_code(&mut db, PROBE, GAS_PROBE);
        let mut evm = TaikoEvmFactory.create_evm(db, etna_env());
        // A fresh SSTORE costs more than 50,000 state gas. Ethereum system calls receive
        // a separate reservoir that would let this write succeed.
        let output = evm
            .transact_unmetered_system_call(SYSTEM_ADDRESS, PROBE, Bytes::new(), 50_000)
            .unwrap();
        assert!(output.result.is_halt());
        assert_eq!(output.result.tx_gas_used(), 50_000);
        assert!(!output.pending_state.account_changes_for(&PROBE).unwrap().is_changed());
    }

    #[test]
    fn unmetered_system_call_starts_with_a_transaction_access_set() {
        let beneficiary = Address::with_last_byte(0xBB);
        let accessed = [
            SYSTEM_ADDRESS,
            beneficiary,
            Address::with_last_byte(0x01),
            PROBE,
            BEACON_ROOTS_ADDRESS,
            HISTORY_STORAGE_ADDRESS,
            Address::with_last_byte(0x99),
        ];
        // For each address, stores the gas difference around `PUSH20 a BALANCE POP GAS`, which
        // is the BALANCE cost plus 7: 107 for a warm address and 3,007 for a cold one.
        let mut code = Vec::new();
        for (slot, address) in (0u8..).zip(accessed) {
            code.extend_from_slice(&[opcode::GAS, opcode::PUSH20]);
            code.extend_from_slice(address.as_slice());
            code.extend_from_slice(&[
                opcode::BALANCE,
                opcode::POP,
                opcode::GAS,
                opcode::SWAP1,
                opcode::SUB,
                opcode::PUSH1,
                slot,
                opcode::SSTORE,
            ]);
        }
        code.push(opcode::STOP);
        let mut db = InMemoryDB::default();
        insert_code(&mut db, BEACON_ROOTS_ADDRESS, BEACON_ROOTS_CODE.clone());
        insert_code(&mut db, PROBE, code);
        let mut env = etna_env();
        env.block.beneficiary = beneficiary;
        let mut evm = TaikoEvmFactory.create_evm(db, env);

        // The beacon-root write accesses its contract first; none of that may carry over.
        let write = evm
            .transact_system_call(SYSTEM_ADDRESS, BEACON_ROOTS_ADDRESS, B256::repeat_byte(1).into())
            .expect("the beacon-root write must execute");
        assert!(write.result.is_success(), "{:?}", write.result);
        evm.commit_source(&write.pending_state);

        let result = evm
            .transact_unmetered_system_call(
                SYSTEM_ADDRESS,
                PROBE,
                Bytes::new(),
                ETNA_BLOCK_START_CALL_GAS,
            )
            .expect("the call must execute");

        assert!(result.result.is_success(), "{:?}", result.result);
        let costs: Vec<_> =
            (0..accessed.len() as u64).map(|slot| slot_value(&result, PROBE, slot)).collect();
        assert_eq!(costs, [107u64, 107, 107, 107, 3_007, 3_007, 3_007].map(U256::from));
    }

    #[test]
    fn unmetered_system_call_starts_with_empty_transient_storage() {
        // Copies transient slot 0 into storage slot 0, then sets transient slot 0 to 1.
        let mut db = InMemoryDB::default();
        insert_code(
            &mut db,
            PROBE,
            [
                opcode::PUSH1,
                0,
                opcode::TLOAD,
                opcode::PUSH1,
                0,
                opcode::SSTORE,
                opcode::PUSH1,
                1,
                opcode::PUSH1,
                0,
                opcode::TSTORE,
                opcode::STOP,
            ],
        );
        let mut evm = TaikoEvmFactory.create_evm(db, etna_env());

        for run in ["first", "second"] {
            let result = evm
                .transact_unmetered_system_call(
                    SYSTEM_ADDRESS,
                    PROBE,
                    Bytes::new(),
                    ETNA_BLOCK_START_CALL_GAS,
                )
                .expect("the call must execute");
            assert!(result.result.is_success(), "{run} call: {:?}", result.result);
            assert_eq!(
                slot_value(&result, PROBE, 0),
                U256::ZERO,
                "{run} call saw transient storage"
            );
        }
    }

    #[test]
    fn unmetered_system_call_bypasses_the_inspector() {
        let sender = Address::with_last_byte(0xA1);
        let db = || {
            let mut db = InMemoryDB::default();
            insert_code(&mut db, PROBE, GAS_PROBE);
            db.insert_account_info(
                &sender,
                AccountInfo { balance: U256::from(10).pow(U256::from(18)), ..Default::default() },
            );
            db
        };
        let plain = TaikoEvmFactory
            .create_evm(db(), etna_env())
            .transact_unmetered_system_call(
                SYSTEM_ADDRESS,
                PROBE,
                Bytes::new(),
                ETNA_BLOCK_START_CALL_GAS,
            )
            .expect("the plain call must execute");
        let mut evm = TaikoEvmFactory.create_evm_with_inspector(
            db(),
            etna_env(),
            CountingInspector::default(),
        );

        let inspected = evm
            .transact_unmetered_system_call(
                SYSTEM_ADDRESS,
                PROBE,
                Bytes::new(),
                ETNA_BLOCK_START_CALL_GAS,
            )
            .expect("the inspected call must execute");

        assert!(inspected.result.is_success(), "{:?}", inspected.result);
        assert_eq!(inspected.pending_state, plain.pending_state);
        assert_eq!(slot_value(&inspected, PROBE, 0), U256::from(ETNA_BLOCK_START_CALL_GAS - 2));
        let tracer = evm.inspector_mut::<CountingInspector>().unwrap();
        assert_eq!((tracer.calls, tracer.steps), (0, 0));
        // A transaction on the same EVM reaches the inspector.
        let tx = Recovered::new_unchecked(
            TxEnvelope::Legacy(TxLegacy {
                to: TxKind::Call(PROBE),
                gas_limit: 200_000,
                gas_price: u128::from(REPLAY_BASEFEE),
                ..Default::default()
            }),
            sender,
        );
        assert!(evm.call_tx(&tx).unwrap().is_success());
        let tracer = evm.inspector_mut::<CountingInspector>().unwrap();
        assert!(tracer.calls > 0 && tracer.steps > 0);
    }
}
