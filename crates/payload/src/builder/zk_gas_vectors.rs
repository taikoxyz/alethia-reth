//! Runner for the shared Unzen zk gas block vectors.
//!
//! The vectors live in taiko-mono's `testdata/zk_gas_vectors`, found through
//! `ZK_GAS_VECTORS_DIR`. alethia-reth is the reference client: with `ZK_GAS_VECTORS_WRITE=1`
//! this runner writes each block vector's `expected` values and its zk gas trace
//! (`traces/<id>.jsonl`), otherwise it asserts them.
//!
//! A vector's txs are signed and built into block 1 on top of a genesis parent through the
//! production legacy-mode path ([`execute_provided_transactions`]). The runner then checks that
//! the built block imports, that the built block plus the truncated tx (if any) and the built
//! block with its difficulty raised by one both fail import, and that prover-mode execution of the
//! full tx list commits the same txs with the same zk gas.
//!
//! The trace takes its charges from the build, whose meter reports every event. The state each
//! step starts from comes from a replay of the same txs on the same parent state through an
//! inspector EVM with [`TraceFactsInspector`]; the replay must charge exactly like the build.

use std::{collections::BTreeMap, sync::Arc};

use alloy_consensus::{BlockBody, Header, SignableTransaction, TxEip1559, proofs};
use alloy_eips::Encodable2718;
use alloy_primitives::{Address, B256, Bytes, TxKind, U64, U128, U256, address, keccak256};
use alloy_signer::SignerSync;
use alloy_signer_local::PrivateKeySigner;
use evm2::{evm::InMemoryDB, interpreter::op as opcode};
use reth::consensus::{Consensus, ConsensusError, FullConsensus, HeaderValidator};
use reth_ethereum::{Block, EthPrimitives, Receipt, TransactionSigned as EthTransactionSigned};
use reth_evm::{
    BlockExecutionError, BlockExecutionOutput, BlockExecutor, CommitChanges, ConfigureEvm, EvmEnv,
    GasOutput,
    execute::{BlockBuilder, BlockBuilderOutcome, ExecutorTx},
};
use reth_primitives_traits::{
    Account, Recovered, RecoveredBlock, SealedBlock, SealedHeader, StorageEntry,
};
use reth_provider::{HashingWriter, test_utils::create_test_provider_factory};
use reth_storage_api::{StateProvider, StateProviderBox};
use reth_trie_common::{HashedPostState, updates::TrieUpdates};
use serde::{Deserialize, Serialize};

use alethia_reth_block::{
    config::{TaikoEvmConfig, TaikoNextBlockEnvAttributes},
    derived_block::execute_derived_block,
    executor::{TaikoBlockExecutor, is_zk_gas_limit_exceeded},
    testutil::unzen_chain_spec,
};
use alethia_reth_chainspec::TAIKO_DEVNET_CHAIN_ID;
use alethia_reth_consensus::validation::{
    ANCHOR_V3_V4_GAS_LIMIT, ANCHOR_V4_SELECTOR, TaikoBeaconConsensus, TaikoBlockReader,
};
use alethia_reth_evm::{
    evm::TaikoEvmTypes,
    zk_gas::{
        adapter::ZK_GAS_LIMIT_ERR,
        trace::{
            TraceFactsInspector, TraceLog, TraceRecord, TxEndStatus, block_tx_lines, render,
            sync_trace_file,
        },
        unzen::TX_INTRINSIC_ZK_GAS,
    },
};
use alethia_reth_primitives::addresses::{TAIKO_GOLDEN_TOUCH_ADDRESS, get_treasury_address};

use self::corpus::{AllocAccount, alloc_db, check_expected, for_each_vector};
use super::execution::{
    ExecutionOutcome, execute_provided_transactions, tests::GOLDEN_TOUCH_PRIVATE_KEY,
};

/// The harness runner's corpus helpers. Including the file keeps them out of the evm crate's API.
#[path = "../../../evm/src/zk_gas/corpus.rs"]
mod corpus;

/// Chain id of every block vector (Taiko devnet, with Shasta and Unzen active from genesis).
const VECTOR_CHAIN_ID: u64 = TAIKO_DEVNET_CHAIN_ID;

/// Verdict of an import that succeeded.
const ACCEPT: &str = "accept";

/// Verdict of an import that failed.
const REJECT: &str = "reject";

/// One block-layer vector file. Metadata fields (`cells`, `description`, ...) are checked by
/// `check.py` and ignored here.
#[derive(Debug, Deserialize)]
struct BlockVector {
    /// Vector id, equal to the file name without `.json`.
    id: String,
    input: BlockInput,
    /// Expected outputs; absent until reth's write mode generates them.
    expected: Option<BlockExpected>,
}

