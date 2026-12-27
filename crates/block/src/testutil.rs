//! Shared test utilities for zk gas integration tests.
//!
//! These helpers are used by `crate::executor`, `crate::tx_selection`, and
//! `alethia_reth_payload::builder::execution` tests to avoid duplicating EVM
//! setup, chain spec creation, and bytecode generation.

use core::fmt;

use alethia_reth_evm::evm::{TaikoEvm, TaikoEvmTypes};
use alloy_consensus::{Signed, TxLegacy, transaction::Recovered};
use alloy_eips::{
    eip2935::{HISTORY_STORAGE_ADDRESS, HISTORY_STORAGE_CODE},
    eip4788::{BEACON_ROOTS_ADDRESS, BEACON_ROOTS_CODE},
};
use alloy_hardforks::ForkCondition;
use alloy_primitives::{Address, B256, Bytes, ChainId, Signature, TxKind, U256, address};
use evm2::{
    AccountInfo, DatabaseError,
    bytecode::Bytecode,
    evm::{Database, InMemoryDB},
    interpreter::op as opcode,
};
use reth_ethereum_primitives::{EthPrimitives, Receipt, TransactionSigned};
use reth_evm::{
    BlockExecutionError, BlockExecutionOutput, BlockExecutor, CommitChanges, Evm,
    FromTxWithEncoded, GasOutput,
    execute::{BlockBuilder, BlockBuilderOutcome, ExecutorTx},
};
use reth_evm_ethereum::EthEvmEnv;
use reth_storage_api::StateProvider;
use reth_trie_common::updates::TrieUpdates;

use crate::factory::TaikoBlockExecutionCtx;
use alethia_reth_chainspec::{
    TAIKO_DEVNET,
    hardfork::TaikoHardfork,
    spec::{TaikoChainSpec, TaikoDevnetConfigExt},
};
use alethia_reth_evm::{factory::TaikoEvmFactory, spec::TaikoSpecId};

/// Target address for contracts whose execution succeeds within the zk gas budget.
pub const BENCH_SUCCESS_TARGET: Address = Address::with_last_byte(0x21);

/// Target address for contracts whose execution exceeds the zk gas limit.
pub const BENCH_LIMIT_TARGET: Address = Address::with_last_byte(0x22);

/// Target address for contracts whose execution fits the full block zk gas budget but not the
/// tx-pool budget after reserving zk gas for the anchor transaction.
pub const BENCH_NEAR_LIMIT_TARGET: Address = Address::with_last_byte(0x23);

/// Target address for the switch contract from [`switch_keccak_bytecode`]: a call with calldata
/// sets its switch, and a call without calldata exceeds the zk gas limit until the switch is set.
pub const BENCH_SWITCH_TARGET: Address = Address::with_last_byte(0x24);

/// Target address for [`failed_point_evaluation_bytecode`], whose execution exceeds the zk gas
/// limit even under a 1M gas limit.
pub const BENCH_SMALL_LIMIT_TARGET: Address = Address::with_last_byte(0x25);

/// Returns a [`TaikoChainSpec`] with Unzen activated at timestamp 0.
pub fn unzen_chain_spec() -> TaikoChainSpec {
    let mut chain_spec = (*TAIKO_DEVNET).as_ref().clone();
    chain_spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(0));
    chain_spec
}

/// Returns an [`EthEvmEnv`] configured for Unzen execution.
pub fn unzen_evm_env() -> EthEvmEnv<TaikoEvmTypes> {
    let mut env = TaikoEvmFactory.evm_env(TaikoSpecId::UNZEN, Default::default(), 167);
    env.block.number = U256::from(1_u64);
    env.block.timestamp = U256::from(1_u64);
    env.block.gas_limit = U256::from(30_000_000);
    env.block.blob_basefee = U256::ONE;
    env
}

