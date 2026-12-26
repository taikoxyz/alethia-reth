//! Taiko block executor integrating anchor pre-execution and tx filtering.
use alethia_reth_chainspec::spec::TaikoChainSpec;
use alethia_reth_evm::evm::{TaikoEvm, TaikoEvmTypes};
#[cfg(feature = "prover")]
use alloy_consensus::transaction::Recovered;
use alloy_consensus::{Transaction, TxReceipt};
use alloy_eips::{
    Encodable2718,
    eip2935::HISTORY_STORAGE_ADDRESS,
    eip4788::{BEACON_ROOTS_ADDRESS, SYSTEM_ADDRESS},
    eip7685::Requests,
    eip7825::MAX_TX_GAS_LIMIT_OSAKA,
    eip7928::{BlockAccessIndex, BlockAccessList},
};
use alloy_primitives::{Address, Bytes, U256, Uint, map::B256Set};
use evm2::{
    EvmFeatures, TxResult, TxResultWithState, TxStateChanges,
    block::ethereum::{
        EthTransactionResultWithState,
        execution::{commit_detached_transaction, map_transaction_error},
    },
    evm::Bal,
};
use reth_chainspec::EthChainSpec;
use reth_ethereum_primitives::{Receipt, TransactionSigned};
use reth_evm::{
    BlockExecutionError, BlockExecutionOutput, BlockExecutor, BlockValidationError, BundleState,
    CommitChanges, ExecutorTx, GasOutput, ReceiptBuilder, ReceiptBuilderCtx, RecoveredTx,
};
use reth_evm_ethereum::RethReceiptBuilder;
use reth_execution_types::{BlockExecutionResult, BlockState, StateUpdate};
use std::sync::Arc;

use crate::factory::TaikoBlockExecutionCtx;
use alethia_reth_chainspec::spec::{MissingEtnaStakingAddress, TaikoExecutorSpec};
pub use alethia_reth_evm::zk_gas::adapter::ZkGasLimitExceeded;
use alethia_reth_evm::{
    alloy::{TAIKO_GOLDEN_TOUCH_ADDRESS, TaikoAnchorEvm, TaikoSystemCallEvm, TaikoZkGasEvm},
    zk_gas::meter::ZkGasOutcome,
};
use alethia_reth_primitives::{
    decode_shasta_basefee_sharing_pctg,
    etna::{
        ETNA_BLOCK_START_CALL_GAS, ETNA_SYSTEM_CALLER, etna_block_start_calldata,
        validate_etna_extra_data, validate_etna_root,
    },
};

/// Block execution artifacts for transactions that were accepted by prover filtering.
#[cfg(feature = "prover")]
#[derive(Debug)]
pub struct CommittedBlockExecutionOutcome<T, R> {
    /// Execution result after applying all committed transactions.
    pub execution_result: BlockExecutionResult<R>,
    /// State changes accumulated from system calls and committed transactions.
    pub state: BundleState,
    /// Accesses from the same system calls and committed transactions when enabled.
    pub block_access_list: Option<BlockAccessList>,
    /// Transactions that were accepted by the executor and included in execution.
    pub committed_transactions: Vec<Recovered<T>>,
}

/// Dedicated block-execution error raised when imported `header.difficulty` does not match
/// the recomputed finalized block zk gas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZkGasDifficultyMismatch {
    /// Difficulty carried by the imported block header.
    pub expected: U256,
    /// Finalized block zk gas recomputed during execution.
    pub got: U256,
}

impl std::fmt::Display for ZkGasDifficultyMismatch {
    /// Formats the dedicated zk gas difficulty mismatch message.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "zk gas header difficulty mismatch: expected {}, got {}", self.expected, self.got)
    }
}

impl std::error::Error for ZkGasDifficultyMismatch {}

/// Returns `true` when `error` represents the dedicated zk gas truncation condition.
pub fn is_zk_gas_limit_exceeded(error: &BlockExecutionError) -> bool {
    match error {
        BlockExecutionError::Internal(err) => err.is_other::<ZkGasLimitExceeded>(),
        _ => false,
    }
}

/// Returns `true` when `error` represents a zk gas difficulty commitment mismatch.
pub fn is_zk_gas_difficulty_mismatch(error: &BlockExecutionError) -> bool {
    match error {
        BlockExecutionError::Internal(err) => err.is_other::<ZkGasDifficultyMismatch>(),
        _ => false,
    }
}

/// Returns `true` when `error` is the kind of failure that prover-style execution tolerates for a
/// non-anchor transaction by skipping it: zk gas truncation, an invalid transaction, or a gas limit
/// exceeding the block's remaining gas.
///
/// This is the single definition of the recoverable error set, shared by the prover executor's
/// `try_execute_filtered` and the tx-list witness debug RPC, so the two cannot drift when a new
/// recoverable variant is added. Callers remain responsible for never applying it to the anchor
/// transaction, which must always be fatal.
pub fn is_recoverable_non_anchor_tx_error(error: &BlockExecutionError) -> bool {
    is_zk_gas_limit_exceeded(error) ||
        matches!(
            error,
            BlockExecutionError::Validation(
                BlockValidationError::InvalidTx { .. } |
                    BlockValidationError::TransactionGasLimitMoreThanAvailableBlockGas { .. }
            )
        )
}

/// Gas committed to a block or a transaction list. Receipts track the sender's charge separately.
#[derive(Clone, Copy, Debug, Default)]
pub struct BlockGas {
    /// Gas charged before Etna, then execution gas before refunds with the calldata floor.
    execution: u64,
    /// Net state creation gas. Only Etna reserves this second dimension.
    state: Option<u64>,
}

impl BlockGas {
    /// Gas reported in the header or the pool's list estimate.
    pub fn used(self) -> u64 {
        self.execution.max(self.state.unwrap_or_default())
    }

    /// Projects the header gas counters if this transaction is committed.
    pub fn with_transaction<E>(mut self, gas: &evm2::TxResultExt<E>) -> Self {
        if let Some(state) = &mut self.state {
            self.execution += gas.execution_gas_spent();
            *state += gas.state_gas_spent();
        } else {
            self.execution += gas.tx_gas_used();
        }
        self
    }

    /// Largest transaction gas limit that fits both reservations (EIP-8037).
    pub(crate) fn available(self, limit: u64) -> u64 {
        let execution = limit - self.execution;
        let Some(state) = self.state else { return execution };
        // Only the execution reservation is capped. State must cover the full transaction limit.
        let state = limit - state;
        if execution >= MAX_TX_GAS_LIMIT_OSAKA { state } else { execution.min(state) }
    }

    /// Isolates the current list when one executor simulates several consecutive lists.
    #[cfg(feature = "net")]
    pub(crate) fn since(self, start: Self) -> Self {
        Self {
            execution: self.execution - start.execution,
            state: self.state.zip(start.state).map(|(end, start)| end - start),
        }
    }
}

/// Whether the executor still needs its once-per-block initialization.
#[derive(PartialEq, Eq)]
enum BlockStart {
    /// The caller must run pre-execution before any anchor can receive a fee exemption.
    Pending,
    /// Reth may replay transactions on top of pre-execution writes from a different executor.
    LazyAnchor,
    /// The legacy anchor context is installed or Etna's block-start step is complete.
    Applied,
}

/// Block executor for Taiko network.
pub struct TaikoBlockExecutor<'a, Spec = Arc<TaikoChainSpec>> {
    /// Reference to the specification object.
    spec: Spec,

    /// Context for block execution.
    pub ctx: TaikoBlockExecutionCtx<'a>,
    /// Inner EVM.
    evm: TaikoEvm<'a>,
    /// Block-wide changes accumulated from accepted transactions and system calls.
    state: BlockState,
    /// Optional observer of committed writes, for incremental state root calculation.
    state_hook: Option<Box<dyn FnMut(StateUpdate) + Send>>,
    /// Encodes transaction results as typed Ethereum receipts.
    receipt_builder: RethReceiptBuilder,

    /// Receipts of executed transactions.
    receipts: Vec<Receipt>,
    /// Committed block gas for admission and the header (CONS-3.1-16).
    gas: BlockGas,
    /// Flag indicating that zk gas exhausted the block and later transactions must not run.
    zk_gas_exhausted: bool,
    /// Keeps the anchor nonce fixed once execution starts and prevents duplicate staking calls.
    block_start: BlockStart,
}

impl<'a, Spec> TaikoBlockExecutor<'a, Spec> {
    /// Takes over anchor initialization and transaction-level zk gas accounting from replay mode.
    pub fn new(
        mut evm: TaikoEvm<'a>,
        ctx: TaikoBlockExecutionCtx<'a>,
        spec: Spec,
        receipt_builder: RethReceiptBuilder,
    ) -> Self {
        evm.set_anchor_ctx_derivation_enabled(false);
        evm.set_per_transact_zk_gas_reset_enabled(false);
        let state = evm.version().feature(EvmFeatures::EIP8037).then_some(0);
        Self {
            evm,
            ctx,
            receipts: Vec::new(),
            gas: BlockGas { execution: 0, state },
            zk_gas_exhausted: false,
            state: BlockState::new(),
            state_hook: None,
            spec,
            receipt_builder,
            block_start: BlockStart::Pending,
        }
    }

    /// Synchronizes the finalized zk gas total from the EVM meter into the execution
    /// context that the assembler later reads.
    fn sync_finalized_block_zk_gas(&self) {
        if let Some(zk_gas) = self.evm.block_zk_gas_used() {
            self.ctx.set_finalized_block_zk_gas(zk_gas);
        }
    }

    /// Reserves finalized block zk gas without executing or committing a transaction.
    ///
    /// This supports simulations that need to preserve budget for a mandatory transaction they
    /// cannot execute. Only Unzen EVMs have a meter; elsewhere the reservation is a successful
    /// no-op.
    pub fn reserve_block_zk_gas(&mut self, amount: u64) -> Result<(), BlockExecutionError> {
        match self.evm.reserve_block_zk_gas(amount) {
            Ok(Some(zk_gas)) => self.ctx.set_finalized_block_zk_gas(zk_gas),
            Ok(None) => {}
            Err(ZkGasOutcome::LimitExceeded) => {
                return Err(BlockExecutionError::other(ZkGasLimitExceeded));
            }
        }
        Ok(())
    }

    /// Discards any in-flight zk gas for the current transaction while preserving the committed
    /// block total.
    fn reset_current_transaction_zk_gas(&mut self) {
        self.evm.reset_transaction_zk_gas();
        self.sync_finalized_block_zk_gas();
    }