/// A block on top of genesis: its environment, the pre-state and the txs to build it from.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockInput {
    env: VectorEnv,
    /// Pre-state accounts; the whole pre-state of the block.
    alloc: BTreeMap<Address, AllocAccount>,
    /// Txs handed to the block builder, in order; `txs[0]` is the anchor.
    txs: Vec<TxInput>,
}

/// Environment of block 1.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct VectorEnv {
    /// Chain id; must be [`VECTOR_CHAIN_ID`].
    chain_id: U64,
    /// Block number; must be 1.
    number: U64,
    timestamp: U64,
    base_fee: U64,
    coinbase: Address,
    gas_limit: U64,
    /// `prevrandao` (header `mix_hash`).
    prev_randao: B256,
    /// Header extra data: the base fee sharing percentage and a 6-byte proposal id.
    extra_data: Bytes,
}

/// One EIP-1559 tx without an access list.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TxInput {
    signer: Signer,
    nonce: U64,
    /// Callee; `None` is a contract creation.
    to: Option<Address>,
    gas: U64,
    max_fee: U128,
    max_priority_fee: U128,
    /// Value in wei.
    value: U256,
    /// Calldata, or init code for a creation.
    data: Bytes,
}

/// Signer of a vector tx: `"golden_touch"` or a JSON integer `k` in `1..2^32`.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Signer {
    /// The golden touch account, which signs the anchor.
    GoldenTouch,
    /// The account whose private key is `k` as a 32-byte big-endian number.
    #[serde(untagged)]
    Key(u32),
}

impl Signer {
    fn private_key_signer(self) -> PrivateKeySigner {
        match self {
            Self::GoldenTouch => {
                GOLDEN_TOUCH_PRIVATE_KEY.parse().expect("golden touch private key parses")
            }
            Self::Key(key) => PrivateKeySigner::from_bytes(&B256::from(U256::from(key)))
                .expect("a nonzero key below 2^32 is a valid secp256k1 secret key"),
        }
    }
}

fn signer_address(key: u32) -> Address {
    Signer::Key(key).private_key_signer().address()
}

/// Expected outputs of a block vector, in vector-file field order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BlockExpected {
    /// Signed EIP-2718 bytes of every input tx, in input order.
    raw_txs: Vec<Bytes>,
    /// Input indices of the txs in the built block.
    included: Vec<usize>,
    /// First input index dropped because it exceeded the block zk gas limit.
    truncated_at: Option<usize>,
    /// Block zk gas total after each included tx.
    cumulative_zk_gas: Vec<U64>,
    /// Block zk gas total, equal to the header difficulty.
    block_zk_gas: U64,
    state_root: B256,
    /// Verdict of importing the built block; always [`ACCEPT`].
    import_built: String,
    /// Verdict of importing the built block plus `txs[truncated_at]`; [`REJECT`] when truncated.
    import_extended: Option<String>,
    /// Verdict of importing the built block with difficulty + 1; always [`REJECT`].
    import_wrong_difficulty: String,
}

/// The built block and what the builder did with each input tx.
#[derive(Debug)]
struct BuildOutcome {
    /// Input indices of the committed txs.
    included: Vec<usize>,
    /// Input index of the tx that exceeded the block zk gas limit, if any.
    truncated_at: Option<usize>,
    /// Finalized block zk gas after each committed tx.
    cumulative_zk_gas: Vec<u64>,
    block: SealedBlock<Block>,
    /// What the builder did with each tx it executed, in input order.
    outcomes: Vec<TxOutcome>,
    /// The zk gas events the build's meter reported during each executed tx.
    tx_records: Vec<Vec<TraceRecord>>,
}