/// Returns a [`TaikoBlockExecutionCtx`] for Unzen test blocks.
pub fn unzen_execution_ctx<'a>() -> TaikoBlockExecutionCtx<'a> {
    TaikoBlockExecutionCtx {
        parent_hash: B256::ZERO,
        parent_beacon_block_root: Some(B256::ZERO),
        ommers: &[],
        withdrawals: None,
        basefee_per_gas: 0,
        extra_data: Bytes::default(),
        is_unzen_active: true,
        expected_difficulty: None,
        finalized_block_zk_gas: Default::default(),
    }
}

/// Returns the Unzen test chain with Etna active from timestamp zero.
pub fn etna_chain_spec() -> TaikoChainSpec {
    TAIKO_DEVNET.clone_with_devnet_etna_timestamp(0).unwrap()
}

/// Returns an [`EthEvmEnv`] configured for Etna execution.
pub fn etna_evm_env() -> EthEvmEnv<TaikoEvmTypes> {
    let mut env = TaikoEvmFactory.evm_env(TaikoSpecId::ETNA, unzen_evm_env().block, 167);
    env.block.slot_num = U256::ONE;
    env
}

/// Returns an Etna execution context with 29-byte extraData and the supplied beacon root.
pub fn etna_execution_ctx<'a>(root: B256) -> TaikoBlockExecutionCtx<'a> {
    let mut ctx = unzen_execution_ctx();
    ctx.extra_data = vec![
        100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ]
    .into();
    ctx.parent_beacon_block_root = Some(root);
    ctx
}

/// Returns the `EtnaStaking` proxy address built into the [`etna_chain_spec`] chain.
pub fn etna_test_staking_address() -> Address {
    address!("0x1670010000000000000000000000000000010003")
}

/// Builds a recovered legacy transaction targeting `to` from `caller` with empty calldata,
/// defaulting to the Devnet chain id (`167`).
pub fn recovered_tx(
    caller: Address,
    to: Address,
    nonce: u64,
    gas_price: u64,
) -> Recovered<TransactionSigned> {
    recovered_tx_with_input(caller, to, nonce, gas_price, Bytes::default())
}

/// Builds a recovered legacy transaction targeting `to` from `caller` with the given calldata,
/// defaulting to the Devnet chain id (`167`).
pub fn recovered_tx_with_input(
    caller: Address,
    to: Address,
    nonce: u64,
    gas_price: u64,
    input: Bytes,
) -> Recovered<TransactionSigned> {
    legacy_recovered_tx(caller, to, nonce, gas_price, 167, input)
}

/// Builds a recovered legacy transaction like [`recovered_tx`], with an explicit gas limit.
pub fn recovered_tx_with_gas_limit(
    caller: Address,
    to: Address,
    nonce: u64,
    gas_price: u64,
    gas_limit: u64,
) -> Recovered<TransactionSigned> {
    signed_legacy_tx(caller, to, nonce, gas_price, 167, Bytes::default(), gas_limit)
}

/// Builds a recovered legacy transaction with a 5M gas limit and a placeholder signature.
pub(crate) fn legacy_recovered_tx(
    caller: Address,
    to: Address,
    nonce: u64,
    gas_price: u64,
    chain_id: u64,
    input: Bytes,
) -> Recovered<TransactionSigned> {
    signed_legacy_tx(caller, to, nonce, gas_price, chain_id, input, 5_000_000)
}

/// Builds a recovered legacy transaction with a placeholder signature.
///
/// The transaction hash is a placeholder too: the caller's last address byte, with the nonce in
/// the first eight bytes, so one caller's transactions at different nonces have distinct hashes.
fn signed_legacy_tx(
    caller: Address,
    to: Address,
    nonce: u64,
    gas_price: u64,
    chain_id: u64,
    input: Bytes,
    gas_limit: u64,
) -> Recovered<TransactionSigned> {
    let tx = TxLegacy {
        chain_id: Some(ChainId::from(chain_id)),
        nonce,
        gas_price: gas_price.into(),
        gas_limit,
        to: TxKind::Call(to),
        value: U256::ZERO,
        input,
    };
    let signature = Signature::new(U256::from(1_u64), U256::from(2_u64), false);
    let mut hash = B256::with_last_byte(caller.as_slice()[19]);
    hash[..8].copy_from_slice(&nonce.to_be_bytes());
    Recovered::new_unchecked(Signed::new_unchecked(tx, signature, hash).into(), caller)
}

