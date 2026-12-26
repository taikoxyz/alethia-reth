//! Runner for the shared Unzen zk gas harness vectors.
//!
//! The vectors live in taiko-mono's `testdata/zk_gas_vectors`, found through
//! `ZK_GAS_VECTORS_DIR`. alethia-reth is the reference client: with `ZK_GAS_VECTORS_WRITE=1`
//! this runner writes each harness vector's `expected` values and its zk gas trace
//! (`traces/<id>.jsonl`), otherwise it asserts them. Every vector runs on both the plain
//! (production) and the inspector metered path, which must agree. The trace takes its charges from
//! the plain path and each step's initial state from the inspector path. The opcode table check
//! reads the same checkout's `packages/formal/zk-gas/ZkGasModel/Tables.lean`.

use std::{
    any::Any,
    collections::BTreeMap,
    ffi::OsString,
    fmt, fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U64, U256, address};
use evm2::{
    AccountInfo, Inspector, NoopInspector, Version,
    bytecode::Bytecode,
    env::BlockEnvExt,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    evm::InMemoryDB,
    interpreter::{Host, Interpreter, op as opcode, opcode::OpCode},
    registry::HandlerError,
};
use reth_evm_ethereum::EthEvmEnv;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    evm::{TaikoEvm, TaikoEvmTypes},
    factory::TaikoEvmFactory,
    spec::TaikoSpecId,
};

use super::{
    adapter::ZK_GAS_LIMIT_ERR,
    meter::ZkGasMeter,
    schedule::ZkGasSchedule,
    trace::{
        TraceFactsInspector, TraceLog, TraceRecord, ZkGasTraceEvent, harness_lines, render,
        sync_trace_file,
    },
    unzen::{BLOCK_ZK_GAS_LIMIT, UNZEN_ZK_GAS_SCHEDULE},
};

/// Chain id of the harness environment.
const HARNESS_CHAIN_ID: u64 = 167_001;

/// Intrinsic gas of a call with empty calldata: the harness tx gas limit is `frame_gas` plus this,
/// so the top frame starts with exactly `frame_gas`.
const EMPTY_CALL_INTRINSIC_GAS: u64 = 21_000;

/// One harness-layer vector file. Metadata fields (`cells`, `description`, ...) are checked by
/// `check.py` and ignored here.
#[derive(Debug, Deserialize)]
struct HarnessVector {
    /// Vector id, equal to the file name without `.json`.
    id: String,
    /// The single call frame to run.
    input: HarnessInput,
    /// Expected outputs; absent until reth's write mode generates them.
    expected: Option<HarnessExpected>,
}

/// One tx from `caller` to `to` with empty calldata, value 0, gas price 0 and base fee 0.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct HarnessInput {
    /// Pre-state accounts.
    alloc: BTreeMap<Address, AllocAccount>,
    /// Tx sender; its nonce comes from `alloc` (0 when absent).
    caller: Address,
    /// Called account.
    to: Address,
    /// Gas available to the top frame.
    frame_gas: U64,
    /// Block zk gas limit of the schedule; the intrinsic zk gas is not charged against it.
    zk_block_limit: U64,
    /// Block number.
    number: U256,
    /// Block timestamp.
    timestamp: U256,
    /// Block beneficiary (warm from the start of the tx).
    coinbase: Address,
}

/// Pre-state of one account. Only `balance` is required.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct AllocAccount {
    /// Balance in wei.
    balance: U256,
    /// Account nonce.
    #[serde(default)]
    nonce: U64,
    /// Runtime bytecode; empty for an account without code.
    #[serde(default)]
    code: Bytes,
    /// Storage slot to value.
    #[serde(default)]
    storage: BTreeMap<U256, U256>,
}

/// Expected outputs of a harness vector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HarnessExpected {
    /// Zk gas charged by the frame, excluding the per-tx intrinsic; `None` for `zk_limit`.
    frame_zk_gas: Option<U256>,
    /// How the frame ended.
    status: HarnessStatus,
}

/// How a harness frame ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum HarnessStatus {
    /// The tx succeeded.
    Success,
    /// The tx reverted.
    Revert,
    /// The tx halted exceptionally.
    Halt,
    /// Metering exceeded the block zk gas limit and the tx aborted.
    ZkLimit,
}

impl HarnessStatus {
    /// The status as a vector file and a trace's `frame_end` spell it.
    const fn name(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Revert => "revert",
            Self::Halt => "halt",
            Self::ZkLimit => "zk_limit",
        }
    }
}

/// What the corpus test does, from `ZK_GAS_VECTORS_WRITE`, `CI`, `ZK_GAS_VECTORS_DIR` and
/// `ZK_GAS_VECTORS_REQUIRED`.
#[derive(Debug, PartialEq, Eq)]
enum CorpusMode {
    /// No corpus configured.
    Skip,
    /// Compare every vector with its expected values.
    Assert(PathBuf),
    /// Write every vector's expected values.
    Write(PathBuf),
}