/// Builds the block of `input`, imports it and its two invalid variants, runs prover-mode
/// execution and replays the txs for the trace, then returns the expected values of the vector and
/// its trace file text.
///
/// Panics, naming the failed check, when the built block does not import, when an invalid variant
/// imports or fails for a reason other than zk gas, when build and prover disagree, when build and
/// the inspector replay disagree ("reth plain/inspector trace divergence"), and when the vector is
/// malformed (wrong environment, the anchor not included).
fn run_block_traced(input: &BlockInput) -> (BlockExpected, String) {
    check_env(&input.env);
    let txs = sign_txs(input);
    let state = vector_state(&input.alloc);
    let parent = parent_header(input, &state);
    let built = build(input, &txs, &parent, &state, false);

    if let Err(err) = import(input, &parent, &state, &built.block) {
        panic!("reth import rejected the built block: {err}");
    }

    let import_extended = built.truncated_at.map(|index| {
        match import(input, &parent, &state, &with_extra_tx(&built.block, &txs[index])) {
            Ok(()) => panic!("reth import accepted the built block plus truncated tx {index}"),
            Err(err) if err.ends_with(ZK_GAS_LIMIT_ERR) => REJECT.to_owned(),
            Err(err) => panic!(
                "reth import rejected the built block plus truncated tx {index} for a reason \
                 other than the zk gas limit: {err}"
            ),
        }
    });

    match import(input, &parent, &state, &with_difficulty_plus_one(&built.block)) {
        Ok(()) => panic!("reth import accepted the built block with difficulty + 1"),
        Err(err) if err.contains("zk gas header difficulty mismatch") => {}
        Err(err) => panic!(
            "reth import rejected the built block with difficulty + 1 for a reason other than the \
             zk gas difficulty: {err}"
        ),
    }

    let block_zk_gas = built.cumulative_zk_gas.last().copied().unwrap_or_default();
    let (prover_included, prover_zk_gas) = prove(input, &txs, &parent);
    if prover_included != built.included || prover_zk_gas != block_zk_gas {
        panic!(
            "reth build/prover divergence: build included {:?} with {block_zk_gas} zk gas, prover \
             included {prover_included:?} with {prover_zk_gas}",
            built.included
        );
    }

    let BuildOutcome { outcomes: replay_outcomes, tx_records: replay_records, .. } =
        build(input, &txs, &parent, &state, true);
    if replay_outcomes != built.outcomes {
        panic!(
            "reth plain/inspector trace divergence: the build's tx outcomes {:?}, the inspector \
             replay's {replay_outcomes:?}",
            built.outcomes
        );
    }
    let mut lines = Vec::new();
    for (index, outcome) in built.outcomes.iter().enumerate() {
        let status = match outcome {
            TxOutcome::Committed { .. } => TxEndStatus::Committed,
            TxOutcome::Skipped(_) => TxEndStatus::Skipped,
            TxOutcome::ZkGasLimit => TxEndStatus::Aborted,
        };
        let tx_lines =
            block_tx_lines(index, status, &built.tx_records[index], &replay_records[index])
                .unwrap_or_else(|err| panic!("tx {index}: {err}"));
        lines.extend(tx_lines);
    }

    let expected = BlockExpected {
        raw_txs: txs.iter().map(|tx| tx.encoded_2718().into()).collect(),
        included: built.included,
        truncated_at: built.truncated_at,
        cumulative_zk_gas: built.cumulative_zk_gas.into_iter().map(U64::from).collect(),
        block_zk_gas: U64::from(block_zk_gas),
        state_root: built.block.header().state_root,
        import_built: ACCEPT.to_owned(),
        import_extended,
        import_wrong_difficulty: REJECT.to_owned(),
    };
    (expected, render(&lines))
}

fn check_env(env: &VectorEnv) {
    let chain_id: u64 = env.chain_id.to();
    assert_eq!(chain_id, VECTOR_CHAIN_ID, "block vectors run on chain {VECTOR_CHAIN_ID}");
    let number: u64 = env.number.to();
    assert_eq!(number, 1, "block vectors build block 1 on top of genesis");
}

fn sign_txs(input: &BlockInput) -> Vec<Recovered<EthTransactionSigned>> {
    let chain_id = input.env.chain_id.to();
    input
        .txs
        .iter()
        .enumerate()
        .map(|(index, tx)| {
            let signer = tx.signer.private_key_signer();
            let unsigned = TxEip1559 {
                chain_id,
                nonce: tx.nonce.to(),
                gas_limit: tx.gas.to(),
                max_fee_per_gas: tx.max_fee.to(),
                max_priority_fee_per_gas: tx.max_priority_fee.to(),
                to: tx.to.map_or(TxKind::Create, TxKind::Call),
                value: tx.value,
                access_list: Default::default(),
                input: tx.data.clone(),
            };
            let signature = signer
                .sign_hash_sync(&unsigned.signature_hash())
                .unwrap_or_else(|err| panic!("tx {index}: signing failed: {err}"));
            let signed: EthTransactionSigned = unsigned.into_signed(signature).into();
            Recovered::new_unchecked(signed, signer.address())
        })
        .collect()
}