    /// Commits the current transaction's zk gas before publishing any of its state.
    fn commit_current_transaction_zk_gas(&mut self) -> Result<(), BlockExecutionError> {
        match self.evm.commit_transaction_zk_gas() {
            Ok(Some(zk_gas)) => self.ctx.set_finalized_block_zk_gas(zk_gas),
            Ok(None) => {}
            Err(ZkGasOutcome::LimitExceeded) => return Err(self.exhaust_zk_gas()),
        }
        Ok(())
    }

    /// Discards this transaction and prevents later execution until pool selection resets the flag.
    fn exhaust_zk_gas(&mut self) -> BlockExecutionError {
        self.zk_gas_exhausted = true;
        self.reset_current_transaction_zk_gas();
        BlockExecutionError::other(ZkGasLimitExceeded)
    }

    /// Positions the builder at the next committed transaction, skipping discarded candidates.
    /// A parallel worker instead uses the index set by the engine to read the supplied BAL.
    fn set_transaction_block_access_index(&mut self) {
        if self.evm.state().bal_builder().is_some() {
            self.evm
                .state_mut()
                .set_bal_index(BlockAccessIndex::from_tx_index(self.receipts.len() as u64));
        }
    }

    /// Publishes accepted changes to the EVM overlay, the block bundle and the optional state hook.
    fn commit_state(
        &mut self,
        output: TxResultWithState<TaikoEvmTypes>,
    ) -> TxResult<TaikoEvmTypes> {
        let hook = &mut self.state_hook;
        commit_detached_transaction(
            &mut self.evm,
            &mut self.state,
            hook.is_some(),
            &mut |update| {
                if let Some(hook) = hook {
                    hook(update);
                }
            },
            output,
        )
    }

    /// Validates the imported header difficulty, when present, against the finalized block
    /// zk gas recomputed by execution.
    fn validate_expected_zk_gas_difficulty(&self) -> Result<(), BlockExecutionError> {
        let Some(expected) = self.ctx.expected_difficulty() else { return Ok(()) };
        let got = U256::from(self.ctx.finalized_block_zk_gas());
        if got == expected {
            return Ok(());
        }

        Err(BlockExecutionError::other(ZkGasDifficultyMismatch { expected, got }))
    }
}

/// Executor hooks that let transaction selection keep filling a block after one candidate
/// overflows the zk gas budget.
///
/// Block import, sealing and prover execution never use these hooks, so they keep stopping at the
/// first zk gas overflow.
pub trait TxSelectionExecutor {
    /// Snapshots committed gas so each list can enforce its own reservations.
    fn block_gas(&self) -> BlockGas;

    /// Clears the zk gas exhaustion an overflowed transaction left, so the next candidate can run.
    /// Only transaction selection may call this; block execution must keep stopping at the first
    /// overflow. Call it only between transactions, after an overflow error: it discards the
    /// in-flight zk gas.
    fn clear_zk_gas_exhaustion(&mut self);

    /// Returns whether the block zk gas budget can still pay another transaction's intrinsic
    /// charge. Always true without a zk gas meter.
    fn can_fit_another_transaction_zk_gas(&self) -> bool;
}

impl<Spec> TxSelectionExecutor for TaikoBlockExecutor<'_, Spec> {
    /// Returns gas committed so far, excluding discarded candidates.
    fn block_gas(&self) -> BlockGas {
        self.gas
    }

    /// Drops the sticky exhaustion flag and discards the overflowed transaction's in-flight zk
    /// gas, keeping the committed block total.
    fn clear_zk_gas_exhaustion(&mut self) {
        self.zk_gas_exhausted = false;
        self.reset_current_transaction_zk_gas();
    }

    /// Asks the EVM meter whether the finalized block budget covers one more intrinsic charge.
    fn can_fit_another_transaction_zk_gas(&self) -> bool {
        self.evm.can_fit_tx_intrinsic_zk_gas()
    }
}

#[cfg(feature = "prover")]
impl<Spec: TaikoExecutorSpec + EthChainSpec> TaikoBlockExecutor<'_, Spec> {
    /// Executes a prover candidate block and returns the transactions that were actually committed.
    pub fn execute_block_with_committed_transactions<'tx>(
        mut self,
        transactions: impl IntoIterator<Item = Recovered<&'tx TransactionSigned>>,
    ) -> Result<CommittedBlockExecutionOutcome<TransactionSigned, Receipt>, BlockExecutionError>
    {
        self.apply_pre_execution_changes()?;

        let requires_legacy_anchor = !self.spec.is_etna_active(self.evm.block().timestamp.to());
        let mut committed_transactions = Vec::new();
        for (idx, tx) in transactions.into_iter().enumerate() {
            let is_anchor_transaction = requires_legacy_anchor && idx == 0;
            if self.try_execute_filtered(tx, is_anchor_transaction)? {
                committed_transactions.push(tx.cloned());
            }
            if self.zk_gas_exhausted {
                break;
            }
        }

        let (output, block_access_list) = self.finish_with_block_access_list()?;
        Ok(CommittedBlockExecutionOutcome {
            execution_result: output.result,
            state: output.state,
            block_access_list,
            committed_transactions,
        })
    }
}

/// Shares the non-anchor failure policy between candidate derivation and legacy prover execution.
#[cfg(any(feature = "prover", not(feature = "std")))]
impl<Spec: TaikoExecutorSpec + EthChainSpec> TaikoBlockExecutor<'_, Spec> {
    /// Returns whether the candidate committed. Skip disallowed types, missing signers and
    /// recoverable errors for non-anchors. A disallowed anchor or execution failure is fatal.
    fn try_execute_filtered(
        &mut self,
        tx: impl ExecutorTx<Self>,
        is_anchor_transaction: bool,
    ) -> Result<bool, BlockExecutionError> {
        let (tx_env, tx) = tx.into_parts();
        if !alethia_reth_primitives::transaction::is_allowed_tx_type(tx.tx()) {
            if is_anchor_transaction {
                return Err(BlockExecutionError::Validation(BlockValidationError::msg(
                    "anchor transaction type is not allowed",
                )));
            }
            return Ok(false);
        }
        if !is_anchor_transaction && *tx.signer() == Address::ZERO {
            return Ok(false);
        }

        match self.execute_transaction((tx_env, tx)) {
            Ok(_) => Ok(true),
            // We don't allow the anchor transaction to be discarded even if it would otherwise be a
            // recoverable failure; this should never happen in practice.
            Err(err) if !is_anchor_transaction && is_recoverable_non_anchor_tx_error(&err) => {
                Ok(false)
            }
            Err(err) => Err(err),
        }
    }
}

impl<Spec: TaikoExecutorSpec + EthChainSpec> TaikoBlockExecutor<'_, Spec> {
    /// Reth's RPC replay keeps the pre-execution writes but creates a fresh executor.
    /// Rebuild only the EVM-local anchor context before its first transaction.
    pub(crate) fn with_anchor_replay(mut self) -> Self {
        if !self.spec.is_etna_active(self.evm.block().timestamp.to()) {
            self.block_start = BlockStart::LazyAnchor;
        }
        self
    }

    /// Snapshot the Golden Touch nonce and the header's fee split before executing the anchor.
    fn initialize_anchor_context(&mut self) -> Result<(), BlockExecutionError> {
        let nonce = self
            .evm
            .read_account_info(&Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS))
            .map_err(BlockExecutionError::other)?
            .map_or(0, |account| account.nonce);
        let base_fee_share_pctg = if self.spec.is_shasta_active(self.evm.block().timestamp.to()) {
            u64::from(decode_shasta_basefee_sharing_pctg(self.ctx.extra_data.as_ref()))
        } else if self.spec.is_ontake_active_at_block(self.evm.block().number.to()) {
            decode_post_ontake_extra_data(self.ctx.extra_data.clone())
        } else {
            0
        };
        self.evm
            .set_anchor_context(base_fee_share_pctg, nonce)
            .map_err(BlockExecutionError::other)?;
        self.block_start = BlockStart::Applied;
        Ok(())
    }

    /// Makes the Etna block-start call `onBlockStart(generation, missBitmap)` on the spec's
    /// `EtnaStaking` proxy. Reverts and halts retain reads in the BAL but no writes.
    /// A missing proxy address or database fault is an internal error.
    fn apply_etna_block_start_call(&mut self) -> Result<(), BlockExecutionError> {
        let block_number: u64 = self.evm.block().number.to();
        let Some(calldata) = etna_block_start_calldata(&self.ctx.extra_data) else {
            return Err(BlockExecutionError::msg(format!(
                "Etna block {block_number} reached the block-start call with undecodable extraData"
            )));
        };
        // The spec whose lookup fails names its own chain, which can differ from the EVM's.
        let staking = self.spec.etna_staking_address().ok_or_else(|| {
            BlockExecutionError::other(MissingEtnaStakingAddress {
                chain_id: self.spec.chain().id(),
            })
        })?;

        let output = self
            .evm
            .transact_unmetered_system_call(
                ETNA_SYSTEM_CALLER,
                staking,
                Bytes::copy_from_slice(&calldata),
                ETNA_BLOCK_START_CALL_GAS,
            )
            .map_err(BlockExecutionError::other)?;

        let result = self.commit_state(output);
        if result.is_revert() {
            tracing::warn!(
                target: "taiko::executor",
                block_number,
                %staking,
                gas_used = result.tx_gas_used(),
                output_len = result.output.len(),
                "Etna block-start staking call reverted; its state is discarded and the block stays valid"
            );
        } else if result.is_halt() {
            tracing::warn!(
                target: "taiko::executor",
                block_number,
                %staking,
                reason = ?result.stop,
                gas_used = result.tx_gas_used(),
                "Etna block-start staking call halted; its state is discarded and the block stays valid"
            );
        }
        Ok(())
    }

    /// Runs history storage before beacon roots using Taiko's system call gas and state rules.
    fn apply_history_and_beacon_calls(&mut self) -> Result<(), BlockExecutionError> {
        let timestamp = self.evm.block().timestamp.to();
        let genesis = self.evm.block().number.is_zero();
        if !genesis && self.spec.is_prague_active_at_timestamp(timestamp) {
            let output = self
                .evm
                .transact_system_call(
                    SYSTEM_ADDRESS,
                    HISTORY_STORAGE_ADDRESS,
                    self.ctx.parent_hash.0.into(),
                )
                .map_err(|err| BlockValidationError::BlockHashContractCall {
                    message: err.to_string(),
                })?;
            let _ = self.commit_state(output);
        }
        if self.spec.is_cancun_active_at_timestamp(timestamp) {
            let root = self
                .ctx
                .parent_beacon_block_root
                .ok_or(BlockValidationError::MissingParentBeaconBlockRoot)?;
            if genesis {
                if !root.is_zero() {
                    return Err(BlockValidationError::CancunGenesisParentBeaconBlockRootNotZero {
                        parent_beacon_block_root: root,
                    }
                    .into());
                }
            } else {
                let output = self
                    .evm
                    .transact_system_call(SYSTEM_ADDRESS, BEACON_ROOTS_ADDRESS, root.0.into())
                    .map_err(|err| BlockValidationError::BeaconRootContractCall {
                        parent_beacon_block_root: Box::new(root),
                        message: err.to_string(),
                    })?;
                let _ = self.commit_state(output);
            }
        }
        Ok(())
    }
}