/// Decides the corpus test mode. Write mode (`ZK_GAS_VECTORS_WRITE=1`) is refused when `CI` is
/// set, and requires `ZK_GAS_VECTORS_DIR`; without write mode an unset directory skips, unless
/// `ZK_GAS_VECTORS_REQUIRED=1` makes it an error.
fn corpus_mode(
    write: Option<OsString>,
    ci: Option<OsString>,
    dir: Option<OsString>,
    required: Option<OsString>,
) -> Result<CorpusMode, String> {
    let write = write.is_some_and(|value| value == "1");
    if write && ci.is_some() {
        return Err("ZK_GAS_VECTORS_WRITE=1 is refused because CI is set: expected values are \
                    generated locally, never in CI"
            .to_owned());
    }
    let required = required.is_some_and(|value| value == "1");
    match (dir, write) {
        (None, false) if required => {
            Err("ZK_GAS_VECTORS_REQUIRED=1 needs ZK_GAS_VECTORS_DIR, the absolute path of the \
                 vector corpus"
                .to_owned())
        }
        (None, false) => Ok(CorpusMode::Skip),
        (None, true) => Err("ZK_GAS_VECTORS_WRITE=1 needs ZK_GAS_VECTORS_DIR, the absolute path \
                             of the vector corpus"
            .to_owned()),
        (Some(dir), false) => Ok(CorpusMode::Assert(dir.into())),
        (Some(dir), true) => Ok(CorpusMode::Write(dir.into())),
    }
}

/// Tests share the same opt-in and fail-closed CI settings.
fn harness_corpus() -> Option<(PathBuf, bool)> {
    match corpus_mode(
        std::env::var_os("ZK_GAS_VECTORS_WRITE"),
        std::env::var_os("CI"),
        std::env::var_os("ZK_GAS_VECTORS_DIR"),
        std::env::var_os("ZK_GAS_VECTORS_REQUIRED"),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    {
        CorpusMode::Skip => None,
        CorpusMode::Assert(dir) => Some((dir, false)),
        CorpusMode::Write(dir) => Some((dir, true)),
    }
}

/// Loads every vector of `layer` from `<dir>/cases/*.json`, sorted by path.
///
/// Fails when a file cannot be read or parsed, or when no vector of `layer` exists.
fn load_vectors<T: DeserializeOwned>(dir: &Path, layer: &str) -> Result<Vec<(PathBuf, T)>, String> {
    let cases = dir.join("cases");
    let list_error = |err: std::io::Error| format!("{}: {err}", cases.display());
    let mut paths = Vec::new();
    for entry in fs::read_dir(&cases).map_err(list_error)? {
        let path = entry.map_err(list_error)?.path();
        if path.extension().is_some_and(|ext| ext == "json") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut vectors = Vec::new();
    for path in paths {
        let text = fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()))?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
        let Some(file_layer) = value.get("layer").and_then(serde_json::Value::as_str) else {
            return Err(format!("{}: missing string field `layer`", path.display()));
        };
        if file_layer != layer {
            continue;
        }
        let vector =
            serde_json::from_str(&text).map_err(|err| format!("{}: {err}", path.display()))?;
        vectors.push((path, vector));
    }
    if vectors.is_empty() {
        return Err(format!("no {layer} vectors in {}", cases.display()));
    }
    Ok(vectors)
}

/// Runs `input` on the plain and the inspector metered path and returns their common result.
///
/// Panics with "reth plain/inspector divergence" when the two paths disagree, and when the tx
/// fails validation (a malformed vector).
fn run_harness(input: &HarnessInput) -> HarnessExpected {
    let schedule = harness_schedule(input);
    let plain = run_metered_path(input, schedule, false, NoopInspector::default(), None);
    let inspected = run_metered_path(input, schedule, true, NoopInspector::default(), None);
    if plain != inspected {
        panic!(
            "reth plain/inspector divergence: plain {}, inspector {}",
            to_json(&plain),
            to_json(&inspected)
        );
    }
    plain
}

/// The Unzen schedule with the vector's block zk gas limit.
fn harness_schedule(input: &HarnessInput) -> &'static ZkGasSchedule {
    Box::leak(Box::new(ZkGasSchedule {
        block_limit: input.zk_block_limit.to(),
        ..UNZEN_ZK_GAS_SCHEDULE
    }))
}