/// Builds block 1 from `txs` through the production legacy-mode flow: `builder_for_next_block`,
/// pre-execution changes, [`execute_provided_transactions`] and `finish`. With `inspect` the EVM
/// also runs [`TraceFactsInspector`], which adds each step's initial state to the trace records.
fn build(
    input: &BlockInput,
    txs: &[Recovered<EthTransactionSigned>],
    parent: &SealedHeader,
    state: &StateProviderBox,
    inspect: bool,
) -> BuildOutcome {
    let evm_config = vector_evm_config();
    let db = vector_db(input, parent);
    let builder = evm_config
        .builder_for_next_block(db, parent, next_block_attributes(&input.env))
        .unwrap_or_else(|err| panic!("next block builder: {err}"));
    let log = TraceLog::default();
    let mut builder = RecordingBuilder::new(builder, log.clone());
    let evm = builder.evm_mut();
    if inspect {
        evm.set_inspector(TraceFactsInspector::new(log.clone()));
    }
    evm.meter_mut().expect("Unzen installs a zk gas meter").set_trace_sink(Some(Box::new(log)));

    builder
        .apply_pre_execution_changes()
        .unwrap_or_else(|err| panic!("build: pre-execution changes failed: {err}"));
    let base_fee = builder.evm_env().block_base_fee();
    match execute_provided_transactions(&mut builder, txs, base_fee, None, &Default::default()) {
        Ok(ExecutionOutcome::Completed(_)) => {}
        Ok(ExecutionOutcome::Cancelled) => panic!("build: cancelled"),
        Err(err) => panic!("build: tx execution failed: {err}"),
    }
    let outcomes = std::mem::take(&mut builder.outcomes);
    let tx_records = std::mem::take(&mut builder.tx_records);
    let BlockBuilderOutcome { block, .. } =
        builder.finish(state, None).unwrap_or_else(|err| panic!("build: finish failed: {err}"));
    let block = block.into_sealed_block();

    let mut included = Vec::new();
    let mut cumulative_zk_gas = Vec::new();
    let mut truncated_at = None;
    for (index, outcome) in outcomes.iter().enumerate() {
        match outcome {
            TxOutcome::Committed { block_zk_gas } => {
                included.push(index);
                cumulative_zk_gas.push(*block_zk_gas);
            }
            TxOutcome::Skipped(reason) if index == 0 => {
                panic!("build: the anchor (tx 0) was skipped: {reason}")
            }
            TxOutcome::Skipped(_) => {}
            TxOutcome::ZkGasLimit => truncated_at = Some(index),
        }
    }
    assert_eq!(included.first(), Some(&0), "build: the anchor (tx 0) must be included");
    BuildOutcome { included, truncated_at, cumulative_zk_gas, block, outcomes, tx_records }
}

/// Imports `block` on top of the vector's genesis parent and pre-state, like a node does: header
/// and pre-execution checks, then the manual execution loop (pre-execution changes, every tx,
/// post-execution changes, which validate the header difficulty), the state root, and the
/// post-execution consensus checks.
///
/// Execution goes through `execute_transaction` one tx at a time instead of `execute_block`,
/// whose `prover`-feature override silently skips failing txs.
fn import(
    input: &BlockInput,
    parent: &SealedHeader,
    state: &StateProviderBox,
    block: &SealedBlock<Block>,
) -> Result<(), String> {
    let chain_spec = Arc::new(unzen_chain_spec());
    let evm_config = TaikoEvmConfig::new(chain_spec.clone());
    let consensus = TaikoBeaconConsensus::new(chain_spec, Arc::new(NoBlockReader));
    let stage = |stage: &'static str| move |err: ConsensusError| format!("{stage}: {err}");

    consensus.validate_header(block.sealed_header()).map_err(stage("header"))?;
    consensus
        .validate_header_against_parent(block.sealed_header(), parent)
        .map_err(stage("header against parent"))?;
    consensus.validate_block_pre_execution(block).map_err(stage("pre-execution checks"))?;
    let recovered = block.clone().try_recover().map_err(|err| format!("sender recovery: {err}"))?;

    let mut executor = evm_config
        .executor_for_block(vector_db(input, parent), block)
        .map_err(|err| format!("block executor: {err}"))?;
    executor
        .apply_pre_execution_changes()
        .map_err(|err| format!("pre-execution changes: {err}"))?;
    for (index, tx) in recovered.transactions_recovered().enumerate() {
        executor.execute_transaction(tx).map_err(|err| format!("tx {index}: {err}"))?;
    }
    let result = executor.finish().map_err(|err| format!("post-execution changes: {err}"))?;

    let hashed_state = state
        .hashed_post_state(&result.state)
        .map_err(|err| format!("hashed post-state: {err}"))?;
    let state_root = state.state_root(hashed_state).map_err(|err| format!("state root: {err}"))?;
    if state_root != block.header().state_root {
        return Err(format!(
            "state root: header has {}, execution produced {state_root}",
            block.header().state_root
        ));
    }

    FullConsensus::<EthPrimitives>::validate_block_post_execution(
        &consensus, &recovered, &result, None, None,
    )
    .map_err(stage("post-execution checks"))
}