/// Creates an in-memory database preloaded with the standard test contracts and caller accounts.
pub fn db_with_contracts(accounts: &[(Address, u64)]) -> InMemoryDB {
    let mut db = InMemoryDB::default();
    insert_contract(&mut db, BENCH_SUCCESS_TARGET, arithmetic_bytecode());
    insert_contract(&mut db, BENCH_LIMIT_TARGET, limit_exceeding_keccak_bytecode());
    insert_contract(&mut db, BENCH_NEAR_LIMIT_TARGET, near_limit_keccak_bytecode());
    insert_contract(&mut db, BENCH_SWITCH_TARGET, switch_keccak_bytecode());
    insert_contract(&mut db, BENCH_SMALL_LIMIT_TARGET, failed_point_evaluation_bytecode());
    for &(address, nonce) in accounts {
        db.insert_account_info(
            &address,
            AccountInfo { nonce, balance: U256::from(10_000_000_000_u64), ..Default::default() },
        );
    }
    db
}

/// Inserts a contract bytecode at the given address.
pub fn insert_contract(db: &mut InMemoryDB, address: Address, bytecode: Bytecode) {
    let code_hash = bytecode.hash_slow();
    db.insert_account_info(
        &address,
        AccountInfo {
            nonce: 1,
            balance: U256::ZERO,
            code_hash,
            code: Some(bytecode),
            ..Default::default()
        },
    );
}

/// Installs the EIP-4788 and EIP-2935 system contracts, so block-start writes can be read back.
pub fn insert_system_contracts(db: &mut InMemoryDB) {
    insert_contract(db, BEACON_ROOTS_ADDRESS, Bytecode::new_raw(BEACON_ROOTS_CODE.clone()));
    insert_contract(db, HISTORY_STORAGE_ADDRESS, Bytecode::new_raw(HISTORY_STORAGE_CODE.clone()));
}

/// Returns bytecode that runs each entry of `values` (code pushing exactly one word) in order,
/// stores entry `i`'s word in slot `i` before the next entry runs, then stops. Panics above 256
/// entries.
pub fn slot_recorder_bytecode(values: &[&[u8]]) -> Bytecode {
    let mut code = Vec::new();
    for (slot, value) in values.iter().enumerate() {
        let slot = u8::try_from(slot).expect("the recorder stores at most 256 values");
        code.extend_from_slice(value);
        code.extend_from_slice(&[opcode::PUSH1, slot, opcode::SSTORE]);
    }
    code.push(opcode::STOP);
    Bytecode::new_raw(code.into())
}

/// Database fault that [`FailingStorageDb`] injects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InjectedDbError;

impl fmt::Display for InjectedDbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("injected database fault")
    }
}

impl core::error::Error for InjectedDbError {}

/// In-memory database whose read of one storage slot fails with [`InjectedDbError`], so tests can
/// check how a fault of the node's own database surfaces. Every other read is served by `inner`.
#[derive(Debug)]
pub struct FailingStorageDb {
    /// Database that serves every read except the failing one.
    pub inner: InMemoryDB,
    /// Account and storage slot whose read fails.
    pub failing: (Address, U256),
}

impl Database for FailingStorageDb {
    /// Forwards native errors, including the injected fatal storage error.
    type Error = DatabaseError;

    /// Loads the fixture's account data without injecting a failure.
    fn get_account(&mut self, address: &Address) -> Result<Option<AccountInfo>, Self::Error> {
        self.inner.get_account(address)
    }

    /// Loads bytecode for the requested fixture contract.
    fn get_code_by_hash(&mut self, code_hash: &B256) -> Result<Bytecode, Self::Error> {
        self.inner.get_code_by_hash(code_hash)
    }