/// Runs `input` with tracing and returns its expected values and its trace file text.
///
/// The plain path reports its charges and the inspector path, with [`TraceFactsInspector`] as
/// the inner inspector, reports its charges and the state each step starts from. Panics with
/// "reth plain/inspector trace divergence" when the two paths charge differently, and with "reth
/// trace side effect" when a traced run's result differs from the untraced [`run_harness`].
fn trace_harness(input: &HarnessInput) -> (HarnessExpected, String) {
    let untraced = run_harness(input);
    let schedule = harness_schedule(input);
    let plain_log = TraceLog::default();
    let plain =
        run_metered_path(input, schedule, false, NoopInspector::default(), Some(&plain_log));
    let replay_log = TraceLog::default();
    let inspected = run_metered_path(
        input,
        schedule,
        true,
        TraceFactsInspector::new(replay_log.clone()),
        Some(&replay_log),
    );
    if plain != untraced || inspected != untraced {
        panic!(
            "reth trace side effect: untraced {}, traced plain {}, traced inspector {}",
            to_json(&untraced),
            to_json(&plain),
            to_json(&inspected)
        );
    }
    let lines = harness_lines(
        &plain_log.take(),
        &replay_log.take(),
        untraced.status.name(),
        untraced.frame_zk_gas,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    (untraced, render(&lines))
}

/// Runs the production meter with or without the caller's inspector. When supplied, `trace`
/// receives every event from the active meter.
fn run_metered_path<I>(
    input: &HarnessInput,
    schedule: &'static ZkGasSchedule,
    inspect: bool,
    inner: I,
    trace: Option<&TraceLog>,
) -> HarnessExpected
where
    I: Inspector<TaikoEvmTypes> + 'static,
{
    let path = if inspect { "inspector" } else { "plain" };
    let mut evm = harness_evm(input, schedule, inspect, inner);
    if let Some(log) = trace {
        evm.meter_mut()
            .unwrap_or_else(|| panic!("{path} path installed no zk gas meter"))
            .set_trace_sink(Some(Box::new(log.clone())));
    }
    let outcome = evm.call_tx(&harness_tx(input));
    let status = match outcome {
        Ok(result) if result.is_success() => HarnessStatus::Success,
        Ok(result) if result.is_revert() => HarnessStatus::Revert,
        Ok(_) => HarnessStatus::Halt,
        Err(HandlerError::Fatal(message)) if message.to_string() == ZK_GAS_LIMIT_ERR => {
            return HarnessExpected { frame_zk_gas: None, status: HarnessStatus::ZkLimit };
        }
        Err(err) => panic!("harness tx failed on the {path} path: {err}"),
    };
    let meter = evm.meter().unwrap_or_else(|| panic!("{path} path installed no zk gas meter"));
    HarnessExpected { frame_zk_gas: Some(U256::from(meter.tx_zk_gas_used())), status }
}

/// Builds the EVM for one path, wired like [`TaikoEvmFactory`] but with `schedule` (whose block
/// limit comes from the vector) in place of the fork's static schedule. `inner` is the inner
/// inspector of the inspector path; the plain path never calls it.
fn harness_evm<I: Inspector<TaikoEvmTypes> + 'static>(
    input: &HarnessInput,
    schedule: &'static ZkGasSchedule,
    inspect: bool,
    inner: I,
) -> TaikoEvm<'static> {
    let env = harness_env(input);
    let db = harness_db(&input.alloc);
    let mut evm = if inspect {
        TaikoEvmFactory.create_evm_with_inspector(db, env, inner)
    } else {
        TaikoEvmFactory.create_evm(db, env)
    };
    *evm.meter_mut().expect("Unzen installs a meter") = ZkGasMeter::new(schedule);
    evm
}

/// Raises the gas caps so depth-limit vectors can reach frame 1024.
fn harness_env(input: &HarnessInput) -> EthEvmEnv<TaikoEvmTypes> {
    let spec = TaikoSpecId::UNZEN;
    let mut version = Version::new(spec.into());
    version.chain_id = HARNESS_CHAIN_ID;
    version.tx_gas_limit_cap = u64::MAX;
    let block = BlockEnvExt {
        number: input.number,
        beneficiary: input.coinbase,
        timestamp: input.timestamp,
        gas_limit: U256::from(u64::MAX),
        basefee: U256::ZERO,
        ..Default::default()
    };
    EthEvmEnv { spec, version, block }
}

/// In-memory pre-state holding every `alloc` account.
fn harness_db(alloc: &BTreeMap<Address, AllocAccount>) -> InMemoryDB {
    let mut db = InMemoryDB::default();
    for (address, account) in alloc {
        let mut info = AccountInfo {
            balance: account.balance,
            nonce: account.nonce.to(),
            ..Default::default()
        };
        if !account.code.is_empty() {
            let bytecode = Bytecode::new_raw_checked(account.code.clone())
                .unwrap_or_else(|err| panic!("invalid code at {address}: {err:?}"));
            info.code_hash = bytecode.hash_slow();
            info.code = Some(bytecode);
        }
        db.insert_account_info(address, info);
        for (slot, value) in &account.storage {
            db.insert_account_storage(address, slot, value);
        }
    }
    db
}

/// The harness tx: `caller` calls `to` with empty calldata, value 0 and gas price 0.
fn harness_tx(input: &HarnessInput) -> RecoveredTxEnvelope {
    let frame_gas: u64 = input.frame_gas.to();
    let gas_limit = frame_gas
        .checked_add(EMPTY_CALL_INTRINSIC_GAS)
        .unwrap_or_else(|| panic!("frame_gas {frame_gas} leaves no room for the intrinsic gas"));
    let nonce = input.alloc.get(&input.caller).map_or(0, |account| account.nonce.to());
    Recovered::new_unchecked(
        TxEnvelope::Legacy(TxLegacy {
            chain_id: Some(HARNESS_CHAIN_ID),
            to: TxKind::Call(input.to),
            nonce,
            gas_limit,
            ..Default::default()
        }),
        input.caller,
    )
}