/// Executes a derived block holding every input tx in prover mode and returns the input indices
/// of the txs it committed and the finalized block zk gas.
fn prove(
    input: &BlockInput,
    txs: &[Recovered<EthTransactionSigned>],
    parent: &SealedHeader,
) -> (Vec<usize>, u64) {
    let evm_config = vector_evm_config();
    let env = &input.env;
    let header = Header {
        parent_hash: parent.hash(),
        number: env.number.to(),
        timestamp: env.timestamp.to(),
        beneficiary: env.coinbase,
        mix_hash: env.prev_randao,
        gas_limit: env.gas_limit.to(),
        base_fee_per_gas: Some(env.base_fee.to()),
        extra_data: env.extra_data.clone(),
        parent_beacon_block_root: Some(B256::ZERO),
        ..Default::default()
    };
    let body = BlockBody {
        transactions: txs.iter().map(|tx| tx.inner().clone()).collect(),
        ommers: Vec::new(),
        withdrawals: None,
    };
    let derived = RecoveredBlock::new_unhashed(
        Block { header, body },
        txs.iter().map(Recovered::signer).collect(),
    );

    let outcome = execute_derived_block(&evm_config, parent, &derived, vector_db(input, parent))
        .unwrap_or_else(|err| panic!("prover execution failed: {err}"));

    // Committed txs are a subsequence of the input list.
    let mut included = Vec::new();
    let mut next = 0;
    for committed in &outcome.committed_transactions {
        let index = (next..txs.len())
            .find(|&index| txs[index].tx_hash() == committed.tx_hash())
            .unwrap_or_else(|| {
                panic!("prover committed tx {} out of input order", committed.tx_hash())
            });
        included.push(index);
        next = index + 1;
    }
    (included, outcome.finalized_block_zk_gas)
}

/// Returns `block` with `tx` appended to its body and the tx root recomputed; every other header
/// field, the difficulty included, is unchanged.
fn with_extra_tx(
    block: &SealedBlock<Block>,
    tx: &Recovered<EthTransactionSigned>,
) -> SealedBlock<Block> {
    let mut block = block.clone().into_block();
    block.body.transactions.push(tx.inner().clone());
    block.header.transactions_root = proofs::calculate_transaction_root(&block.body.transactions);
    SealedBlock::seal_slow(block)
}

fn with_difficulty_plus_one(block: &SealedBlock<Block>) -> SealedBlock<Block> {
    let mut block = block.clone().into_block();
    block.header.difficulty += U256::from(1);
    SealedBlock::seal_slow(block)
}

/// EVM configuration of the vector chain: Taiko devnet with Shasta and Unzen from genesis.
fn vector_evm_config() -> TaikoEvmConfig {
    TaikoEvmConfig::new(Arc::new(unzen_chain_spec()))
}

/// A database-backed provider of the `alloc` pre-state, for the state roots.
fn vector_state(alloc: &BTreeMap<Address, AllocAccount>) -> StateProviderBox {
    let factory = create_test_provider_factory();
    let provider = factory.provider_rw().expect("open the pre-state database");
    let accounts = alloc.iter().map(|(address, account)| {
        let account = Account {
            nonce: account.nonce.to(),
            balance: account.balance,
            bytecode_hash: (!account.code.is_empty()).then(|| keccak256(&account.code)),
        };
        (*address, Some(account))
    });
    provider.insert_account_for_hashing(accounts).expect("hash the accounts");
    let storages = alloc.iter().map(|(address, account)| {
        let slots = account.storage.iter().filter(|(_, value)| !value.is_zero());
        (*address, slots.map(|(slot, value)| StorageEntry { key: (*slot).into(), value: *value }))
    });
    provider.insert_storage_for_hashing(storages).expect("hash the storage");
    provider.commit().expect("commit the pre-state");
    factory.latest().expect("pre-state provider")
}

/// The genesis parent of the vector block: number 0, timestamp 0, holding the vector alloc.
fn parent_header(input: &BlockInput, state: &StateProviderBox) -> SealedHeader {
    SealedHeader::seal_slow(Header {
        number: 0,
        timestamp: 0,
        gas_limit: input.env.gas_limit.to(),
        base_fee_per_gas: Some(input.env.base_fee.to()),
        state_root: state.state_root(HashedPostState::default()).expect("pre-state root"),
        ..Default::default()
    })
}

/// Block-building attributes of block 1, as the driver hands them to the payload builder.
fn next_block_attributes(env: &VectorEnv) -> TaikoNextBlockEnvAttributes {
    TaikoNextBlockEnvAttributes {
        timestamp: env.timestamp.to(),
        suggested_fee_recipient: env.coinbase,
        prev_randao: env.prev_randao,
        gas_limit: env.gas_limit.to(),
        extra_data: env.extra_data.clone(),
        base_fee_per_gas: env.base_fee.to(),
        // Taiko has no beacon chain: its blocks carry the zero root.
        parent_beacon_block_root: Some(B256::ZERO),
    }
}