    /// Fails on exactly the selected slot, preserving other reads.
    fn get_storage(&mut self, address: &Address, index: &U256) -> Result<U256, Self::Error> {
        if (*address, *index) == self.failing {
            return Err(DatabaseError::new(InjectedDbError, true));
        }
        self.inner.get_storage(address, index)
    }

    /// Delegates historical block hashes to the fixture.
    fn get_block_hash(&mut self, number: &U256) -> Result<B256, Self::Error> {
        self.inner.get_block_hash(number)
    }
}

/// Simple arithmetic bytecode: `PUSH1 1, PUSH1 2, ADD, STOP`.
pub fn arithmetic_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x01,
        opcode::PUSH1,
        0x02,
        opcode::ADD,
        opcode::STOP,
    ]))
}

/// KECCAK256 bytecode that exceeds the zk gas block limit.
///
/// Hashes a 64 KiB memory region in an infinite loop so the accumulated metered KECCAK256 cost
/// busts the 100M Unzen block zk gas limit within the per-tx EVM gas budget, even after the
/// recalibration lowered the keccak256 opcode multiplier (85 -> 31). The interpreter-path meter
/// aborts with the zk gas limit error before the loop runs out of EVM gas.
pub fn limit_exceeding_keccak_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::JUMPDEST, // loop entry at offset 0
        opcode::PUSH3,
        0x01,
        0x00,
        0x00, // len 0x010000 (64 KiB)
        opcode::PUSH1,
        0x00, // memory offset 0
        opcode::KECCAK256,
        opcode::POP, // discard the digest
        opcode::PUSH1,
        0x00,         // jump destination 0
        opcode::JUMP, // loop
    ]))
}

/// Bytecode that calls the point evaluation precompile (`0x0a`) with every gas unit left and an
/// empty input.
///
/// The precompile rejects the input and keeps all the gas it was given, which is charged at its
/// 859 multiplier, so the call exceeds the 100M block zk gas budget under any gas limit from
/// roughly 120k up.
pub fn failed_point_evaluation_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH0, // return size
        opcode::PUSH0, // return offset
        opcode::PUSH0, // input size
        opcode::PUSH0, // input offset
        opcode::PUSH1,
        0x0a,        // point evaluation precompile
        opcode::GAS, // forward all remaining gas
        opcode::STATICCALL,
        opcode::STOP,
    ]))
}

/// KECCAK256 bytecode that consumes about 99.04M zk gas under the Unzen schedule.
///
/// Expanding memory to offset `0x135a00` keeps the transaction below the full 100M block budget,
/// but pushes it above the 98M user budget left after the tx-pool anchor reserve.
pub fn near_limit_keccak_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::PUSH1,
        0x20, // hash one 32-byte word
        opcode::PUSH3,
        0x13,
        0x5a,
        0x00, // memory offset 0x135a00
        opcode::KECCAK256,
        opcode::STOP,
    ]))
}

/// Switch contract whose zk gas use depends on storage slot 0.
///
/// With calldata it sets slot 0 to 1 and stops. Without calldata it stops if slot 0 is set, and
/// otherwise runs the 64 KiB KECCAK256 loop of [`limit_exceeding_keccak_bytecode`], which exceeds
/// the zk gas limit. A transaction that overflows before the switch is set therefore fits after.
pub fn switch_keccak_bytecode() -> Bytecode {
    Bytecode::new_raw(Bytes::from(vec![
        opcode::CALLDATASIZE,
        opcode::ISZERO,
        opcode::PUSH1,
        0x0b, // jump to the no-calldata branch
        opcode::JUMPI,
        opcode::PUSH1,
        0x01,
        opcode::PUSH1,
        0x00,
        opcode::SSTORE, // slot 0 = 1
        opcode::STOP,
        opcode::JUMPDEST, // no-calldata branch at offset 0x0b
        opcode::PUSH1,
        0x00,
        opcode::SLOAD,
        opcode::ISZERO,
        opcode::PUSH1,
        0x14, // jump to the loop while slot 0 is unset
        opcode::JUMPI,
        opcode::STOP,
        opcode::JUMPDEST, // loop entry at offset 0x14
        opcode::PUSH3,
        0x01,
        0x00,
        0x00, // len 0x010000 (64 KiB)
        opcode::PUSH1,
        0x00, // memory offset 0
        opcode::KECCAK256,
        opcode::POP, // discard the digest
        opcode::PUSH1,
        0x14,         // jump destination 0x14
        opcode::JUMP, // loop
    ]))
}