/// Compares harness outputs. For `zk_limit` only the status is compared, because clients record
/// the partial zk gas of an aborted tx differently by design.
fn compare_harness(expected: &HarnessExpected, actual: &HarnessExpected) -> Result<(), String> {
    let matches = expected.status == actual.status &&
        (expected.status == HarnessStatus::ZkLimit ||
            expected.frame_zk_gas == actual.frame_zk_gas);
    if matches {
        Ok(())
    } else {
        Err(format!("expected {}, got {}", to_json(expected), to_json(actual)))
    }
}

/// Renders harness outputs as they appear in a vector file.
fn to_json(expected: &HarnessExpected) -> String {
    serde_json::to_string(expected).expect("harness expectations serialize")
}

/// Replaces the top-level `expected` value in place, appending it when absent.
/// The dev-dependency's `preserve_order` feature retains every other key's position.
fn write_expected(path: &Path, expected: &impl Serialize) -> Result<(), String> {
    let error = |err: &dyn fmt::Display| format!("{}: {err}", path.display());
    let text = fs::read_to_string(path).map_err(|err| error(&err))?;
    let mut vector: serde_json::Value = serde_json::from_str(&text).map_err(|err| error(&err))?;
    let entries = vector.as_object_mut().ok_or_else(|| error(&"top level is not a JSON object"))?;
    let expected = serde_json::to_value(expected).map_err(|err| error(&err))?;
    entries.insert("expected".to_owned(), expected);
    let mut out = serde_json::to_string_pretty(&vector).map_err(|err| error(&err))?;
    out.push('\n');
    fs::write(path, out).map_err(|err| error(&err))
}

/// Extracts the message of a caught panic.
fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|message| (*message).to_owned()))
        .unwrap_or_else(|| "panic with a non-string payload".to_owned())
}

/// Inline copy of the `smoke.harness.add` vector input: `PUSH1 1, PUSH1 2, ADD, STOP`.
fn inline_add_input() -> HarnessInput {
    let target = address!("0x000000000000000000000000000000000000c0de");
    let code = [opcode::PUSH1, 0x01, opcode::PUSH1, 0x02, opcode::ADD, opcode::STOP];
    HarnessInput {
        alloc: BTreeMap::from([(
            target,
            AllocAccount {
                balance: U256::ZERO,
                nonce: U64::ZERO,
                code: Bytes::copy_from_slice(&code),
                storage: BTreeMap::new(),
            },
        )]),
        caller: address!("0x000000000000000000000000000000000000ca11"),
        to: target,
        frame_gas: U64::from(100_000),
        zk_block_limit: U64::from(BLOCK_ZK_GAS_LIMIT),
        number: U256::from(1),
        timestamp: U256::from(12),
        coinbase: address!("0x0000000000000000000000000000000000c0ffee"),
    }
}

/// `PUSH1 0, SLOAD, POP, PUSH1 0, SLOAD, STOP` at a contract whose slot 0 holds 7: a cold, then
/// a warm load of the same slot.
fn inline_sload_twice_input() -> HarnessInput {
    let mut input = inline_add_input();
    let code = [
        opcode::PUSH1,
        0x00,
        opcode::SLOAD,
        opcode::POP,
        opcode::PUSH1,
        0x00,
        opcode::SLOAD,
        opcode::STOP,
    ];
    let target = input.alloc.get_mut(&input.to).expect("target in alloc");
    target.code = Bytes::copy_from_slice(&code);
    target.storage = BTreeMap::from([(U256::ZERO, U256::from(7))]);
    input
}

/// The trace of the inline ADD vector (`smoke.harness.add`): `PUSH1 1, PUSH1 2, ADD, STOP`.
const ADD_TRACE: &str = concat!(
    r#"{"e":"step","d":1,"pc":0,"op":96,"gas":"0x186a0","static":false,"sl":0,"stack":[],"mem":"0x0","facts":{},"gas_after":"0x1869d","spawn":false,"zk":"0x1b","ok":true,"charged":true}"#,
    "\n",
    r#"{"e":"step","d":1,"pc":2,"op":96,"gas":"0x1869d","static":false,"sl":1,"stack":[],"mem":"0x0","facts":{},"gas_after":"0x1869a","spawn":false,"zk":"0x1b","ok":true,"charged":true}"#,
    "\n",
    r#"{"e":"step","d":1,"pc":4,"op":1,"gas":"0x1869a","static":false,"sl":2,"stack":["0x2","0x1"],"mem":"0x0","facts":{},"gas_after":"0x18697","spawn":false,"zk":"0x39","ok":true,"charged":true}"#,
    "\n",
    r#"{"e":"step","d":1,"pc":5,"op":0,"gas":"0x18697","static":false,"sl":1,"stack":[],"mem":"0x0","facts":{},"gas_after":"0x18697","spawn":false,"zk":"0x0","ok":true,"charged":true}"#,
    "\n",
    r#"{"e":"frame_end","status":"success","frame_zk":"0x6f"}"#,
    "\n",
);