impl<'a, Spec: TaikoExecutorSpec + EthChainSpec> BlockExecutor for TaikoBlockExecutor<'a, Spec> {
    /// Signed transaction to execute.
    type Transaction = TransactionSigned;
    /// Receipt saved for each committed transaction.
    type Receipt = Receipt;
    /// EVM carrying the block's accepted state.
    type Evm = TaikoEvm<'a>;
    /// Detached transaction with the metadata needed for the receipt.
    type TransactionResultWithState = EthTransactionResultWithState<TaikoEvmTypes>;
    /// Native block access list for indexed reads.
    type BlockAccessList = Bal;

    /// Forwards committed account writes to the state root task.
    fn set_state_hook(&mut self, hook: impl FnMut(StateUpdate) + Send + 'static) -> bool {
        self.state_hook = Some(Box::new(hook));
        true
    }

    /// Validates and prepares a canonical access list for indexed reads.
    fn convert_block_access_list(list: &BlockAccessList) -> Result<Bal, BlockExecutionError> {
        Bal::try_from(list.as_slice()).map_err(BlockExecutionError::other)
    }

    /// Attaches the prepared access list for this block.
    fn set_block_access_list(&mut self, list: Arc<Bal>) {
        self.evm.state_mut().set_bal(list);
    }

    /// Selects the block position for indexed reads and access recording.
    fn set_block_access_index(&mut self, index: BlockAccessIndex) {
        self.evm.state_mut().set_bal_index(index);
    }

    /// Records system calls at index zero and transactions from index one.
    fn enable_block_access_list_builder(&mut self) {
        self.evm.state_mut().enable_bal_builder();
        self.evm.state_mut().reset_bal_index();
    }

    /// Stops recording and returns the canonical accesses so far, or `None` if disabled.
    fn take_block_access_list(&mut self) -> Option<BlockAccessList> {
        self.evm.state_mut().take_bal_builder().map(Into::into)
    }

    /// Returns accumulated state without validating the final header commitment.
    fn into_state(self) -> BundleState {
        block_bundle(self.state)
    }

    /// Validates Etna inputs and runs the active history and beacon root contracts.
    /// Then initializes the anchor fee context or performs Etna's staking call once per block.
    fn apply_pre_execution_changes(&mut self) -> Result<(), BlockExecutionError> {
        let is_etna_active = self.spec.is_etna_active(self.evm.block().timestamp.to());
        let block_number = self.evm.block().number.to();
        validate_etna_root(is_etna_active, block_number, self.ctx.parent_beacon_block_root)
            .map_err(BlockExecutionError::other)?;
        validate_etna_extra_data(is_etna_active, block_number, &self.ctx.extra_data)
            .map_err(BlockExecutionError::other)?;
        self.apply_history_and_beacon_calls()?;

        if self.block_start == BlockStart::Applied {
            return Ok(());
        }
        if !is_etna_active {
            return self.initialize_anchor_context();
        }

        // Never in the genesis, whose empty extraData carries no arguments.
        if block_number != 0 {
            self.apply_etna_block_start_call()?;
        }
        self.block_start = BlockStart::Applied;
        Ok(())
    }

    /// Lets selection discard the transaction's writes, receipt and in-flight zk gas together.
    fn execute_transaction_with_commit_condition(
        &mut self,
        tx: impl ExecutorTx<Self>,
        f: impl FnOnce(&TxResult<TaikoEvmTypes>, TxStateChanges<'_>) -> CommitChanges,
    ) -> Result<Option<GasOutput>, BlockExecutionError> {
        let output = self.execute_transaction_without_commit(tx)?;

        if !f(&output.result().result, output.result().pending_state.changes()).should_commit() {
            self.reset_current_transaction_zk_gas();
            return Ok(None);
        }

        self.commit_transaction(output).map(Some)
    }

    /// Checks gas admission and runs the transaction, leaving its writes and zk gas uncommitted.
    fn execute_transaction_without_commit(
        &mut self,
        tx: impl ExecutorTx<Self>,
    ) -> Result<Self::TransactionResultWithState, BlockExecutionError> {
        if self.zk_gas_exhausted {
            return Err(BlockExecutionError::other(ZkGasLimitExceeded));
        }
        if self.block_start == BlockStart::LazyAnchor {
            self.initialize_anchor_context()?;
        }

        let (tx_env, tx) = tx.into_parts();

        // Prover inputs encode an unrecoverable signer as the zero address. A committed Etna block
        // executes in full, so such a transaction, like a blob transaction, fails it;
        // candidate-list derivation filters both before execution.
        #[cfg(feature = "prover")]
        if self.spec.is_etna_active(self.evm.block().timestamp.to()) {
            if *tx.signer() == Address::ZERO {
                return Err(BlockExecutionError::Validation(BlockValidationError::msg(format!(
                    "Etna transaction {} has no recoverable signer",
                    tx.tx().trie_hash()
                ))));
            }
            if tx.tx().is_eip4844() {
                return Err(BlockExecutionError::Validation(BlockValidationError::msg(format!(
                    "Etna transaction {} is a blob transaction",
                    tx.tx().trie_hash()
                ))));
            }
        }

        self.validate_transaction_gas_limit(tx.tx().gas_limit())?;
        self.set_transaction_block_access_index();

        self.reset_current_transaction_zk_gas();

        // Unzen charges the intrinsic for every included transaction, even on REVERT or halt
        // (taikoxyz/taiko-mono#21669). Discarded candidates pay nothing.
        if let Err(ZkGasOutcome::LimitExceeded) = self.evm.charge_tx_intrinsic_zk_gas() {
            return Err(self.exhaust_zk_gas());
        }

        let result = match self.evm.transact(&tx_env).map(|executed| executed.detach()) {
            Ok(result) => result,
            Err(err) if ZkGasLimitExceeded::matches(&err) => {
                return Err(self.exhaust_zk_gas());
            }
            Err(err) => {
                self.reset_current_transaction_zk_gas();
                return Err(map_transaction_error(err, tx.tx().trie_hash()));
            }
        };

        // Report overflow before any selection callback sees a result it cannot commit.
        if self.evm.transaction_zk_gas_commit_would_exceed() {
            return Err(self.exhaust_zk_gas());
        }

        Ok(EthTransactionResultWithState::new(
            result,
            tx.tx().tx_type(),
            tx.tx().blob_gas_used().unwrap_or_default(),
        ))
    }

    /// Checks the remaining block gas. Etna caps the execution reservation at 2²⁴ gas
    /// and reserves the full transaction limit against the state gas budget.
    fn validate_transaction_gas_limit(
        &mut self,
        transaction_gas_limit: u64,
    ) -> Result<(), BlockExecutionError> {
        let block_available_gas = self.gas.available(self.evm.block().gas_limit.to());
        if transaction_gas_limit > block_available_gas {
            return Err(BlockValidationError::TransactionGasLimitMoreThanAvailableBlockGas {
                transaction_gas_limit,
                block_available_gas,
            }
            .into());
        }
        Ok(())
    }

    /// Commits accepted writes and their receipt after settling zk gas.
    fn commit_transaction(
        &mut self,
        output: Self::TransactionResultWithState,
    ) -> Result<GasOutput, BlockExecutionError> {
        self.commit_current_transaction_zk_gas()?;
        let (output, tx_type, _) = output.into_parts();
        // In parallel import a worker ran the transaction on a different executor.
        self.set_transaction_block_access_index();
        let result = self.commit_state(output);
        let gas = GasOutput::new_with_regular(
            result.tx_gas_used(),
            result.execution_gas_spent(),
            result.state_gas_spent(),
        );
        self.gas = self.gas.with_transaction(&result);
        let cumulative_gas_used =
            self.receipts.last().map_or(0, TxReceipt::cumulative_gas_used) + gas.tx_gas_used();
        self.receipts.push(self.receipt_builder.build_receipt::<TaikoEvmTypes>(
            ReceiptBuilderCtx { tx_type, result, cumulative_gas_used },
        ));
        Ok(gas)
    }

    /// Finalizes Taiko state and receipts without Ethereum withdrawals or request system calls.
    fn finish_with_prepared_block_access_list(
        mut self,
    ) -> Result<(BlockExecutionOutput<Receipt>, Option<Bal>), BlockExecutionError> {
        self.sync_finalized_block_zk_gas();
        self.validate_expected_zk_gas_difficulty()?;
        let bal = self.evm.state_mut().take_bal_builder();
        let result = BlockExecutionResult {
            receipts: self.receipts,
            requests: Requests::default(),
            gas_used: self.gas.used(),
            blob_gas_used: 0,
        };
        Ok((BlockExecutionOutput::new(result, block_bundle(self.state)), bal))
    }

    /// Returns the execution output with a canonical access list when recording was enabled.
    fn finish_with_block_access_list(
        self,
    ) -> Result<(BlockExecutionOutput<Receipt>, Option<BlockAccessList>), BlockExecutionError> {
        let (output, bal) = self.finish_with_prepared_block_access_list()?;
        Ok((output, bal.map(Into::into)))
    }

    /// Exposes mutable reference to EVM.
    fn evm_mut(&mut self) -> &mut Self::Evm {
        &mut self.evm
    }

    /// Exposes immutable reference to EVM.
    fn evm(&self) -> &Self::Evm {
        &self.evm
    }

    /// Returns a reference to all recorded receipts.
    fn receipts(&self) -> &[Self::Receipt] {
        &self.receipts
    }
}

#[cfg(any(feature = "prover", not(feature = "std")))]
impl<Spec: TaikoExecutorSpec + EthChainSpec> TaikoBlockExecutor<'_, Spec> {
    /// Executes a committed Etna block in full or filters invalid legacy non-anchor transactions.
    #[cfg(feature = "prover")]
    pub fn execute_block(
        mut self,
        transactions: impl IntoIterator<Item = impl ExecutorTx<Self>>,
    ) -> Result<BlockExecutionResult<Receipt>, BlockExecutionError> {
        self.execute_block_transactions(transactions, true)?;
        self.finish().map(|output| output.result)
    }