/// Minimal [`BlockBuilder`] adapter backed by a [`BlockExecutor`] for unit tests.
pub struct ExecutorBackedBuilder<E> {
    /// The underlying executor.
    pub executor: E,
    /// Environment snapshot used to check gas and fee limits during selection.
    env: EthEvmEnv<TaikoEvmTypes>,
    /// Error the next transaction fails with, before it reaches the executor.
    pub next_error: Option<BlockExecutionError>,
}

impl<'a, E: BlockExecutor<Evm = TaikoEvm<'a>>> ExecutorBackedBuilder<E> {
    /// Captures the same execution parameters the supplied executor uses.
    pub fn new(executor: E) -> Self {
        let evm = executor.evm();
        let env = EthEvmEnv::new_with_version(evm.config_spec_id(), *evm.block(), *evm.version());
        Self { executor, env, next_error: None }
    }
}

impl<E> BlockBuilder for ExecutorBackedBuilder<E>
where
    E: BlockExecutor<
            Transaction = TransactionSigned,
            Receipt = Receipt,
            Evm: Evm<Transaction: FromTxWithEncoded<TransactionSigned>>,
        >,
{
    /// Ethereum primitives used by the test transactions.
    type Primitives = EthPrimitives;
    /// Underlying executor driven by the tests.
    type Executor = E;
    /// Snapshot of the supplied EVM configuration.
    type EvmEnv = EthEvmEnv<TaikoEvmTypes>;

    /// Returns the execution parameters used for selection.
    fn evm_env(&self) -> &Self::EvmEnv {
        &self.env
    }

    /// Runs the real system changes before selecting any transactions.
    fn apply_pre_execution_changes(&mut self) -> Result<(), BlockExecutionError> {
        self.executor.apply_pre_execution_changes()
    }

    /// Applies the caller's decision to the real executor's detached changes.
    fn execute_transaction_with_commit_condition(
        &mut self,
        tx: impl ExecutorTx<Self::Executor>,
        f: impl FnOnce(
            &evm2::TxResult<<E::Evm as Evm>::EvmTypes>,
            evm2::TxStateChanges<'_>,
        ) -> CommitChanges,
    ) -> Result<Option<GasOutput>, BlockExecutionError> {
        if let Some(err) = self.next_error.take() {
            return Err(err);
        }
        self.executor.execute_transaction_with_commit_condition(tx, f)
    }

    /// Selection executes transactions only through the commit condition.
    fn execute_transaction_with_result_closure(
        &mut self,
        _tx: impl ExecutorTx<Self::Executor>,
        _f: impl FnOnce(&E::TransactionResultWithState),
    ) -> Result<GasOutput, BlockExecutionError> {
        unreachable!("the result closure is not used in these unit tests")
    }

    /// This selection-only adapter has no parent header or assembler.
    fn finish_with_state_root(
        self,
        _state_provider: impl StateProvider,
        _state_root: impl FnOnce(
            &BlockExecutionOutput<Receipt>,
        ) -> Result<Option<(B256, TrieUpdates)>, BlockExecutionError>,
    ) -> Result<BlockBuilderOutcome<Self::Primitives>, BlockExecutionError> {
        unreachable!("finish is not used in these unit tests")
    }

    /// Returns the executor to mutate its selection state.
    fn executor_mut(&mut self) -> &mut Self::Executor {
        &mut self.executor
    }

    /// Exposes gas already committed by the executor.
    fn executor(&self) -> &Self::Executor {
        &self.executor
    }

    /// Returns the executor after selection.
    fn into_executor(self) -> Self::Executor {
        self.executor
    }
}