/// The charge events of `records`, without the facts.
fn charge_events(records: Vec<TraceRecord>) -> Vec<ZkGasTraceEvent> {
    records
        .into_iter()
        .filter_map(|record| match record {
            TraceRecord::Event(event) => Some(event),
            TraceRecord::Pre(_) => None,
        })
        .collect()
}

/// A deliberately wrong facts reader: it loads every SLOAD slot through the journal before the
/// step runs, which warms it.
struct SlotWarmingInspector;

impl Inspector<TaikoEvmTypes> for SlotWarmingInspector {
    fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        if interp.opcode() == opcode::SLOAD {
            let key = interp.stack().peek(0).expect("SLOAD has its key");
            let target = interp.message().destination;
            interp.host().state_mut().storage_slot(&target, key).expect("in-memory slot").warm();
        }
    }
}

/// Creates an empty directory under the system temp dir, unique to this test run.
fn scratch_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after epoch").as_nanos();
    let dir = std::env::temp_dir()
        .join(format!("alethia-zk-gas-vectors-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn harness_compare_rejects_mutated_expectations() {
    let actual = run_harness(&inline_add_input());
    assert_eq!(actual.status, HarnessStatus::Success);

    let mut mutated = actual.clone();
    mutated.frame_zk_gas = mutated.frame_zk_gas.map(|gas| gas + U256::from(1));
    assert!(compare_harness(&mutated, &actual).is_err(), "a changed frame_zk_gas must fail");

    let mut mutated = actual.clone();
    mutated.status = HarnessStatus::Revert;
    assert!(compare_harness(&mutated, &actual).is_err(), "a changed status must fail");

    assert!(compare_harness(&actual, &actual).is_ok());

    // For `zk_limit` only the status is compared.
    let limit = HarnessExpected { frame_zk_gas: None, status: HarnessStatus::ZkLimit };
    let limit_with_gas = HarnessExpected { frame_zk_gas: Some(U256::from(1)), ..limit.clone() };
    assert!(compare_harness(&limit, &limit_with_gas).is_ok());
    assert!(compare_harness(&limit, &actual).is_err(), "zk_limit must not match success");
}

#[test]
fn harness_add_charges_static_gas_times_multiplier() {
    // PUSH1, PUSH1, ADD, STOP: 3 x m(PUSH1) + 3 x m(PUSH1) + 3 x m(ADD) + 0 x m(STOP).
    let schedule = &UNZEN_ZK_GAS_SCHEDULE;
    let multiplier = |op: u8| u64::from(schedule.opcode_multipliers[usize::from(op)]);
    let want = 3 * multiplier(opcode::PUSH1) * 2 + 3 * multiplier(opcode::ADD);

    assert_eq!(run_harness(&inline_add_input()).frame_zk_gas, Some(U256::from(want)));
}

#[test]
fn harness_evm_meters_like_the_factory_at_the_unzen_block_limit() {
    // At the Unzen limit a replacement meter must agree with the factory's default meter.
    let input = inline_add_input();
    let want = run_harness(&input).frame_zk_gas;

    let mut plain = TaikoEvmFactory.create_evm(harness_db(&input.alloc), harness_env(&input));
    let _ = plain.call_tx(&harness_tx(&input)).expect("factory plain path executes");
    let plain_zk_gas = plain.meter().expect("Unzen installs a meter").tx_zk_gas_used();

    let mut inspected = TaikoEvmFactory.create_evm_with_inspector(
        harness_db(&input.alloc),
        harness_env(&input),
        NoopInspector::default(),
    );
    let _ = inspected.call_tx(&harness_tx(&input)).expect("factory inspector path executes");
    let inspected_zk_gas = inspected.meter().expect("Unzen installs a meter").tx_zk_gas_used();

    assert_eq!(want, Some(U256::from(plain_zk_gas)));
    assert_eq!(want, Some(U256::from(inspected_zk_gas)));
}

#[test]
fn harness_input_defaults_missing_account_fields() {
    let input: HarnessInput = serde_json::from_str(
        r#"{
            "alloc": {
                "0x000000000000000000000000000000000000c0de": { "balance": "0x1" },
                "0x000000000000000000000000000000000000beef": {
                    "balance": "0x0",
                    "nonce": "0x2",
                    "code": "0x00",
                    "storage": { "0x0": "0x2a", "0x10": "0x1" }
                }
            },
            "caller": "0x000000000000000000000000000000000000ca11",
            "to": "0x000000000000000000000000000000000000c0de",
            "frame_gas": "0x186a0",
            "zk_block_limit": "0x5f5e100",
            "number": "0x1",
            "timestamp": "0xc",
            "coinbase": "0x0000000000000000000000000000000000c0ffee"
        }"#,
    )
    .expect("harness input parses");

    let bare = &input.alloc[&address!("0x000000000000000000000000000000000000c0de")];
    assert_eq!(bare.balance, U256::from(1));
    assert_eq!(bare.nonce, U64::ZERO);
    assert!(bare.code.is_empty());
    assert!(bare.storage.is_empty());

    let full = &input.alloc[&address!("0x000000000000000000000000000000000000beef")];
    assert_eq!(full.nonce, U64::from(2));
    assert_eq!(full.code, Bytes::from_static(&[opcode::STOP]));
    assert_eq!(
        full.storage,
        BTreeMap::from([(U256::ZERO, U256::from(42)), (U256::from(16), U256::from(1))])
    );
}