    /// Runs pre-execution and the transaction list, leaving state and access-list finalization
    /// to the caller. Only legacy prover lists can skip invalid transactions or truncate.
    pub(crate) fn execute_block_transactions(
        &mut self,
        transactions: impl IntoIterator<Item = impl ExecutorTx<Self>>,
        filter_legacy: bool,
    ) -> Result<(), BlockExecutionError> {
        self.apply_pre_execution_changes()?;

        if !filter_legacy || self.spec.is_etna_active(self.evm.block().timestamp.to()) {
            for tx in transactions {
                self.execute_transaction(tx)?;
            }
            return Ok(());
        }

        for (idx, tx) in transactions.into_iter().enumerate() {
            self.try_execute_filtered(tx, idx == 0)?;
            if self.zk_gas_exhausted {
                break;
            }
        }

        Ok(())
    }
}

/// Keeps an EIP-7702 marker only if an authority ends the block with it and had
/// different code in the parent. Filter before batching to preserve historical code.
fn block_bundle(state: BlockState) -> BundleState {
    let mut bundle = state.into_bundle();
    let mut unused_markers: B256Set = bundle
        .contracts
        .iter()
        .filter_map(|(&hash, code)| code.is_eip7702().then_some(hash))
        .collect();
    if unused_markers.is_empty() {
        return bundle;
    }

    for account in bundle.state.values() {
        if account.is_contract_changed() &&
            let Some(info) = &account.info
        {
            unused_markers.remove(&info.code_hash);
        }
    }
    for hash in unused_markers {
        bundle.contracts.remove(&hash);
    }
    bundle
}

/// Decode post-Ontake `extra_data` into the configured base-fee sharing percentage.
///
/// Ontake+ blocks store the percentage as a `uint256`; only the low 64 bits are consumed here.
fn decode_post_ontake_extra_data(extradata: Bytes) -> u64 {
    let value = Uint::<256, 4>::from_be_slice(&extradata);
    value.as_limbs()[0]
}

#[cfg(test)]
mod test {
    use std::sync::Arc;

    use alloy_consensus::{Signed, TxLegacy, transaction::Recovered};
    use alloy_eips::{eip2935::HISTORY_STORAGE_ADDRESS, eip4788::BEACON_ROOTS_ADDRESS};
    use alloy_primitives::{Address, B256, Bytes, ChainId, Signature, TxKind, U64, U256, hex};
    use evm2::{
        AccountInfo,
        block::BundleSource,
        bytecode::Bytecode,
        evm::{CacheDB, Database, Db, EmptyDB, InMemoryDB},
        interpreter::op as opcode,
    };
    use reth_ethereum_primitives::{Receipt, TransactionSigned};
    use reth_evm::{BlockExecutor, ConfigureEvm};
    use reth_evm_ethereum::{EthEvmEnv, RethReceiptBuilder};
    use reth_primitives_traits::SignedTransaction;

    use alethia_reth_evm::{
        factory::TaikoEvmFactory,
        handler::get_treasury_address,
        spec::TaikoSpecId,
        zk_gas::unzen::{BLOCK_ZK_GAS_LIMIT, TX_INTRINSIC_ZK_GAS},
    };

    use super::*;
    use crate::{
        config::{TaikoEvmConfig, TaikoNextBlockEnvAttributes},
        testutil::{
            BENCH_LIMIT_TARGET, BENCH_SUCCESS_TARGET, FailingStorageDb, db_with_contracts,
            etna_chain_spec, etna_evm_env, etna_execution_ctx, etna_test_staking_address,
            insert_contract, insert_system_contracts, recovered_tx, recovered_tx_with_gas_limit,
            slot_recorder_bytecode, unzen_chain_spec, unzen_evm_env, unzen_execution_ctx,
        },
    };
    use alethia_reth_chainspec::spec::TaikoChainSpec;
    const BENCH_CALLER: Address = Address::with_last_byte(0x30);

    const BLOCK_START_ROOT: B256 = B256::repeat_byte(0x42);

    /// `PUSH1 1 PUSH1 0 SSTORE STOP`: sets storage slot 0 to 1.
    const SET_SLOT_ZERO: [u8; 6] =
        [opcode::PUSH1, 1, opcode::PUSH1, 0, opcode::SSTORE, opcode::STOP];

    /// Executes one Etna block (pre-execution, `txs`, `finish()`) and returns the state and the
    /// block result.
    fn run_etna_block(
        db: InMemoryDB,
        ctx: TaikoBlockExecutionCtx<'_>,
        txs: &[Recovered<TransactionSigned>],
    ) -> (InMemoryDB, BlockExecutionOutput<Receipt>) {
        let mut state = db;
        let evm = TaikoEvmFactory.create_evm(&mut state, etna_evm_env());
        let mut executor = TaikoBlockExecutor::new(
            evm,
            ctx,
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        executor.apply_pre_execution_changes().expect("pre-execution must succeed");
        for tx in txs {
            executor.execute_transaction(tx.clone()).expect("the transaction must execute");
        }
        let result = executor.finish().expect("the block must finish");
        state.commit_source(&BundleSource(&result.state));
        (state, result)
    }

    /// Returns the code of a `CALL` to `target` whose calldata is the 32-byte word `word` pushes;
    /// the returned word lands at memory 32.
    fn call_with_word(word: &[u8], target: Address) -> Vec<u8> {
        let mut code = word.to_vec();
        // memory[0..32] = word; CALL(gas, target, 0, 0, 32, 32, 32).
        code.extend_from_slice(&[
            opcode::PUSH1,
            0,
            opcode::MSTORE,
            opcode::PUSH1,
            32,
            opcode::PUSH1,
            32,
            opcode::PUSH1,
            32,
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::PUSH20,
        ]);
        code.extend_from_slice(target.as_slice());
        code.extend_from_slice(&[opcode::GAS, opcode::CALL]);
        code
    }

    fn address_word(address: Address) -> U256 {
        U256::from_be_slice(address.as_slice())
    }

    /// One recorded tracing event: each field's name and its `Debug` text, `message` included.
    type RecordedEvent = Vec<(&'static str, String)>;

    /// A tracing subscriber that records every event emitted while it is the thread's default.
    #[derive(Clone, Default)]
    struct EventRecorder(Arc<std::sync::Mutex<Vec<RecordedEvent>>>);

    impl EventRecorder {
        /// Removes every recorded event and returns those whose message contains `needle`.
        fn take_matching(&self, needle: &str) -> Vec<RecordedEvent> {
            let events = std::mem::take(&mut *self.0.lock().expect("recorder lock"));
            events
                .into_iter()
                .filter(|event| {
                    event_field(event, "message").is_some_and(|message| message.contains(needle))
                })
                .collect()
        }
    }

    fn event_field<'a>(event: &'a RecordedEvent, name: &str) -> Option<&'a str> {
        event.iter().find(|(field, _)| *field == name).map(|(_, value)| value.as_str())
    }

    impl tracing::Subscriber for EventRecorder {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }

        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

        fn event(&self, event: &tracing::Event<'_>) {
            struct Fields(RecordedEvent);
            impl tracing::field::Visit for Fields {
                fn record_debug(
                    &mut self,
                    field: &tracing::field::Field,
                    value: &dyn std::fmt::Debug,
                ) {
                    self.0.push((field.name(), format!("{value:?}")));
                }
            }
            let mut fields = Fields(Vec::new());
            event.record(&mut fields);
            self.0.lock().expect("recorder lock").push(fields.0);
        }

        fn enter(&self, _: &tracing::span::Id) {}