/// In-memory pre-state holding every `alloc` account, with `BLOCKHASH(0)` resolving to the
/// parent hash.
fn vector_db(input: &BlockInput, parent: &SealedHeader) -> InMemoryDB {
    let mut db = alloc_db(&input.alloc);
    // Without this entry the empty backing database would return a placeholder hash.
    db.insert_block_hash(&U256::ZERO, &parent.hash());
    db
}

/// Block reader for consensus checks of block 1, which never look past the genesis parent.
#[derive(Debug)]
struct NoBlockReader;

impl TaikoBlockReader for NoBlockReader {
    fn block_timestamp_by_hash(&self, _hash: B256) -> Option<u64> {
        unreachable!("the parent of block 1 is genesis")
    }
}

/// What the builder did with one tx it was handed.
#[derive(Debug, PartialEq, Eq)]
enum TxOutcome {
    /// Committed; the finalized block zk gas right after the commit.
    Committed { block_zk_gas: u64 },
    /// Rejected as invalid and skipped, with the error.
    Skipped(String),
    /// Exceeded the block zk gas limit; building stops here.
    ZkGasLimit,
}

/// Block builder that records the outcome and the trace records of every tx it executes, in call
/// order.
struct RecordingBuilder<B> {
    inner: B,
    outcomes: Vec<TxOutcome>,
    /// The log the EVM's meter (and facts inspector, if any) reports to.
    log: TraceLog,
    tx_records: Vec<Vec<TraceRecord>>,
}

impl<B> RecordingBuilder<B> {
    const fn new(inner: B, log: TraceLog) -> Self {
        Self { inner, outcomes: Vec::new(), log, tx_records: Vec::new() }
    }
}