#[test]
fn load_vectors_fails_when_no_vectors_of_layer() {
    let dir = scratch_dir("load");
    let cases = dir.join("cases");
    fs::create_dir(&cases).expect("create cases dir");

    assert!(load_vectors::<HarnessVector>(&dir, "harness").is_err(), "an empty corpus must fail");

    fs::write(cases.join("only.block.json"), r#"{ "layer": "block" }"#).expect("write vector");
    assert!(
        load_vectors::<HarnessVector>(&dir, "harness").is_err(),
        "a corpus without harness vectors must fail"
    );

    fs::write(
        cases.join("one.harness.json"),
        r#"{
            "layer": "harness",
            "id": "one.harness",
            "input": {
                "alloc": {},
                "caller": "0x000000000000000000000000000000000000ca11",
                "to": "0x000000000000000000000000000000000000c0de",
                "frame_gas": "0x0",
                "zk_block_limit": "0x0",
                "number": "0x1",
                "timestamp": "0xc",
                "coinbase": "0x0000000000000000000000000000000000c0ffee"
            }
        }"#,
    )
    .expect("write vector");
    let vectors = load_vectors::<HarnessVector>(&dir, "harness").expect("one harness vector");
    assert_eq!(vectors.len(), 1);
    assert_eq!(vectors[0].0, cases.join("one.harness.json"));
    assert_eq!(vectors[0].1.id, "one.harness");
    assert!(vectors[0].1.expected.is_none());

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn write_expected_replaces_only_the_expected_key() {
    let dir = scratch_dir("write");
    let path = dir.join("vector.json");
    let new_expected = serde_json::json!({ "frame_zk_gas": "0x6f", "status": "success" });

    // An existing `expected` is replaced in place; every other key keeps its value and order.
    fs::write(
        &path,
        r#"{"schema_version": 1, "id": "v", "input": {"zeta": [1, 2], "alpha": "0x1"}, "expected": {"status": "halt"}, "cells": ["c"]}"#,
    )
    .expect("write vector");
    write_expected(&path, &new_expected).expect("write expected");
    assert_eq!(
        fs::read_to_string(&path).expect("read vector"),
        r#"{
  "schema_version": 1,
  "id": "v",
  "input": {
    "zeta": [
      1,
      2
    ],
    "alpha": "0x1"
  },
  "expected": {
    "frame_zk_gas": "0x6f",
    "status": "success"
  },
  "cells": [
    "c"
  ]
}
"#
    );

    // A vector without `expected` gets it appended as the last key.
    fs::write(&path, r#"{"id": "v", "layer": "harness"}"#).expect("write vector");
    write_expected(&path, &new_expected).expect("write expected");
    assert_eq!(
        fs::read_to_string(&path).expect("read vector"),
        r#"{
  "id": "v",
  "layer": "harness",
  "expected": {
    "frame_zk_gas": "0x6f",
    "status": "success"
  }
}
"#
    );

    fs::remove_dir_all(&dir).ok();
}

#[test]
fn corpus_mode_refuses_write_in_ci_and_without_a_dir() {
    let os = |value: &str| Some(OsString::from(value));
    let dir = PathBuf::from("/vectors");

    assert_eq!(corpus_mode(None, None, None, None), Ok(CorpusMode::Skip));
    assert_eq!(corpus_mode(None, None, None, os("0")), Ok(CorpusMode::Skip));
    assert_eq!(
        corpus_mode(None, os("true"), os("/vectors"), None),
        Ok(CorpusMode::Assert(dir.clone()))
    );
    assert_eq!(
        corpus_mode(os("0"), None, os("/vectors"), os("1")),
        Ok(CorpusMode::Assert(dir.clone()))
    );
    assert_eq!(corpus_mode(os("1"), None, os("/vectors"), None), Ok(CorpusMode::Write(dir)));
    assert!(
        corpus_mode(os("1"), os("true"), os("/vectors"), None).is_err(),
        "CI refuses write mode"
    );
    assert!(corpus_mode(os("1"), None, None, None).is_err(), "write mode needs ZK_GAS_VECTORS_DIR");
    assert!(
        corpus_mode(None, os("true"), None, os("1")).is_err(),
        "ZK_GAS_VECTORS_REQUIRED=1 needs ZK_GAS_VECTORS_DIR"
    );
}