        fn exit(&self, _: &tracing::span::Id) {}
    }

    #[test]
    fn etna_block_start_call_follows_both_system_writes_with_its_own_arguments() {
        let staking = etna_test_staking_address();
        let parent_hash = B256::repeat_byte(0x77);
        let mut db = db_with_contracts(&[]);
        insert_system_contracts(&mut db);
        insert_contract(
            &mut db,
            staking,
            slot_recorder_bytecode(&[
                &[opcode::GAS],
                &[opcode::CALLER],
                &[opcode::ORIGIN],
                &[opcode::CALLDATASIZE],
                &[opcode::PUSH1, 0, opcode::CALLDATALOAD, opcode::PUSH1, 224, opcode::SHR],
                &[opcode::PUSH1, 4, opcode::CALLDATALOAD],
                &[opcode::PUSH1, 36, opcode::CALLDATALOAD],
                &call_with_word(&[opcode::TIMESTAMP], BEACON_ROOTS_ADDRESS),
                &[opcode::PUSH1, 32, opcode::MLOAD],
                &call_with_word(
                    &[opcode::PUSH1, 1, opcode::NUMBER, opcode::SUB],
                    HISTORY_STORAGE_ADDRESS,
                ),
                &[opcode::PUSH1, 32, opcode::MLOAD],
            ]),
        );
        let mut ctx = etna_execution_ctx(BLOCK_START_ROOT);
        ctx.parent_hash = parent_hash;
        // generation 1, anchorBlockNumber 258, missBitmap 5.
        ctx.extra_data = Bytes::copy_from_slice(&hex!(
            "64" "000000000001" "000000000102" "00000000000000000000000000000005"
        ));

        let (mut state, _) = run_etna_block(db, ctx, &[]);

        // Slot 0: the whole 40,000,000 less the GAS opcode's 2. Slots 7 and 9: success flags of
        // reading back the beacon root and the parent hash, so both system writes ran before the
        // call.
        let recorded: Vec<U256> = (0..11u64)
            .map(|slot| state.get_storage(&staking, &U256::from(slot)).expect("db read"))
            .collect();
        assert_eq!(
            recorded,
            [
                U256::from(39_999_998u64),
                address_word(ETNA_SYSTEM_CALLER),
                address_word(ETNA_SYSTEM_CALLER),
                U256::from(68u64),
                U256::from(0xea98_7592u64),
                U256::from(1u64),
                U256::from(5u64),
                U256::from(1u64),
                U256::from_be_bytes(BLOCK_START_ROOT.0),
                U256::from(1u64),
                U256::from_be_bytes(parent_hash.0),
            ]
        );
        assert_eq!(state.get_account(&ETNA_SYSTEM_CALLER).expect("db read"), None);
    }

    #[test]
    fn etna_staking_reads_preserve_pre_execution_writes_in_the_access_list() {
        let access_list = |read_both: bool, ending: &[u8]| {
            let mut code = Vec::new();
            if read_both {
                code.extend(call_with_word(&[opcode::TIMESTAMP], BEACON_ROOTS_ADDRESS));
                code.push(opcode::POP);
                code.extend(call_with_word(
                    &[opcode::PUSH1, 1, opcode::NUMBER, opcode::SUB],
                    HISTORY_STORAGE_ADDRESS,
                ));
                code.push(opcode::POP);
            }
            code.extend_from_slice(ending);
            let mut db = db_with_contracts(&[]);
            insert_system_contracts(&mut db);
            insert_contract(&mut db, etna_test_staking_address(), Bytecode::new_raw(code.into()));
            let mut ctx = etna_execution_ctx(BLOCK_START_ROOT);
            ctx.parent_hash = B256::repeat_byte(0x77);
            let mut executor = TaikoBlockExecutor::new(
                TaikoEvmFactory.create_evm(db, etna_evm_env()),
                ctx,
                Arc::new(etna_chain_spec()),
                RethReceiptBuilder::default(),
            );
            executor.enable_block_access_list_builder();
            executor.apply_pre_execution_changes().unwrap();
            executor.finish_with_block_access_list().unwrap().1.unwrap()
        };

        let endings: [(&str, &[u8]); 3] = [
            ("stop", &[opcode::STOP]),
            ("revert", &[opcode::PUSH0, opcode::PUSH0, opcode::REVERT]),
            ("halt", &[opcode::INVALID]),
        ];
        for (outcome, ending) in endings {
            let control = access_list(false, ending);
            for (address, count) in [(HISTORY_STORAGE_ADDRESS, 1), (BEACON_ROOTS_ADDRESS, 2)] {
                let account = control.iter().find(|entry| entry.address == address).unwrap();
                assert!(account.storage_reads.is_empty(), "{outcome}: {address}");
                assert_eq!(account.storage_changes.len(), count, "{outcome}: {address}");
                for slot in &account.storage_changes {
                    assert_eq!(slot.changes.len(), 1);
                    assert_eq!(slot.changes[0].block_access_index, BlockAccessIndex::PRE_EXECUTION);
                }
            }
            assert_eq!(access_list(true, ending), control, "{outcome}");
        }
    }

    #[test]
    fn etna_block_start_can_spend_more_than_30m_on_fresh_storage() {
        let staking = etna_test_staking_address();
        let mut db = db_with_contracts(&[]);
        // 300 cold zero-to-nonzero writes cost about 33M under Amsterdam.
        let mut code = Vec::new();
        for slot in 0..300u16 {
            code.extend([opcode::PUSH1, 1, opcode::PUSH2]);
            code.extend(slot.to_be_bytes());
            code.push(opcode::SSTORE);
        }
        insert_contract(&mut db, staking, Bytecode::new_raw(code.into()));
        let (mut state, block) = run_etna_block(db, etna_execution_ctx(BLOCK_START_ROOT), &[]);
        assert_eq!(state.get_storage(&staking, &U256::from(299)).unwrap(), U256::ONE);
        assert_eq!(block.gas_used, 0);
        assert!(block.receipts.is_empty());
    }

    #[test]
    fn etna_block_start_call_is_outside_gas_used_and_receipts() {
        let staking = etna_test_staking_address();
        let sink = Address::with_last_byte(0x55);
        let caller = Address::with_last_byte(0x31);
        // Sets slot 0, calls the sink, then emits a log with topic 1.
        let mut code = vec![opcode::PUSH1, 1, opcode::PUSH1, 0, opcode::SSTORE];
        code.extend_from_slice(&[
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::PUSH20,
        ]);
        code.extend_from_slice(sink.as_slice());
        code.extend_from_slice(&[
            opcode::GAS,
            opcode::CALL,
            opcode::POP,
            opcode::PUSH1,
            1,
            opcode::PUSH1,
            0,
            opcode::PUSH1,
            0,
            opcode::LOG1,
            opcode::STOP,
        ]);
        let db = || {
            let mut db = db_with_contracts(&[(caller, 0)]);
            insert_contract(&mut db, sink, Bytecode::new_raw(SET_SLOT_ZERO.into()));
            db
        };
        let mut with_mock = db();
        insert_contract(&mut with_mock, staking, Bytecode::new_raw(code.into()));
        let tx = recovered_tx(caller, BENCH_SUCCESS_TARGET, 0, 1);

        let (mut state_a, a) = run_etna_block(
            with_mock,
            etna_execution_ctx(BLOCK_START_ROOT),
            std::slice::from_ref(&tx),
        );
        let (_, b) = run_etna_block(db(), etna_execution_ctx(BLOCK_START_ROOT), &[tx]);

        assert_eq!(a.gas_used, b.gas_used);
        assert_eq!(a.receipts, b.receipts);
        assert_eq!(a.receipts.len(), 1);
        assert!(a.receipts.iter().all(|receipt| receipt.logs.is_empty()));
        assert_eq!(state_a.get_storage(&staking, &U256::ZERO).expect("db read"), U256::from(1u64));
        assert_eq!(state_a.get_storage(&sink, &U256::ZERO).expect("db read"), U256::from(1u64));
    }

    /// The one warning reports the failure kind, the gas used and the returned data's length, never
    /// the data.
    #[test]
    fn failed_etna_block_start_call_leaves_the_state_and_the_block_valid() {
        let staking = etna_test_staking_address();
        let caller = Address::with_last_byte(0x31);
        let tx = recovered_tx(caller, BENCH_SUCCESS_TARGET, 0, 1);
        // (case, code after the store, the warning's verb, a field the warning reports, its value)
        let failures: [(&str, &[u8], &str, &str, &str); 3] = [
            // REVERT(0, 0x100000): 1 MiB of revert data.
            (
                "revert",
                &[opcode::PUSH3, 0x10, 0, 0, opcode::PUSH1, 0, opcode::REVERT],
                "reverted",
                "output_len",
                "1048576",
            ),
            ("invalid opcode", &[opcode::INVALID], "halted", "reason", "InvalidFEOpcode"),
            // Loops at offset 5 until the frame runs out of gas.
            (
                "out of gas",
                &[opcode::JUMPDEST, opcode::PUSH1, 5, opcode::JUMP],
                "halted",
                "gas_used",
                "40000000",
            ),
        ];
        let recorder = EventRecorder::default();
        for (name, failure, verb, field, value) in failures {
            let mut code = vec![opcode::PUSH1, 1, opcode::PUSH1, 0, opcode::SSTORE];
            code.extend_from_slice(failure);
            let mut db = db_with_contracts(&[(caller, 0)]);
            insert_contract(&mut db, staking, Bytecode::new_raw(code.into()));

            let run = || {
                run_etna_block(db, etna_execution_ctx(BLOCK_START_ROOT), std::slice::from_ref(&tx))
            };
            let (mut state, result) = tracing::subscriber::with_default(recorder.clone(), run);

            assert_eq!(result.receipts.len(), 1, "{name}");
            assert_eq!(
                state.get_storage(&staking, &U256::ZERO).expect("db read"),
                U256::ZERO,
                "{name}"
            );
            let warnings = recorder.take_matching("block-start staking call");
            assert_eq!(warnings.len(), 1, "{name}: {warnings:?}");
            let warning = &warnings[0];
            assert!(event_field(warning, "message").is_some_and(|m| m.contains(verb)), "{name}");
            assert!(event_field(warning, field).is_some_and(|v| v.contains(value)), "{warning:?}");
            assert!(event_field(warning, "gas_used").is_some(), "{name}: {warning:?}");
            let logged: usize = warning.iter().map(|(_, text)| text.len()).sum();
            assert!(logged < 512, "{name}: the warning logs {logged} bytes");
        }

        let (mut state, result) = tracing::subscriber::with_default(recorder.clone(), || {
            run_etna_block(
                db_with_contracts(&[(caller, 0)]),
                etna_execution_ctx(BLOCK_START_ROOT),
                &[tx],
            )
        });
        assert_eq!(result.receipts.len(), 1);
        assert_eq!(state.get_account(&staking).expect("db read"), None);
        assert!(recorder.take_matching("block-start staking call").is_empty());
    }

    /// Vectors 3.2 13.aa and 13.ab: the code-less call touches an empty account with storage at the
    /// staking address, so EIP-161 removes it with its storage; nothing else changes.
    #[test]
    fn etna_block_start_call_removes_an_empty_staking_account_with_its_storage() {
        let staking = etna_test_staking_address();
        let caller = Address::with_last_byte(0x31);
        let slot = U256::from(7u64);
        let tx = recovered_tx(caller, BENCH_SUCCESS_TARGET, 0, 1);
        let mut with_account = db_with_contracts(&[(caller, 0)]);
        with_account.insert_account_info(&staking, AccountInfo::default());
        with_account.insert_account_storage(&staking, &slot, &U256::from(9u64));
        assert_eq!(
            with_account.get_account(&staking).expect("db read"),
            Some(AccountInfo::default())
        );

        let (mut state, result) = run_etna_block(
            with_account,
            etna_execution_ctx(BLOCK_START_ROOT),
            std::slice::from_ref(&tx),
        );
        // The same block over the same state without the account.
        let (_, baseline) = run_etna_block(
            db_with_contracts(&[(caller, 0)]),
            etna_execution_ctx(BLOCK_START_ROOT),
            &[tx],
        );

        // 13.aa: the account and its storage are gone.
        assert_eq!(result.receipts.len(), 1);
        assert_eq!(state.get_account(&staking).expect("db read"), None);
        assert_eq!(state.get_storage(&staking, &slot).expect("db read"), U256::ZERO);
        let mut bundle = result.state;
        let removed = bundle.state.remove(&staking).expect("the call changes the staking address");
        assert!(removed.was_destroyed(), "{removed:?}");
        assert_eq!(removed.info, None);
        assert_eq!(removed.storage_slot(slot), Some(U256::ZERO));

        // 13.aa: everything else equals the same block without the account.
        let baseline_bundle = baseline.state;
        assert_eq!(bundle.state, baseline_bundle.state);
        assert_eq!(bundle.contracts, baseline_bundle.contracts);
        assert_eq!(result.result.gas_used, baseline.result.gas_used);
        assert_eq!(result.result.receipts, baseline.result.receipts);
    }

    #[test]
    fn etna_block_start_call_runs_once_and_only_in_non_genesis_etna_blocks() {
        let staking = etna_test_staking_address();
        // Increments storage slot 0.
        let counter = Bytecode::new_raw(Bytes::from_static(&[
            opcode::PUSH1,
            0,
            opcode::SLOAD,
            opcode::PUSH1,
            1,
            opcode::ADD,
            opcode::PUSH1,
            0,
            opcode::SSTORE,
            opcode::STOP,
        ]));
        let db = || {
            let mut db = db_with_contracts(&[]);
            insert_contract(&mut db, staking, counter.clone());
            db
        };
        let run = |spec: TaikoChainSpec,
                   env: EthEvmEnv<TaikoEvmTypes>,
                   ctx: TaikoBlockExecutionCtx<'_>,
                   times: usize| {
            let mut state = db();
            let evm = TaikoEvmFactory.create_evm(&mut state, env);
            let mut executor =
                TaikoBlockExecutor::new(evm, ctx, Arc::new(spec), RethReceiptBuilder::default());
            for _ in 0..times {
                executor.apply_pre_execution_changes().expect("pre-execution must succeed");
            }
            let result = executor.finish().expect("the block must finish");
            state.commit_source(&BundleSource(&result.state));
            state.get_storage(&staking, &U256::ZERO).expect("db read")
        };

        let twice = run(etna_chain_spec(), etna_evm_env(), etna_execution_ctx(BLOCK_START_ROOT), 2);
        assert_eq!(twice, U256::from(1u64));

        let pre_etna = run(unzen_chain_spec(), unzen_evm_env(), unzen_execution_ctx(), 1);
        assert_eq!(pre_etna, U256::ZERO);

        let mut genesis_env = etna_evm_env();
        genesis_env.block.number = U256::ZERO;
        let mut genesis_ctx = etna_execution_ctx(B256::ZERO);
        genesis_ctx.extra_data = Bytes::new();
        let genesis = run(etna_chain_spec(), genesis_env, genesis_ctx, 1);
        assert_eq!(genesis, U256::ZERO);
    }

    #[test]
    fn etna_block_start_call_effects_survive_a_discarded_first_transaction() {
        let staking = etna_test_staking_address();
        let caller = Address::with_last_byte(0x31);
        let mut db = db_with_contracts(&[(caller, 0)]);
        insert_contract(&mut db, staking, Bytecode::new_raw(SET_SLOT_ZERO.into()));
        let mut state = db;
        let evm = TaikoEvmFactory.create_evm(&mut state, etna_evm_env());
        let mut executor = TaikoBlockExecutor::new(
            evm,
            etna_execution_ctx(BLOCK_START_ROOT),
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        executor.apply_pre_execution_changes().expect("pre-execution must succeed");

        let err = executor
            .execute_transaction(recovered_tx(caller, BENCH_SUCCESS_TARGET, 1, 1))
            .expect_err("the first transaction has a nonce gap");
        assert!(is_recoverable_non_anchor_tx_error(&err), "{err:?}");
        let result = executor.finish().expect("the block must finish");
        state.commit_source(&BundleSource(&result.state));

        assert!(result.receipts.is_empty());
        assert_eq!(state.get_storage(&staking, &U256::ZERO).expect("db read"), U256::from(1u64));
    }

    #[test]
    fn etna_block_start_call_leaves_the_first_transaction_cold() {
        let staking = etna_test_staking_address();
        let caller = Address::with_last_byte(0x31);
        let probe = Address::with_last_byte(0xC0);
        // Stores the gas difference around `PUSH20 staking BALANCE POP GAS`, which is the BALANCE
        // cost plus 7: 107 for a warm address and 3,007 for a cold one.
        let mut balance_cost = vec![opcode::GAS, opcode::PUSH20];
        balance_cost.extend_from_slice(staking.as_slice());
        balance_cost.extend_from_slice(&[
            opcode::BALANCE,
            opcode::POP,
            opcode::GAS,
            opcode::SWAP1,
            opcode::SUB,
        ]);
        let mut db = db_with_contracts(&[(caller, 0)]);
        insert_contract(&mut db, staking, Bytecode::new_raw(SET_SLOT_ZERO.into()));
        insert_contract(&mut db, probe, slot_recorder_bytecode(&[&balance_cost]));

        let (mut state, _) = run_etna_block(
            db,
            etna_execution_ctx(BLOCK_START_ROOT),
            &[recovered_tx(caller, probe, 0, 1)],
        );

        assert_eq!(state.get_storage(&staking, &U256::ZERO).expect("db read"), U256::from(1u64));
        assert_eq!(state.get_storage(&probe, &U256::ZERO).expect("db read"), U256::from(3_007u64));
    }

    #[test]
    fn etna_block_start_call_faults_are_internal_errors() {
        let staking = etna_test_staking_address();
        // Sets slot 1, then reads slot 0, the read the database fails.
        let mut inner = db_with_contracts(&[]);
        insert_contract(
            &mut inner,
            staking,
            Bytecode::new_raw(Bytes::from_static(&[
                opcode::PUSH1,
                1,
                opcode::PUSH1,
                1,
                opcode::SSTORE,
                opcode::PUSH1,
                0,
                opcode::SLOAD,
                opcode::STOP,
            ])),
        );
        let mut state = FailingStorageDb { inner, failing: (staking, U256::ZERO) };
        let evm = TaikoEvmFactory.create_evm(Db::new(&mut state), etna_evm_env());
        let mut executor = TaikoBlockExecutor::new(
            evm,
            etna_execution_ctx(BLOCK_START_ROOT),
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        let err = executor
            .apply_pre_execution_changes()
            .expect_err("a database fault must fail pre-execution");
        assert!(matches!(err, BlockExecutionError::Internal(_)), "{err:?}");
        assert!(executor.into_state().storage(&staking, U256::ONE).is_none());
        assert_eq!(state.get_storage(&staking, &U256::from(1u64)).expect("db read"), U256::ZERO);

        // The error names the spec's chain (167000), not the EVM environment's chain id 167.
        let mut spec = etna_chain_spec();
        spec.inner.chain = 167_000.into();
        let mut state = db_with_contracts(&[]);
        let evm = TaikoEvmFactory.create_evm(&mut state, etna_evm_env());
        let mut executor = TaikoBlockExecutor::new(
            evm,
            etna_execution_ctx(BLOCK_START_ROOT),
            Arc::new(spec),
            RethReceiptBuilder::default(),
        );
        let err = executor
            .apply_pre_execution_changes()
            .expect_err("a missing staking address must fail pre-execution");
        assert!(matches!(err, BlockExecutionError::Internal(_)), "{err:?}");
        let text = err.to_string();
        assert!(text.contains("EtnaStaking") && text.contains("chain 167000"), "{text}");
    }

    #[test]
    fn etna_pre_execution_rejects_missing_root_and_malformed_extra_data() {
        let root = B256::with_last_byte(7);
        let cases: [(Option<B256>, Option<Bytes>, &str); 6] = [
            (None, None, "beacon"),
            (Some(B256::ZERO), None, "beacon"),
            (Some(root), Some(Bytes::new()), "extraData"),
            (Some(root), Some(Bytes::from(vec![0; 7])), "extraData"),
            (Some(root), Some(Bytes::from(vec![100; 13])), "extraData"),
            (Some(root), Some(Bytes::from(vec![25; 29])), "basefeeSharingPctg"),
        ];
        for (parent_beacon_block_root, extra_data, expected) in cases {
            let mut state = db_with_contracts(&[]);
            let evm = TaikoEvmFactory.create_evm(&mut state, etna_evm_env());
            let mut ctx = etna_execution_ctx(root);
            ctx.parent_beacon_block_root = parent_beacon_block_root;
            if let Some(extra_data) = extra_data {
                ctx.extra_data = extra_data;
            }
            let mut executor = TaikoBlockExecutor::new(
                evm,
                ctx,
                Arc::new(etna_chain_spec()),
                RethReceiptBuilder::default(),
            );
            let err = executor.apply_pre_execution_changes().expect_err(expected);
            assert!(err.to_string().contains(expected), "{expected}: {err}");
        }
    }

    #[test]
    fn etna_root_updates_and_access_list_exclude_a_discarded_transaction() {
        let staking = etna_test_staking_address();
        let discarded = Address::with_last_byte(0xa1);
        let committed = Address::with_last_byte(0xa2);
        let mut db = db_with_contracts(&[(BENCH_CALLER, 0)]);
        for target in [staking, discarded, committed] {
            insert_contract(&mut db, target, Bytecode::new_raw(SET_SLOT_ZERO.into()));
        }
        let evm = TaikoEvmFactory.create_evm(db, etna_evm_env());
        let mut executor = TaikoBlockExecutor::new(
            evm,
            etna_execution_ctx(BLOCK_START_ROOT),
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        let (sender, updates) = std::sync::mpsc::channel();
        assert!(executor.set_state_hook(move |update| sender.send(update).unwrap()));
        executor.enable_block_access_list_builder();
        executor.apply_pre_execution_changes().unwrap();
        let candidate = |to| recovered_tx(BENCH_CALLER, to, 0, 1);
        assert!(
            executor
                .execute_transaction_with_commit_condition(candidate(discarded), |result, _| {
                    assert!(result.is_success());
                    CommitChanges::No
                },)
                .unwrap()
                .is_none()
        );
        executor.execute_transaction(candidate(committed)).unwrap();
        let (output, access_list) = executor.finish_with_block_access_list().unwrap();

        let updates = updates.into_iter().collect::<Vec<_>>();
        let list = access_list.unwrap();
        assert_eq!(output.receipts.len(), 1);
        assert!(output.state.account(&discarded).is_none());
        assert!(updates.iter().all(|update| update.account(&discarded).is_none()));
        assert!(list.iter().all(|change| change.address != discarded));
        for (target, index) in [(staking, 0), (committed, 1)] {
            assert_eq!(output.state.storage(&target, U256::ZERO), Some(U256::ONE));
            let update = updates.iter().find_map(|u| u.account(&target)).unwrap();
            assert_eq!(update.storage[0].1.present_value(), U256::ONE);
            let changes = list.iter().find(|change| change.address == target).unwrap();
            assert_eq!(
                changes.storage_changes[0].changes[0].block_access_index,
                BlockAccessIndex::new(index)
            );
        }
    }

    #[test]
    fn etna_parallel_import_rebuilds_the_serial_access_list() {
        let make_executor = || {
            let db = db_with_contracts(&[(BENCH_CALLER, 0)]);
            TaikoBlockExecutor::new(
                TaikoEvmFactory.create_evm(db, etna_evm_env()),
                etna_execution_ctx(BLOCK_START_ROOT),
                Arc::new(etna_chain_spec()),
                RethReceiptBuilder::default(),
            )
        };
        let tx = |nonce| recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, nonce, 1);
        let mut serial = make_executor();
        serial.enable_block_access_list_builder();
        serial.apply_pre_execution_changes().unwrap();
        serial.execute_transaction(tx(0)).unwrap();
        serial.execute_transaction(tx(1)).unwrap();
        let (expected, list) = serial.finish_with_block_access_list().unwrap();

        // A worker executes transactions out of order against the block access list.
        let mut worker = make_executor();
        let bal = <TaikoBlockExecutor>::convert_block_access_list(list.as_ref().unwrap()).unwrap();
        worker.set_block_access_list(Arc::new(bal));
        let [second, first] = [1, 0].map(|nonce| {
            worker.set_block_access_index(BlockAccessIndex::from_tx_index(nonce));
            worker.execute_transaction_without_commit(tx(nonce)).unwrap()
        });

        // Only the canonical executor runs system calls and commits the ordered results.
        let mut canonical = make_executor();
        canonical.enable_block_access_list_builder();
        canonical.apply_pre_execution_changes().unwrap();
        canonical.commit_transaction(first).unwrap();
        canonical.commit_transaction(second).unwrap();
        let (actual, rebuilt) = canonical.finish_with_block_access_list().unwrap();
        assert_eq!(rebuilt, list);
        assert_eq!(actual.result, expected.result);
        assert_eq!(actual.state.account(&BENCH_CALLER), expected.state.account(&BENCH_CALLER));
    }

    #[test]
    fn etna_caps_only_the_execution_reservation() {
        let limit = 45_000_000;
        let cap = MAX_TX_GAS_LIMIT_OSAKA;
        let gas = |remaining| BlockGas { execution: limit - remaining, state: Some(183_600) };
        assert_eq!(gas(cap).available(limit), limit - 183_600);
        assert_eq!(gas(cap - 1).available(limit), cap - 1);
    }

    #[test]
    fn etna_header_counts_the_dominant_dimension_and_receipts_count_both() {
        let probe = Address::with_last_byte(0xc0);
        let mut db = db_with_contracts(&[(BENCH_CALLER, 0)]);
        insert_contract(&mut db, probe, slot_recorder_bytecode(&[&[opcode::SLOTNUM]]));
        let mut state = db;
        let state_gas = 64 * 1_530;
        let mut env = etna_evm_env();
        env.block.gas_limit = U256::from(5_000_000 + state_gas);
        let evm = TaikoEvmFactory.create_evm(&mut state, env);
        let mut executor = TaikoBlockExecutor::new(
            evm,
            etna_execution_ctx(BLOCK_START_ROOT),
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        executor.apply_pre_execution_changes().unwrap();
        let gas = executor.execute_transaction(recovered_tx(BENCH_CALLER, probe, 0, 1)).unwrap();
        // The second transaction must reserve its entire limit in the state dimension.
        let second =
            |limit| recovered_tx_with_gas_limit(BENCH_CALLER, BENCH_SUCCESS_TARGET, 1, 1, limit);
        assert!(matches!(
            executor.execute_transaction(second(5_000_001)),
            Err(BlockExecutionError::Validation(
                BlockValidationError::TransactionGasLimitMoreThanAvailableBlockGas {
                    block_available_gas: 5_000_000,
                    ..
                }
            ))
        ));
        let next = executor.execute_transaction(second(5_000_000)).unwrap();
        let block = executor.finish().unwrap();

        let charged = 15_000 + 2 + 3 + 2_100 + 10_000 + state_gas;
        assert_eq!(gas.state_gas_used(), state_gas);
        assert_eq!(gas.tx_gas_used(), charged);
        assert_eq!(block.receipts[0].cumulative_gas_used, charged);
        assert_eq!(next.tx_gas_used(), 15_009);
        assert_eq!(block.receipts[1].cumulative_gas_used, charged + 15_009);
        assert_eq!(block.gas_used, state_gas);
    }

    #[test]
    fn etna_pre_execution_shares_fees_without_anchor_exemption() {
        let golden = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(167);
        let mut state = db_with_contracts(&[(golden, 0)]);
        let mut env = etna_evm_env();
        env.block.basefee = U256::from(10);
        env.block.beneficiary = Address::with_last_byte(0xBB);
        let evm = TaikoEvmFactory.create_evm(&mut state, env);
        let ctx = etna_execution_ctx(B256::with_last_byte(7));
        let mut executor = TaikoBlockExecutor::new(
            evm,
            ctx,
            Arc::new(etna_chain_spec()),
            RethReceiptBuilder::default(),
        );
        executor.apply_pre_execution_changes().unwrap();
        let result = executor
            .execute_transaction_without_commit(recovered_tx(golden, treasury, 0, 10))
            .unwrap();
        assert_eq!(result.result().result.tx_gas_used(), 15_000);
        assert_eq!(
            result.result().pending_state.account_info(&golden).unwrap().balance,
            U256::from(10_000_000_000u64 - 150_000)
        );
        // EIP-161 removes a touched, empty treasury. Any credit would keep it alive.
        let transfer = result.result().pending_state.account_changes_for(&treasury).unwrap();
        assert_eq!(transfer.current, None);
        assert_eq!(
            result
                .result()
                .pending_state
                .account_info(&Address::with_last_byte(0xBB))
                .unwrap()
                .balance,
            U256::from(150_000)
        );
    }

    #[test]
    fn test_decode_post_ontake_extra_data() {
        let base_fee_share_pctg = U64::random().to::<u64>();

        assert_eq!(
            decode_post_ontake_extra_data(Bytes::copy_from_slice(
                &U256::from_limbs([base_fee_share_pctg, 0, 0, 0]).to_be_bytes::<32>(),
            )),
            base_fee_share_pctg
        );
    }

    #[test]
    fn executor_reserves_block_zk_gas_and_synchronizes_execution_context() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let ctx = unzen_execution_ctx();
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        executor.reserve_block_zk_gas(2_000_000).expect("reserve should fit");

        assert_eq!(ctx.finalized_block_zk_gas(), 2_000_000);
    }

    #[test]
    fn executor_reserves_block_zk_gas_as_noop_without_meter() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[]);
        let mut env = unzen_evm_env();
        env = TaikoEvmFactory.evm_env(TaikoSpecId::SHASTA, env.block, env.version.chain_id);
        let evm = TaikoEvmFactory.create_evm(&mut state, env);
        let ctx = unzen_execution_ctx();
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        executor.reserve_block_zk_gas(2_000_000).expect("pre-Unzen reserve should be a no-op");

        assert_eq!(ctx.finalized_block_zk_gas(), 0);
    }

    #[test]
    fn clear_zk_gas_exhaustion_lets_the_next_transaction_run() {
        let caller_a = Address::with_last_byte(0x31);
        let caller_b = Address::with_last_byte(0x32);
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[(caller_a, 0), (caller_b, 0)]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let ctx = unzen_execution_ctx();
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        let err = executor
            .execute_transaction(recovered_tx(caller_a, BENCH_LIMIT_TARGET, 0, 1))
            .expect_err("the overflowing transaction should exceed the zk gas limit");
        assert!(is_zk_gas_limit_exceeded(&err));
        assert_eq!(ctx.finalized_block_zk_gas(), 0);

        let sticky_err = executor
            .execute_transaction(recovered_tx(caller_b, BENCH_SUCCESS_TARGET, 0, 1))
            .expect_err("zk gas exhaustion should stay sticky until cleared");
        assert!(is_zk_gas_limit_exceeded(&sticky_err));

        executor.clear_zk_gas_exhaustion();
        executor
            .execute_transaction(recovered_tx(caller_b, BENCH_SUCCESS_TARGET, 0, 1))
            .expect("the next transaction should run once exhaustion is cleared");
        assert_eq!(executor.receipts().len(), 1);
        assert!(ctx.finalized_block_zk_gas() >= TX_INTRINSIC_ZK_GAS);
        assert!(ctx.finalized_block_zk_gas() < BLOCK_ZK_GAS_LIMIT);
    }

    #[test]
    fn overflowed_transaction_leaves_no_state_after_clearing_exhaustion() {
        let caller_a = Address::with_last_byte(0x31);
        let caller_b = Address::with_last_byte(0x32);
        let writer = Address::with_last_byte(0x25);
        let mut db = db_with_contracts(&[(caller_a, 0), (caller_b, 0)]);
        // Sets storage slot 0 to 1, then runs the 64 KiB KECCAK256 loop, so the transaction
        // overflows the zk gas budget after it has written storage.
        insert_contract(
            &mut db,
            writer,
            Bytecode::new_raw(Bytes::from(vec![
                opcode::PUSH1,
                0x01,
                opcode::PUSH1,
                0x00,
                opcode::SSTORE,   // slot 0 = 1
                opcode::JUMPDEST, // loop entry at offset 5
                opcode::PUSH3,
                0x01,
                0x00,
                0x00, // len 0x010000 (64 KiB)
                opcode::PUSH1,
                0x00, // memory offset 0
                opcode::KECCAK256,
                opcode::POP, // discard the digest
                opcode::PUSH1,
                0x05,         // jump destination 5
                opcode::JUMP, // loop
            ])),
        );
        let funded_balance =
            db.get_account(&caller_a).expect("db read").expect("caller a is funded").balance;
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db;
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let ctx = unzen_execution_ctx();
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        let err = executor
            .execute_transaction(recovered_tx(caller_a, writer, 0, 1))
            .expect_err("the writer transaction should exceed the zk gas limit");
        assert!(is_zk_gas_limit_exceeded(&err));
        assert_eq!(ctx.finalized_block_zk_gas(), 0);

        executor.clear_zk_gas_exhaustion();
        executor
            .execute_transaction(recovered_tx(caller_b, BENCH_SUCCESS_TARGET, 0, 1))
            .expect("the next transaction should run once exhaustion is cleared");
        let result = executor.finish().expect("executor should finish");
        state.commit_source(&BundleSource(&result.state));

        // The overflowed transaction left nothing behind: no nonce bump, no fee charge and no
        // storage write. Only the next transaction's changes are in the state.
        let a = state.get_account(&caller_a).expect("db read").expect("caller a exists");
        assert_eq!(a.nonce, 0);
        assert_eq!(a.balance, funded_balance);
        assert_eq!(state.get_storage(&writer, &U256::ZERO).expect("db read"), U256::ZERO);
        assert_eq!(
            state.get_account(&caller_b).expect("db read").expect("caller b exists").nonce,
            1
        );
        let finalized = ctx.finalized_block_zk_gas();
        assert!(finalized >= TX_INTRINSIC_ZK_GAS);
        assert!(finalized < BLOCK_ZK_GAS_LIMIT);

        let bundle = result.state;
        assert!(bundle.account(&caller_a).is_none());
        assert!(bundle.account(&writer).is_none());
        assert!(bundle.account(&caller_b).is_some());
    }

    #[test]
    fn can_fit_another_transaction_zk_gas_tracks_the_intrinsic() {
        let chain_spec = Arc::new(unzen_chain_spec());

        {
            let mut state = db_with_contracts(&[]);
            let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
            let mut executor = TaikoBlockExecutor::new(
                evm,
                unzen_execution_ctx(),
                chain_spec.clone(),
                RethReceiptBuilder::default(),
            );
            executor
                .reserve_block_zk_gas(BLOCK_ZK_GAS_LIMIT - TX_INTRINSIC_ZK_GAS)
                .expect("reserve should fit");
            assert!(executor.can_fit_another_transaction_zk_gas());
        }

        {
            let mut state = db_with_contracts(&[]);
            let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
            let mut executor = TaikoBlockExecutor::new(
                evm,
                unzen_execution_ctx(),
                chain_spec.clone(),
                RethReceiptBuilder::default(),
            );
            executor
                .reserve_block_zk_gas(BLOCK_ZK_GAS_LIMIT - TX_INTRINSIC_ZK_GAS + 1)
                .expect("reserve should fit");
            assert!(!executor.can_fit_another_transaction_zk_gas());
        }

        {
            let mut state = db_with_contracts(&[]);
            let mut env = unzen_evm_env();
            env = TaikoEvmFactory.evm_env(TaikoSpecId::SHASTA, env.block, env.version.chain_id);
            let evm = TaikoEvmFactory.create_evm(&mut state, env);
            let mut executor = TaikoBlockExecutor::new(
                evm,
                unzen_execution_ctx(),
                chain_spec,
                RethReceiptBuilder::default(),
            );
            executor
                .reserve_block_zk_gas(BLOCK_ZK_GAS_LIMIT - TX_INTRINSIC_ZK_GAS + 1)
                .expect("pre-Unzen reserve should be a no-op");
            assert!(executor.can_fit_another_transaction_zk_gas());
        }
    }

    #[test]
    fn inspector_error_with_the_same_message_does_not_exhaust_zk_gas() {
        struct FailingInspector;

        impl evm2::Inspector<TaikoEvmTypes> for FailingInspector {
            fn step(&mut self, interp: &mut evm2::interpreter::Interpreter<'_, '_, TaikoEvmTypes>) {
                let message = ZkGasLimitExceeded.to_string();
                let stop = interp.fail(evm2::ExecutionError::Fatal(message.into()));
                interp.set_stop(stop);
            }
        }

        let db = db_with_contracts(&[(BENCH_CALLER, 0)]);
        let evm = TaikoEvmFactory.create_evm_with_inspector(db, unzen_evm_env(), FailingInspector);
        let mut executor = TaikoBlockExecutor::new(
            evm,
            unzen_execution_ctx(),
            Arc::new(unzen_chain_spec()),
            RethReceiptBuilder::default(),
        );
        let tx = recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 0, 1);
        let err = executor.execute_transaction(tx.clone()).unwrap_err();
        assert!(!is_zk_gas_limit_exceeded(&err), "{err:?}");
        executor.evm_mut().set_inspector(evm2::NoopInspector::default());
        executor.execute_transaction(tx).expect("the block must still accept transactions");
    }

    #[test]
    fn executor_discards_limit_exceeded_tx_and_stops_after_it() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[(BENCH_CALLER, 0)]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        assert_eq!(evm.block_zk_gas_used(), Some(0));
        let ctx = unzen_execution_ctx();
        let mut executor = TaikoBlockExecutor::new(
            evm,
            ctx.clone(),
            chain_spec.clone(),
            RethReceiptBuilder::default(),
        );

        let gas_used = executor
            .execute_transaction(recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 0, 1))
            .expect("first transaction should commit");
        let finalized_after_first = ctx.finalized_block_zk_gas();
        assert!(finalized_after_first > 0);

        let err = executor
            .execute_transaction(recovered_tx(BENCH_CALLER, BENCH_LIMIT_TARGET, 1, 1))
            .expect_err("second transaction should be discarded");
        assert!(is_zk_gas_limit_exceeded(&err));
        assert_eq!(ctx.finalized_block_zk_gas(), finalized_after_first);

        let repeated_err = executor
            .execute_transaction(recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 1, 1))
            .expect_err("later transactions should not execute after zk gas exhaustion");
        assert!(is_zk_gas_limit_exceeded(&repeated_err));

        let result = executor.finish().expect("executor should finish after truncation");
        assert_eq!(result.receipts.len(), 1);
        assert_eq!(result.gas_used, gas_used.tx_gas_used());
    }

    #[test]
    fn executor_includes_tx_intrinsic_in_committed_block_zk_gas() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[(BENCH_CALLER, 0)]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let ctx = unzen_execution_ctx();
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        executor
            .execute_transaction(recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 0, 1))
            .expect("successful tx should commit");

        let finalized = ctx.finalized_block_zk_gas();
        assert!(
            finalized >= TX_INTRINSIC_ZK_GAS,
            "finalized block zk gas ({finalized}) must include the per-tx intrinsic charge ({TX_INTRINSIC_ZK_GAS})"
        );
    }

    #[cfg(feature = "prover")]
    #[test]
    fn execute_block_stops_after_non_anchor_zk_gas_exhaustion() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[(BENCH_CALLER, 0)]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let ctx = unzen_execution_ctx();
        let executor =
            TaikoBlockExecutor::new(evm, ctx.clone(), chain_spec, RethReceiptBuilder::default());

        let result = executor.execute_block(vec![
            recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 0, 1),
            recovered_tx(BENCH_CALLER, BENCH_LIMIT_TARGET, 1, 1),
            recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 2, 1),
        ]);

        let result = result.expect("prover execute_block should truncate instead of erroring");
        assert_eq!(result.receipts.len(), 1);
        assert!(result.gas_used > 0);
        assert!(ctx.finalized_block_zk_gas() > 0);
    }

    #[test]
    fn executor_rejects_imported_unzen_block_when_difficulty_mismatches_finalized_zk_gas() {
        let chain_spec = Arc::new(unzen_chain_spec());
        let mut state = db_with_contracts(&[(BENCH_CALLER, 0)]);
        let evm = TaikoEvmFactory.create_evm(&mut state, unzen_evm_env());
        let mut ctx = unzen_execution_ctx();
        ctx.expected_difficulty = Some(U256::ZERO);
        let mut executor =
            TaikoBlockExecutor::new(evm, ctx, chain_spec, RethReceiptBuilder::default());

        executor
            .execute_transaction(recovered_tx(BENCH_CALLER, BENCH_SUCCESS_TARGET, 0, 1))
            .expect("transaction should execute successfully");

        let err: BlockExecutionError = match executor.finish() {
            Ok(_) => panic!("imported Unzen blocks must reject difficulty mismatches"),
            Err(err) => err,
        };
        // zk gas failures keep the internal mapping (JSON-RPC -32603), not INVALID.
        assert!(matches!(err, BlockExecutionError::Internal(_)), "{err:?}");
        assert!(is_zk_gas_difficulty_mismatch(&err));
        assert!(err.to_string().contains("difficulty"));
    }

    #[test]
    fn is_recoverable_non_anchor_tx_error_classifies_recoverable_set() {
        let gas_err = BlockExecutionError::Validation(
            BlockValidationError::TransactionGasLimitMoreThanAvailableBlockGas {
                transaction_gas_limit: 2,
                block_available_gas: 1,
            },
        );
        assert!(is_recoverable_non_anchor_tx_error(&gas_err));

        // A zk gas difficulty mismatch is fatal, not a recoverable per-transaction failure.
        let difficulty_err = BlockExecutionError::other(ZkGasDifficultyMismatch {
            expected: U256::from(1u64),
            got: U256::from(2u64),
        });
        assert!(!is_recoverable_non_anchor_tx_error(&difficulty_err));
    }

    #[test]
    fn test_apply_pre_execution_changes_initializes_anchor_context_from_account_nonce() {
        let chain_spec = Arc::new(TaikoChainSpec::default());
        let config = TaikoEvmConfig::new(chain_spec.clone());
        let golden_touch = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let treasury = get_treasury_address(chain_spec.inner.chain().id());
        let nonce = 7;

        let make_executor = || {
            let mut db = CacheDB::<EmptyDB>::default();
            db.insert_account_info(
                &golden_touch,
                AccountInfo { nonce, balance: U256::ZERO, ..Default::default() },
            );

            let evm_env = config
                .next_evm_env(
                    &alloy_consensus::Header::default(),
                    &TaikoNextBlockEnvAttributes {
                        timestamp: 1,
                        suggested_fee_recipient: Address::ZERO,
                        prev_randao: B256::ZERO,
                        gas_limit: 30_000_000,
                        extra_data: Bytes::new(),
                        base_fee_per_gas: 1,
                        parent_beacon_block_root: None,
                    },
                )
                .expect("next block env should build");
            let evm = config.evm_factory().create_evm(db, evm_env);

            TaikoBlockExecutor::new(
                evm,
                TaikoBlockExecutionCtx {
                    parent_hash: B256::ZERO,
                    parent_beacon_block_root: None,
                    ommers: &[],
                    withdrawals: None,
                    basefee_per_gas: 1,
                    extra_data: Bytes::new(),
                    is_unzen_active: false,
                    expected_difficulty: None,
                    finalized_block_zk_gas: Default::default(),
                },
                chain_spec.clone(),
                RethReceiptBuilder::default(),
            )
        };

        let tx = TxLegacy {
            chain_id: Some(ChainId::from(chain_spec.inner.chain().id())),
            nonce,
            gas_price: 1,
            gas_limit: 21_000,
            to: TxKind::Call(treasury),
            value: U256::ZERO,
            input: Bytes::new(),
        };
        let signature = Signature::new(U256::from(1), U256::from(2), false);
        let signed: TransactionSigned = Signed::new_unchecked(tx, signature, B256::ZERO).into();
        let anchor_tx = signed.with_signer(golden_touch);

        let mut executor_without_init = make_executor();
        assert!(
            executor_without_init.execute_transaction(anchor_tx.clone()).is_err(),
            "without pre-execution initialization, the zero-balance golden-touch tx must not be treated as anchor"
        );

        let mut executor_with_init = make_executor();
        executor_with_init
            .apply_pre_execution_changes()
            .expect("pre-execution changes should succeed");
        assert!(
            executor_with_init.execute_transaction(anchor_tx).is_ok(),
            "pre-execution initialization should seed anchor detection from the golden-touch account nonce"
        );
    }
}