impl<'a, B> BlockBuilder for RecordingBuilder<B>
where
    B: BlockBuilder<Primitives = EthPrimitives, Executor = TaikoBlockExecutor<'a>>,
{
    type Primitives = EthPrimitives;
    type Executor = TaikoBlockExecutor<'a>;
    type EvmEnv = B::EvmEnv;
    fn evm_env(&self) -> &Self::EvmEnv {
        self.inner.evm_env()
    }

    fn apply_pre_execution_changes(&mut self) -> Result<(), BlockExecutionError> {
        let result = self.inner.apply_pre_execution_changes();
        // The system calls before the first tx are not part of any tx's trace.
        self.log.take();
        result
    }

    fn execute_transaction_with_commit_condition(
        &mut self,
        tx: impl ExecutorTx<Self::Executor>,
        f: impl FnOnce(&evm2::TxResult<TaikoEvmTypes>, evm2::TxStateChanges<'_>) -> CommitChanges,
    ) -> Result<Option<GasOutput>, BlockExecutionError> {
        let result = self.inner.execute_transaction_with_commit_condition(tx, f);
        self.outcomes.push(match &result {
            Ok(Some(_)) => TxOutcome::Committed {
                block_zk_gas: self.inner.executor().ctx.finalized_block_zk_gas(),
            },
            Ok(None) => TxOutcome::Skipped("not committed".to_owned()),
            Err(err) if is_zk_gas_limit_exceeded(err) => TxOutcome::ZkGasLimit,
            Err(err) => TxOutcome::Skipped(err.to_string()),
        });
        self.tx_records.push(self.log.take());
        result
    }

    fn execute_transaction_with_result_closure(
        &mut self,
        _tx: impl ExecutorTx<Self::Executor>,
        _f: impl FnOnce(&<Self::Executor as BlockExecutor>::TransactionResultWithState),
    ) -> Result<GasOutput, BlockExecutionError> {
        unreachable!("the vector runner does not use the result closure")
    }

    fn finish_with_state_root(
        self,
        state_provider: impl StateProvider,
        state_root: impl FnOnce(
            &BlockExecutionOutput<Receipt>,
        ) -> Result<Option<(B256, TrieUpdates)>, BlockExecutionError>,
    ) -> Result<BlockBuilderOutcome<Self::Primitives>, BlockExecutionError> {
        self.inner.finish_with_state_root(state_provider, state_root)
    }

    fn executor_mut(&mut self) -> &mut Self::Executor {
        self.inner.executor_mut()
    }

    fn executor(&self) -> &Self::Executor {
        self.inner.executor()
    }

    fn into_executor(self) -> Self::Executor {
        self.inner.into_executor()
    }
}

/// Compares block outputs field by field; the error names every field that differs.
fn compare_block(expected: &BlockExpected, actual: &BlockExpected) -> Result<(), String> {
    if expected == actual {
        return Ok(());
    }
    let (serde_json::Value::Object(want), serde_json::Value::Object(got)) = (
        serde_json::to_value(expected).expect("block expectations serialize"),
        serde_json::to_value(actual).expect("block expectations serialize"),
    ) else {
        unreachable!("block expectations serialize to JSON objects")
    };
    let differences: Vec<String> = want
        .iter()
        .filter(|(field, value)| got.get(*field) != Some(*value))
        .map(|(field, value)| format!("{field}: expected {value}, got {}", got[field]))
        .collect();
    Err(differences.join("; "))
}

/// Base fee of every block vector (25,000,000 wei, the Shasta initial base fee).
const VECTOR_BASE_FEE: u64 = 25_000_000;

const SIGNER_1: Address = address!("0x7E5F4552091A69125d5DfCb7b8C2659029395Bdf");

fn inline_env() -> VectorEnv {
    VectorEnv {
        chain_id: U64::from(VECTOR_CHAIN_ID),
        number: U64::from(1),
        timestamp: U64::from(12),
        base_fee: U64::from(VECTOR_BASE_FEE),
        coinbase: address!("0x0000000000000000000000000000000000c0ffee"),
        gas_limit: U64::from(50_000_000),
        prev_randao: B256::repeat_byte(0x2a),
        extra_data: Bytes::from_static(&[0x4b, 0, 0, 0, 0, 0, 1]),
    }
}

fn account(balance: U256, code: &[u8]) -> AllocAccount {
    AllocAccount {
        balance,
        nonce: U64::ZERO,
        code: Bytes::copy_from_slice(code),
        storage: BTreeMap::new(),
    }
}

fn anchor_tx() -> TxInput {
    TxInput {
        signer: Signer::GoldenTouch,
        nonce: U64::ZERO,
        to: Some(get_treasury_address(VECTOR_CHAIN_ID)),
        gas: U64::from(ANCHOR_V3_V4_GAS_LIMIT),
        max_fee: U128::from(VECTOR_BASE_FEE),
        max_priority_fee: U128::ZERO,
        value: U256::ZERO,
        data: Bytes::copy_from_slice(ANCHOR_V4_SELECTOR),
    }
}

/// A zero-tip tx from signer `key` with nonce 0.
fn user_tx(key: u32, to: Address, gas: u64, value: u64, data: &[u8]) -> TxInput {
    TxInput {
        signer: Signer::Key(key),
        nonce: U64::ZERO,
        to: Some(to),
        gas: U64::from(gas),
        max_fee: U128::from(VECTOR_BASE_FEE),
        max_priority_fee: U128::ZERO,
        value: U256::from(value),
        data: Bytes::copy_from_slice(data),
    }
}

/// Inline copy of the `smoke.block.transfer` vector input: the anchor plus a 1-wei transfer from
/// signer 1 to an empty account.
fn inline_transfer_input() -> BlockInput {
    let ether = U256::from(1_000_000_000_000_000_000_u64);
    BlockInput {
        env: inline_env(),
        alloc: BTreeMap::from([
            (get_treasury_address(VECTOR_CHAIN_ID), account(U256::ZERO, &[opcode::STOP])),
            (SIGNER_1, account(ether, &[])),
            (address!("0x0000000000000000000000000000000000c0ffee"), account(U256::from(1), &[])),
        ]),
        txs: vec![
            anchor_tx(),
            user_tx(1, address!("0x000000000000000000000000000000000000beef"), 21_000, 1, &[]),
        ],
    }
}

/// The anchor; tx 1 runs a contract that makes two STATICCALLs to the point evaluation
/// precompile (0x0a), each with 100,000 gas and empty input; tx 2 is a valid transfer (the
/// sentinel).
///
/// A failing precompile call consumes all the gas it was given, and the Unzen point evaluation
/// multiplier is 859, so each call costs about 85.9M zk gas and the second one exceeds the 100M
/// block limit.
fn inline_truncation_input() -> BlockInput {
    let ether = U256::from(1_000_000_000_000_000_000_u64);
    let target = address!("0x000000000000000000000000000000000000c0de");
    let point_evaluation_call = [
        opcode::PUSH1,
        0x00, // retLength
        opcode::PUSH1,
        0x00, // retOffset
        opcode::PUSH1,
        0x00, // argsLength
        opcode::PUSH1,
        0x00, // argsOffset
        opcode::PUSH1,
        0x0a, // point evaluation precompile
        opcode::PUSH3,
        0x01,
        0x86,
        0xa0, // 100,000 gas
        opcode::STATICCALL,
        opcode::POP,
    ];
    let code = [&point_evaluation_call[..], &point_evaluation_call[..], &[opcode::STOP]].concat();
    BlockInput {
        env: inline_env(),
        alloc: BTreeMap::from([
            (get_treasury_address(VECTOR_CHAIN_ID), account(U256::ZERO, &[opcode::STOP])),
            (SIGNER_1, account(ether, &[])),
            (signer_address(2), account(ether, &[])),
            (target, account(U256::ZERO, &code)),
        ]),
        txs: vec![
            anchor_tx(),
            user_tx(1, target, 300_000, 0, &[]),
            user_tx(2, address!("0x000000000000000000000000000000000000beef"), 21_000, 1, &[]),
        ],
    }
}

/// The event name of each trace line, with the status of `tx_end` lines.
fn trace_shape(trace: &str) -> Vec<String> {
    trace
        .lines()
        .map(|line| {
            let event: serde_json::Value = serde_json::from_str(line).expect("trace line is JSON");
            match event["e"].as_str().expect("trace line has an event name") {
                "tx_end" => format!("tx_end {}", event["status"].as_str().expect("tx_end status")),
                name => name.to_owned(),
            }
        })
        .collect()
}

#[test]
fn block_transfer_post_state_holds_only_the_tx_effects() {
    // The EIP-2935 and EIP-4788 pre-execution system calls target contracts the alloc lacks and
    // must leave no state behind. The anchor bumps the golden touch nonce and pays no fee; the
    // transfer's base fee is split between the coinbase (`extra_data[0]` = 75%) and the treasury.
    let input = inline_transfer_input();
    let treasury = get_treasury_address(VECTOR_CHAIN_ID);
    let coinbase = input.env.coinbase;
    let fee = U256::from(21_000 * VECTOR_BASE_FEE);
    let coinbase_share = fee * U256::from(75) / U256::from(100);

    let mut post = input.alloc.clone();
    post.get_mut(&treasury).expect("treasury in alloc").balance += fee - coinbase_share;
    post.get_mut(&coinbase).expect("coinbase in alloc").balance += coinbase_share;
    let sender = post.get_mut(&SIGNER_1).expect("signer 1 in alloc");
    sender.balance -= fee + U256::from(1);
    sender.nonce = U64::from(1);
    post.insert(
        address!("0x000000000000000000000000000000000000beef"),
        account(U256::from(1), &[]),
    );
    let mut golden_touch = account(U256::ZERO, &[]);
    golden_touch.nonce = U64::from(1);
    post.insert(Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS), golden_touch);

    assert_eq!(
        run_block_traced(&input).0.state_root,
        vector_state(&post).state_root(HashedPostState::default()).expect("post-state root")
    );
}