/// Expand a generated Lean opcode list using the model's zero default for undefined bytes.
fn lean_opcode_table(source: &str, name: &str) -> [u16; 256] {
    let header = format!("def {name} : List (Nat × Nat) := [\n");
    let (_, body) = source.split_once(&header).unwrap_or_else(|| panic!("missing {name}"));
    let (rows, _) = body.split_once("\n]").expect("unterminated Lean table");
    let mut table = [None; 256];
    for row in rows.lines() {
        let row = row.trim_start().strip_prefix("(0x").expect("expected hex opcode");
        let (opcode, value) = row.split_once(", ").expect("expected opcode and value");
        let opcode = u8::from_str_radix(opcode, 16).expect("opcode byte");
        let value = value.split_once(')').expect("expected end of pair").0.parse().unwrap();
        assert!(table[usize::from(opcode)].replace(value).is_none(), "duplicate {opcode:#04x}");
    }
    table.map(Option::unwrap_or_default)
}

#[test]
fn unzen_execution_tables_match_lean() {
    let Some((dir, _)) = harness_corpus() else { return };
    let path = dir.join("../../packages/formal/zk-gas/ZkGasModel/Tables.lean");
    let source =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let gas = lean_opcode_table(&source, "staticGasEntries");
    let inputs = lean_opcode_table(&source, "inputsEntries");

    // Check the effective EVM tables after fork selection and instruction overrides.
    let evm = TaikoEvmFactory.create_evm(InMemoryDB::default(), harness_env(&inline_add_input()));
    assert_eq!(evm.config_spec_id(), TaikoSpecId::UNZEN);
    assert_eq!(evm.execution_config().base_spec_id(), evm2::SpecId::OSAKA);
    assert!(std::ptr::eq(evm.meter().expect("Unzen meter").schedule(), &UNZEN_ZK_GAS_SCHEDULE));
    let config = evm.execution_config().opcode_config();
    for op in 0..=u8::MAX {
        assert_eq!(config.static_gas(op), gas[usize::from(op)], "static gas at {op:#04x}");
        let actual = OpCode::new(op).map_or(0, |op| u16::from(op.inputs()));
        assert_eq!(actual, inputs[usize::from(op)], "inputs at {op:#04x}");
    }
}

#[test]
fn harness_vectors_match_expected() {
    let Some((dir, write)) = harness_corpus() else { return };

    let vectors =
        load_vectors::<HarnessVector>(&dir, "harness").unwrap_or_else(|err| panic!("{err}"));
    let mut failures = Vec::new();
    for (path, vector) in &vectors {
        let actual = match catch_unwind(AssertUnwindSafe(|| run_harness(&vector.input))) {
            Ok(actual) => actual,
            Err(payload) => {
                failures.push(format!("{}: {}", vector.id, panic_message(payload.as_ref())));
                continue;
            }
        };
        if write {
            let value = serde_json::to_value(&actual).expect("harness expectations serialize");
            match write_expected(path, &value) {
                Ok(()) => eprintln!("wrote {}: {value}", vector.id),
                Err(err) => failures.push(format!("{}: {err}", vector.id)),
            }
            continue;
        }
        match &vector.expected {
            Some(expected) => {
                if let Err(err) = compare_harness(expected, &actual) {
                    failures.push(format!("{}: {err}", vector.id));
                }
            }
            None => failures.push(format!(
                "{}: no expected values; generate them with ZK_GAS_VECTORS_WRITE=1",
                vector.id
            )),
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} harness vectors failed:\n{}",
        failures.len(),
        vectors.len(),
        failures.join("\n")
    );
}

#[test]
fn trace_events_match_between_plain_and_inspector_paths() {
    let input = inline_add_input();
    let schedule = harness_schedule(&input);
    let plain_log = TraceLog::default();
    run_metered_path(&input, schedule, false, NoopInspector::default(), Some(&plain_log));
    let replay_log = TraceLog::default();
    run_metered_path(
        &input,
        schedule,
        true,
        TraceFactsInspector::new(replay_log.clone()),
        Some(&replay_log),
    );

    let multiplier = |op: u8| u64::from(schedule.opcode_multipliers[usize::from(op)]);
    let step = |pc: usize, opcode: u8, gas_before: u64, gas_after: u64| ZkGasTraceEvent::Step {
        depth: 1,
        pc,
        opcode,
        gas_before,
        gas_after,
        spawned: false,
        zk_charge: (gas_before - gas_after) * multiplier(opcode),
        ok: true,
    };
    let plain = charge_events(plain_log.take());
    assert_eq!(
        plain,
        vec![
            // The wrapper discards in-flight zk gas before every transact.
            ZkGasTraceEvent::TxReset,
            step(0, opcode::PUSH1, 100_000, 99_997),
            step(2, opcode::PUSH1, 99_997, 99_994),
            step(4, opcode::ADD, 99_994, 99_991),
            step(5, opcode::STOP, 99_991, 99_991),
        ]
    );
    assert_eq!(charge_events(replay_log.take()), plain);

    let (expected, trace) = trace_harness(&input);
    assert_eq!(expected.frame_zk_gas, Some(U256::from(0x6f)));
    assert_eq!(trace, ADD_TRACE);
}

