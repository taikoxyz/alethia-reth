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
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use alloy_consensus::{TxLegacy, transaction::Recovered};
use alloy_primitives::{Address, Bytes, TxKind, U64, U256, address};
use evm2::{
    Inspector, NoopInspector,
    env::BlockEnvExt,
    ethereum::{RecoveredTxEnvelope, TxEnvelope},
    evm::InMemoryDB,
    interpreter::{Host, op as opcode, opcode::OpCode},
};
use reth_evm_ethereum::EthEvmEnv;
use serde::{Deserialize, Serialize};

use crate::{evm::TaikoEvmTypes, factory::TaikoEvmFactory, spec::TaikoSpecId};

use super::{
    adapter::ZkGasLimitExceeded,
    corpus::{AllocAccount, alloc_db, check_expected, corpus, for_each_vector},
    meter::ZkGasMeter,
    schedule::ZkGasSchedule,
    trace::{TraceFactsInspector, TraceLog, harness_lines, sync_trace_file},
    unzen::{BLOCK_ZK_GAS_LIMIT, UNZEN_ZK_GAS_SCHEDULE},
};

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
    to: Address,
    /// Gas available to the top frame.
    frame_gas: U64,
    /// Block zk gas limit of the schedule; the intrinsic zk gas is not charged against it.
    zk_block_limit: U64,
    number: U256,
    timestamp: U256,
    /// Block beneficiary (warm from the start of the tx).
    coinbase: Address,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HarnessExpected {
    /// Zk gas charged by the frame, excluding the per-tx intrinsic; `None` for `zk_limit`.
    frame_zk_gas: Option<U256>,
    status: HarnessStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum HarnessStatus {
    Success,
    Revert,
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
    let trace = harness_lines(
        &plain_log.take(),
        &replay_log.take(),
        untraced.status.name(),
        untraced.frame_zk_gas,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    (untraced, trace)
}

/// Runs `input` on an EVM of the production factory whose meter uses `schedule`, with `inner` as
/// the inspector when `inspect` is set. When supplied, `trace` receives every meter event.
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
    let mut evm = TaikoEvmFactory.create_evm(alloc_db(&input.alloc), harness_env(input));
    if inspect {
        evm.set_inspector(inner);
    }
    let meter = evm.meter_mut().expect("Unzen installs a meter");
    *meter = ZkGasMeter::new(schedule);
    if let Some(log) = trace {
        meter.set_trace_sink(Some(Box::new(log.clone())));
    }
    let outcome = evm.call_tx(&harness_tx(input));
    let status = match outcome {
        Ok(result) if result.is_success() => HarnessStatus::Success,
        Ok(result) if result.is_revert() => HarnessStatus::Revert,
        Ok(_) => HarnessStatus::Halt,
        Err(err) if ZkGasLimitExceeded::matches(&err) => {
            return HarnessExpected { frame_zk_gas: None, status: HarnessStatus::ZkLimit };
        }
        Err(err) => panic!("harness tx failed on the {path} path: {err}"),
    };
    let meter = evm.meter().expect("Unzen installs a meter");
    HarnessExpected { frame_zk_gas: Some(U256::from(meter.tx_zk_gas_used())), status }
}

/// Raises the gas caps so depth-limit vectors can reach frame 1024.
fn harness_env(input: &HarnessInput) -> EthEvmEnv<TaikoEvmTypes> {
    let block = BlockEnvExt {
        number: input.number,
        beneficiary: input.coinbase,
        timestamp: input.timestamp,
        gas_limit: U256::from(u64::MAX),
        basefee: U256::ZERO,
        ..Default::default()
    };
    let mut env = TaikoEvmFactory.evm_env(TaikoSpecId::UNZEN, block, HARNESS_CHAIN_ID);
    env.version.tx_gas_limit_cap = u64::MAX;
    env
}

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

/// Renders harness outputs as they appear in a vector file.
fn to_json(expected: &HarnessExpected) -> String {
    serde_json::to_string(expected).expect("harness expectations serialize")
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

/// Creates an empty directory under the system temp dir, unique to this test run.
fn scratch_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock after epoch").as_nanos();
    let dir = std::env::temp_dir()
        .join(format!("alethia-zk-gas-vectors-{name}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[test]
fn sync_trace_file_rejects_a_differing_trace() {
    let dir = scratch_dir("trace");
    sync_trace_file(&dir, "v", "a\n", true).unwrap();
    assert_eq!(sync_trace_file(&dir, "v", "a\n", false), Ok(()));
    let err = sync_trace_file(&dir, "v", "a\nb\n", false).unwrap_err();
    assert!(err.contains("at line 1"), "{err}");
    fs::remove_dir_all(&dir).ok();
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
    let Some((dir, _)) = corpus() else { return };
    let path = dir.join("../../packages/formal/zk-gas/ZkGasModel/Tables.lean");
    let source =
        fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    let gas = lean_opcode_table(&source, "staticGasEntries");
    let inputs = lean_opcode_table(&source, "inputsEntries");

    // Check the effective EVM tables after fork selection and instruction overrides.
    let evm = TaikoEvmFactory.create_evm(InMemoryDB::default(), harness_env(&inline_add_input()));
    let config = evm.execution_config().opcode_config();
    for op in 0..=u8::MAX {
        assert_eq!(config.static_gas(op), gas[usize::from(op)], "static gas at {op:#04x}");
        let actual = OpCode::new(op).map_or(0, |op| u16::from(op.inputs()));
        assert_eq!(actual, inputs[usize::from(op)], "inputs at {op:#04x}");
    }
}

#[test]
fn harness_vectors_match_expected() {
    for_each_vector::<HarnessVector>("harness", |dir, path, vector, write| {
        let (actual, trace) = trace_harness(&vector.input);
        check_expected(path, vector.expected.as_ref(), &actual, write)?;
        sync_trace_file(dir, &vector.id, &trace, write)
    });
}

#[test]
fn trace_events_match_between_plain_and_inspector_paths() {
    let (_, trace) = trace_harness(&inline_add_input());
    assert_eq!(trace, ADD_TRACE);
}

#[test]
fn trace_facts_are_read_before_each_step() {
    let (expected, trace) = trace_harness(&inline_sload_twice_input());
    assert_eq!(expected.status, HarnessStatus::Success);
    // The first load is cold, the second warm.
    let slot_facts: Vec<&str> = trace
        .lines()
        .filter(|line| line.contains(r#""op":84,"#))
        .map(|line| if line.contains(r#""slot_warm":true"#) { "warm" } else { "cold" })
        .collect();
    assert_eq!(slot_facts, ["cold", "warm"]);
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