#[test]
fn block_vectors_match_expected() {
    for_each_vector::<BlockVector>("block", |dir, path, vector, write| {
        let (actual, trace) = run_block_traced(&vector.input);
        check_expected(path, vector.expected.as_ref(), &actual, write, compare_block)?;
        sync_trace_file(dir, &vector.id, &trace, write)
    });
}

#[test]
fn block_trace_of_transfer_charges_only_the_intrinsic() {
    // The anchor runs its STOP stub; the transfer runs no code.
    let (expected, trace) = run_block_traced(&inline_transfer_input());
    assert_eq!(
        expected.cumulative_zk_gas,
        [U64::from(TX_INTRINSIC_ZK_GAS), U64::from(2 * TX_INTRINSIC_ZK_GAS)]
    );
    assert_eq!(
        trace_shape(&trace),
        ["intrinsic", "step", "tx_end committed", "intrinsic", "tx_end committed"]
    );
    let lines: Vec<&str> = trace.lines().collect();
    assert_eq!(lines[0], r#"{"e":"intrinsic","zk":"0x3b538","ok":true}"#);
    assert!(lines[1].starts_with(r#"{"e":"step","d":1,"pc":0,"op":0,"#), "{}", lines[1]);
    assert_eq!(lines[2], r#"{"e":"tx_end","index":0,"status":"committed","tx_zk":"0x3b538"}"#);
    assert_eq!(lines[4], r#"{"e":"tx_end","index":1,"status":"committed","tx_zk":"0x3b538"}"#);
}

#[test]
fn block_trace_ends_at_the_aborted_tx() {
    let (expected, trace) = run_block_traced(&inline_truncation_input());
    assert_eq!(expected.truncated_at, Some(1));
    let shape = trace_shape(&trace);
    assert_eq!(&shape[..3], ["intrinsic", "step", "tx_end committed"]);
    // The second point evaluation call exceeds the limit; the sentinel tx never runs.
    assert_eq!(shape.iter().filter(|kind| *kind == "precompile").count(), 2);
    let lines: Vec<&str> = trace.lines().collect();
    let rejected = lines[lines.len() - 2];
    assert!(
        rejected.starts_with(
            r#"{"e":"precompile","addr":"0x000000000000000000000000000000000000000a","#
        )
    );
    assert!(rejected.ends_with(r#""ok":false}"#), "{rejected}");
    assert_eq!(
        lines[lines.len() - 1],
        r#"{"e":"tx_end","index":1,"status":"aborted","tx_zk":null}"#
    );
}