#[test]
fn trace_pre_facts_have_no_side_effects() {
    let input = inline_sload_twice_input();
    let untraced = run_harness(&input);
    assert_eq!(untraced.status, HarnessStatus::Success);

    let (traced, trace) = trace_harness(&input);
    assert_eq!(traced, untraced, "tracing must not change the frame zk gas or status");
    // The facts are read before each step: the first load is cold, the second warm.
    let slot_facts: Vec<&str> = trace
        .lines()
        .filter(|line| line.contains(r#""op":84,"#))
        .map(|line| if line.contains(r#""slot_warm":true"#) { "warm" } else { "cold" })
        .collect();
    assert_eq!(slot_facts, ["cold", "warm"]);

    // A facts reader that warms the slot it reads changes the charge, so the comparison above
    // would catch it.
    let schedule = harness_schedule(&input);
    let warmed = run_metered_path(&input, schedule, true, SlotWarmingInspector, None);
    assert_eq!(warmed.status, HarnessStatus::Success);
    assert_ne!(warmed.frame_zk_gas, untraced.frame_zk_gas);
}

#[test]
fn empty_create2_executes_padding_stop_without_changing_the_address() {
    let mut input = inline_add_input();
    input.alloc.get_mut(&input.to).unwrap().code = Bytes::from_static(&[
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::PUSH0,
        opcode::CREATE2,
        opcode::POP,
        opcode::STOP,
    ]);
    let (expected, trace) = trace_harness(&input);
    assert_eq!(expected.status, HarnessStatus::Success);
    let steps: Vec<serde_json::Value> =
        trace.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(steps[5]["d"], 2);
    assert_eq!(steps[5]["op"], opcode::STOP);
    assert_eq!(steps[5]["zk"], "0x0");
    let address = input.to.create2_from_code([0; 32], []);
    assert_eq!(steps[6]["stack"][0], format!("{:#x}", U256::from_be_slice(address.as_slice())));
}

#[test]
fn trace_of_a_call_to_empty_code_is_the_frame_end_alone() {
    // evm2 runs no interpreter for a target without code, so nothing is charged.
    let mut input = inline_add_input();
    input.alloc.get_mut(&input.to).expect("target in alloc").code = Bytes::new();
    input.alloc.get_mut(&input.to).expect("target in alloc").balance = U256::from(1);

    let (expected, trace) = trace_harness(&input);
    assert_eq!(
        expected,
        HarnessExpected { frame_zk_gas: Some(U256::ZERO), status: HarnessStatus::Success }
    );
    assert_eq!(trace, "{\"e\":\"frame_end\",\"status\":\"success\",\"frame_zk\":\"0x0\"}\n");
}

#[test]
fn harness_trace_matches_committed() {
    let Some((dir, write)) = harness_corpus() else { return };

    let vectors =
        load_vectors::<HarnessVector>(&dir, "harness").unwrap_or_else(|err| panic!("{err}"));
    let mut failures = Vec::new();
    for (_, vector) in &vectors {
        let trace = match catch_unwind(AssertUnwindSafe(|| trace_harness(&vector.input))) {
            Ok((_, trace)) => trace,
            Err(payload) => {
                failures.push(format!("{}: {}", vector.id, panic_message(payload.as_ref())));
                continue;
            }
        };
        if let Err(err) = sync_trace_file(&dir, &vector.id, &trace, write) {
            failures.push(format!("{}: {err}", vector.id));
        }
    }

    assert!(
        failures.is_empty(),
        "{} of {} harness traces failed:\n{}",
        failures.len(),
        vectors.len(),
        failures.join("\n")
    );
}

#[test]
fn trace_cold_self_delegate_preserves_initial_warmth_and_alias() {
    let mut input = inline_add_input();
    let target = Address::with_last_byte(0x42);
    let mut delegation = vec![0xef, 0x01, 0x00];
    delegation.extend_from_slice(target.as_slice());
    input.alloc.insert(
        target,
        AllocAccount {
            balance: U256::from(1),
            code: delegation.into(),
            nonce: U64::ZERO,
            storage: BTreeMap::new(),
        },
    );
    // Five PUSH0s and PUSH1 cost 13 gas, leaving 3,000 at STATICCALL.
    input.alloc.get_mut(&input.to).unwrap().code =
        Bytes::from_static(&[0x5f, 0x5f, 0x5f, 0x5f, 0x60, 0x42, 0x5f, 0xfa, 0x00]);
    input.frame_gas = U64::from(3_013);
    let (expected, trace) = trace_harness(&input);
    assert_eq!(expected, run_harness(&input), "fact reads must not warm the target");
    assert_eq!(expected.status, HarnessStatus::Success);
    assert_eq!(expected.frame_zk_gas, Some(U256::from(80_657)));
    let step: serde_json::Value = trace
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .find(|event| event["e"] == "step" && event["op"] == 0xfa)
        .unwrap();
    assert_eq!(
        step["facts"],
        serde_json::json!({
            "account_warm": false, "account_empty": false,
            "delegate_warm": false, "delegate_is_target": true
        })
    );
    assert_eq!(step["spawn"], true);
    assert_eq!(step["gas_after"], "0x12c");
    assert_eq!(step["zk"], "0x13a74");
}
