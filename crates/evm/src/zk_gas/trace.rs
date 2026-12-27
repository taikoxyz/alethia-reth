//! zk gas traces for the shared Unzen vector corpus.
//!
//! Test-only tooling, compiled for this crate's tests and with the `zk-gas-trace` feature. The
//! meter and its call sites report every charge to a [`ZkGasTraceSink`];
//! [`TraceFactsInspector`] records the state each step starts from on the inspector path; the
//! functions here turn both into the lines of trace schema v1 (taiko-mono
//! `testdata/zk_gas_vectors/README.md`, "Trace schema v1"), one JSON object per line with its
//! fields in schema order.
//!
//! The charges of a trace come from the plain (production) path. The facts come from an inspector
//! run of the same input, which must report exactly the same charges; any difference is a
//! "reth plain/inspector trace divergence".

use std::{
    fmt::LowerHex,
    fs, mem,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
};

use alloy_primitives::{Address, U256};
use evm2::{
    Inspector,
    evm::State,
    interpreter::{Interpreter, op as opcode, opcode::OpCode},
    utils::WordExt,
};

use crate::evm::TaikoEvmTypes;

/// One zk gas event of a metered execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZkGasTraceEvent {
    /// An interpreter step was charged.
    Step {
        /// Journal call depth of the step's frame (a tx's top frame is 1).
        depth: usize,
        /// Program counter of the step.
        pc: usize,
        /// Opcode of the step.
        opcode: u8,
        /// The frame's remaining gas before the step.
        gas_before: u64,
        /// The frame's remaining gas after the step, as fed to the meter.
        gas_after: u64,
        /// Whether the step opened a new frame and was charged its spawn estimate.
        spawned: bool,
        /// The zk gas charged, or the amount the meter refused when `ok` is false.
        zk_charge: u64,
        /// Whether the meter accepted the charge.
        ok: bool,
    },
    /// A precompile run was charged.
    Precompile {
        /// The call's bytecode address, which selects the precompile and its multiplier.
        address: Address,
        /// The gas the precompile was given.
        supplied: u64,
        /// The gas it had left.
        left: u64,
        /// Whether it returned without halting.
        success: bool,
        /// The zk gas charged, or the amount the meter refused when `ok` is false.
        zk_charge: u64,
        /// Whether the meter accepted the charge.
        ok: bool,
    },
    /// The per-tx intrinsic zk gas was charged.
    TxIntrinsic {
        /// The zk gas charged, or the amount the meter refused when `ok` is false.
        zk_charge: u64,
        /// Whether the meter accepted the charge.
        ok: bool,
    },
    /// The in-flight tx zk gas was committed into the block total.
    TxCommit {
        /// The committed tx total, intrinsic included.
        tx_zk: u64,
    },
    /// The in-flight tx zk gas was discarded.
    TxReset,
}

/// Receives the zk gas events of a meter (see `ZkGasMeter::set_trace_sink`).
pub trait ZkGasTraceSink: Send {
    /// Handles one event, in execution order.
    fn on_event(&mut self, event: ZkGasTraceEvent);
}

/// The state a step starts from, read before it runs and without side effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepPre {
    /// Journal call depth of the frame (a tx's top frame is 1).
    pub depth: usize,
    /// Program counter.
    pub pc: usize,
    /// Opcode.
    pub opcode: u8,
    /// The frame's remaining gas.
    pub gas: u64,
    /// Whether the frame is static.
    pub is_static: bool,
    /// Stack length.
    pub stack_len: usize,
    /// The top `min(stack_len, inputs(opcode))` stack items, top first.
    pub stack: Vec<U256>,
    /// Memory size in bytes.
    pub memory_size: usize,
    /// The state facts the opcode records.
    pub facts: StepFacts,
}

/// The state facts of one step (trace schema v1, "Facts").
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepFacts {
    /// The opcode records no facts, or its stack underflows.
    None,
    /// JUMP, JUMPI.
    Jump {
        /// Whether `stack[0]` is a valid JUMPDEST.
        jumpdest_valid: bool,
    },
    /// RETURNDATACOPY.
    ReturnDataCopy {
        /// Size of the return data buffer.
        returndata_size: usize,
    },
    /// SLOAD.
    Sload {
        /// Whether the slot is warm.
        slot_warm: bool,
    },
    /// SSTORE.
    Sstore {
        /// Whether the slot is warm.
        slot_warm: bool,
        /// The slot's value at the start of the tx.
        original: U256,
        /// The slot's current value.
        current: U256,
    },
    /// BALANCE, EXTCODESIZE, EXTCODEHASH, EXTCODECOPY.
    Account {
        /// Whether the account at `stack[0]` is warm.
        account_warm: bool,
    },
    /// CALL, CALLCODE, DELEGATECALL, STATICCALL.
    Call {
        /// Whether the target account (`stack[1]`) is warm.
        account_warm: bool,
        /// Whether the target account is empty.
        account_empty: bool,
        /// Whether the target's EIP-7702 delegate is warm; `None` without a delegation.
        delegate_warm: Option<bool>,
        /// Whether the delegate address equals the target; its load becomes warm after target
        /// loading.
        delegate_is_target: bool,
    },
    /// SELFDESTRUCT.
    SelfDestruct {
        /// Whether the beneficiary (`stack[0]`) is warm.
        account_warm: bool,
        /// Whether the beneficiary is empty.
        account_empty: bool,
        /// The balance of the destroyed contract.
        self_balance: U256,
    },
}

/// One entry of a [`TraceLog`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraceRecord {
    /// The state a step starts from, from [`TraceFactsInspector`].
    Pre(StepPre),
    /// A zk gas event, from a meter.
    Event(ZkGasTraceEvent),
}

/// Shared, ordered record of the facts and zk gas events of one execution.
///
/// Clones share the same log, so one clone can be a meter's sink while another feeds a
/// [`TraceFactsInspector`] and a third reads the records.
#[derive(Clone, Debug, Default)]
pub struct TraceLog(Arc<Mutex<Vec<TraceRecord>>>);

impl TraceLog {
    /// Appends `record`.
    fn push(&self, record: TraceRecord) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).push(record);
    }

    /// Removes and returns every record so far, in order.
    pub fn take(&self) -> Vec<TraceRecord> {
        mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl ZkGasTraceSink for TraceLog {
    /// Records the meter event alongside any pre-step facts.
    fn on_event(&mut self, event: ZkGasTraceEvent) {
        self.push(TraceRecord::Event(event));
    }
}

/// Inner inspector that records the state each step starts from.
///
/// Inspects the overlay without warming the accounts or slots the instruction will access.
#[derive(Clone, Debug)]
pub struct TraceFactsInspector {
    /// Where the facts go.
    log: TraceLog,
}

impl TraceFactsInspector {
    /// Creates an inspector that records into `log`.
    pub const fn new(log: TraceLog) -> Self {
        Self { log }
    }
}

impl Inspector<TaikoEvmTypes> for TraceFactsInspector {
    /// Records facts before execution can mutate the frame or touch the journal.
    fn step(&mut self, interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) {
        self.log.push(TraceRecord::Pre(read_pre(interp)));
    }
}

/// Reads the frame and the inputs of its next instruction.
fn read_pre(interp: &mut Interpreter<'_, '_, TaikoEvmTypes>) -> StepPre {
    let opcode = interp.opcode();
    let stack_len = interp.stack().len();
    let inputs = OpCode::new(opcode).map_or(0, |op| usize::from(op.inputs()));
    let stack: Vec<_> = interp.stack().as_slice().iter().rev().take(inputs).copied().collect();
    let facts =
        if stack_len < inputs { StepFacts::None } else { read_facts(opcode, &stack, interp) };
    StepPre {
        depth: usize::from(interp.message().depth) + 1,
        pc: interp.pc(),
        opcode,
        gas: interp.gas().remaining(),
        is_static: interp.is_static(),
        stack_len,
        stack,
        memory_size: interp.memory().len(),
        facts,
    }
}

/// Reads the facts of `opcode`, whose stack inputs are listed top first.
fn read_facts(
    opcode: u8,
    stack: &[U256],
    interp: &mut Interpreter<'_, '_, TaikoEvmTypes>,
) -> StepFacts {
    let contract = interp.message().destination;
    match opcode {
        opcode::JUMP | opcode::JUMPI => {
            let jumpdest_valid =
                interp.bytecode().is_valid_jumpdest(stack[0].saturating_to::<usize>());
            StepFacts::Jump { jumpdest_valid }
        }
        opcode::RETURNDATACOPY => {
            StepFacts::ReturnDataCopy { returndata_size: interp.return_data().len() }
        }
        opcode::SLOAD | opcode::SSTORE => {
            let state = interp.host().state_mut();
            let key = stack[0];
            let slot_warm = state.storage(&contract).expect("executing account").is_warm(&key);
            if opcode == opcode::SLOAD {
                return StepFacts::Sload { slot_warm };
            }
            let (original, current) = if state.get_storage(&contract, &key).is_some() {
                let slot = state.storage_slot(&contract, key).expect("loaded slot");
                (slot.original(), slot.current())
            } else {
                let value = state.storage_slot_untracked(&contract, &key).expect("read slot");
                (value, value)
            };
            StepFacts::Sstore { slot_warm, original, current }
        }
        opcode::BALANCE | opcode::EXTCODESIZE | opcode::EXTCODEHASH | opcode::EXTCODECOPY => {
            StepFacts::Account {
                account_warm: account_warm(interp.host().state_mut(), &stack[0].to_address()),
            }
        }
        opcode::CALL | opcode::CALLCODE | opcode::DELEGATECALL | opcode::STATICCALL => {
            let state = interp.host().state_mut();
            let target = stack[1].to_address();
            let delegate =
                state.code_untracked(&target).expect("read call target").eip7702_address();
            StepFacts::Call {
                account_warm: account_warm(state, &target),
                account_empty: account_empty(state, &target),
                delegate_warm: delegate.map(|address| account_warm(state, &address)),
                delegate_is_target: delegate == Some(target),
            }
        }
        opcode::SELFDESTRUCT => {
            let state = interp.host().state_mut();
            let beneficiary = stack[0].to_address();
            let info = state.account_info_untracked(&contract).expect("read executing account");
            StepFacts::SelfDestruct {
                account_warm: account_warm(state, &beneficiary),
                account_empty: account_empty(state, &beneficiary),
                self_balance: info.unwrap_or_default().balance,
            }
        }
        _ => StepFacts::None,
    }
}

/// Checks EIP-2929 warmth without loading a cold account into the transaction overlay.
fn account_warm(state: &mut State<'_>, address: &Address) -> bool {
    state.prewarm_set().is_warm(address) || state.account_with_skip(address, true).is_ok()
}

/// Reads EIP-161 emptiness without registering an access.
fn account_empty(state: &mut State<'_>, address: &Address) -> bool {
    state.account_info_untracked(address).expect("read account").is_none_or(|info| info.is_empty())
}

/// The JSON of an optional zk gas total.
fn zk_json(zk: Option<impl LowerHex>) -> String {
    zk.map_or_else(|| "null".to_owned(), |zk| format!(r#""{zk:#x}""#))
}

/// The `facts` object of a step, keys in schema order.
fn facts_json(facts: &StepFacts) -> String {
    match facts {
        StepFacts::None => "{}".to_owned(),
        StepFacts::Jump { jumpdest_valid } => format!(r#"{{"jumpdest_valid":{jumpdest_valid}}}"#),
        StepFacts::ReturnDataCopy { returndata_size } => {
            format!(r#"{{"returndata_size":"{returndata_size:#x}"}}"#)
        }
        StepFacts::Sload { slot_warm } => format!(r#"{{"slot_warm":{slot_warm}}}"#),
        StepFacts::Sstore { slot_warm, original, current } => format!(
            r#"{{"slot_warm":{slot_warm},"original":"{original:#x}","current":"{current:#x}"}}"#
        ),
        StepFacts::Account { account_warm } => format!(r#"{{"account_warm":{account_warm}}}"#),
        StepFacts::Call { account_warm, account_empty, delegate_warm, delegate_is_target } => {
            format!(
                r#"{{"account_warm":{account_warm},"account_empty":{account_empty},"delegate_warm":{}{}}}"#,
                delegate_warm.map_or_else(|| "null".to_owned(), |warm| warm.to_string()),
                if *delegate_is_target { r#","delegate_is_target":true"# } else { "" },
            )
        }
        StepFacts::SelfDestruct { account_warm, account_empty, self_balance } => format!(
            r#"{{"account_warm":{account_warm},"account_empty":{account_empty},"self_balance":"{self_balance:#x}"}}"#
        ),
    }
}

/// The zk gas events of `records`.
fn events(records: &[TraceRecord]) -> Vec<&ZkGasTraceEvent> {
    records
        .iter()
        .filter_map(|record| match record {
            TraceRecord::Event(event) => Some(event),
            TraceRecord::Pre(_) => None,
        })
        .collect()
}

/// Fails with "reth plain/inspector trace divergence" unless the inspector run's records
/// `replay` hold exactly the zk gas events of the plain run's records `plain`.
fn check_parity(plain: &[TraceRecord], replay: &[TraceRecord]) -> Result<(), String> {
    let plain = events(plain);
    let replay = events(replay);
    if plain == replay {
        return Ok(());
    }
    let at = plain.iter().zip(&replay).take_while(|(a, b)| a == b).count();
    Err(format!(
        "reth plain/inspector trace divergence at event {at}: plain {:?}, inspector {:?} \
         ({} plain events, {} inspector events)",
        plain.get(at),
        replay.get(at),
        plain.len(),
        replay.len()
    ))
}

/// The lines of the step and precompile events `charges` of the plain run, each step joined with
/// the next state the inspector run recorded in `replay`. Lines follow trace schema v1: one JSON
/// object, fields in schema order, integers as canonical 0x hex except `d`, `pc`, `op`, `sl` and
/// `index`, addresses in lowercase.
fn charge_lines(charges: &[&ZkGasTraceEvent], replay: &[TraceRecord]) -> Result<String, String> {
    let mut pres = replay.iter().filter_map(|record| match record {
        TraceRecord::Pre(pre) => Some(pre),
        TraceRecord::Event(_) => None,
    });
    let mut lines = String::new();
    for charge in charges {
        match charge {
            ZkGasTraceEvent::Step {
                depth,
                pc,
                opcode,
                gas_before,
                gas_after,
                spawned,
                zk_charge,
                ok,
            } => {
                let pre = pres
                    .next()
                    .filter(|pre| {
                        (pre.depth, pre.pc, pre.opcode, pre.gas) ==
                            (*depth, *pc, *opcode, *gas_before)
                    })
                    .ok_or_else(|| format!("no recorded state matches {charge:?}"))?;
                let stack: Vec<String> =
                    pre.stack.iter().map(|item| format!(r#""{item:#x}""#)).collect();
                lines += &format!(
                    r#"{{"e":"step","d":{},"pc":{},"op":{},"gas":"{:#x}","static":{},"sl":{},"stack":[{}],"mem":"{:#x}","facts":{},"gas_after":"{gas_after:#x}","spawn":{spawned},"zk":"{zk_charge:#x}","ok":{ok},"charged":true}}"#,
                    pre.depth,
                    pre.pc,
                    pre.opcode,
                    pre.gas,
                    pre.is_static,
                    pre.stack_len,
                    stack.join(","),
                    pre.memory_size,
                    facts_json(&pre.facts),
                );
            }
            ZkGasTraceEvent::Precompile { address, supplied, left, success, zk_charge, ok } => {
                lines += &format!(
                    r#"{{"e":"precompile","addr":"{address:#x}","supplied":"{supplied:#x}","left":"{left:#x}","success":{success},"zk":"{zk_charge:#x}","ok":{ok}}}"#
                );
            }
            other => return Err(format!("unexpected zk gas event {other:?} inside a tx")),
        }
        lines.push('\n');
    }
    if let Some(pre) = pres.next() {
        return Err(format!("no charged step matches {pre:?}"));
    }
    Ok(lines)
}

/// The trace text of a harness run: its step and precompile charges and the `frame_end` with the
/// run's `status` and `frame_zk`.
///
/// `plain` and `replay` are the records of the plain and the inspector run. Each run starts with
/// the EVM's reset of the in-flight zk gas, which is not part of the trace.
pub fn harness_lines(
    plain: &[TraceRecord],
    replay: &[TraceRecord],
    status: &'static str,
    frame_zk: Option<U256>,
) -> Result<String, String> {
    check_parity(plain, replay)?;
    let events = events(plain);
    let [ZkGasTraceEvent::TxReset, charges @ ..] = events.as_slice() else {
        return Err(format!("a harness run starts with a zk gas reset, got {events:?}"));
    };
    let lines = charge_lines(charges, replay)?;
    let frame_zk = zk_json(frame_zk);
    Ok(format!("{lines}{{\"e\":\"frame_end\",\"status\":\"{status}\",\"frame_zk\":{frame_zk}}}\n"))
}

/// The trace text of block tx `index`: its intrinsic charge, its step and precompile charges and
/// its `tx_end`, whose status follows from the events: a commit, a reset after a refused charge
/// (the block ends here), or a reset for any other reason.
///
/// `plain` and `replay` are the records of the tx on the build and on the inspector replay. A tx
/// the executor rejects before its intrinsic charge has no events and only a skipped `tx_end`.
pub fn block_tx_lines(
    index: usize,
    plain: &[TraceRecord],
    replay: &[TraceRecord],
) -> Result<String, String> {
    check_parity(plain, replay)?;
    let events = events(plain);
    let (mut lines, status, tx_zk) = match events.as_slice() {
        [] => (String::new(), "skipped", None),
        [
            // The executor discards the previous tx's in-flight zk gas first.
            ZkGasTraceEvent::TxReset,
            ZkGasTraceEvent::TxIntrinsic { zk_charge, ok },
            charges @ ..,
            last,
        ] => {
            let refused = !ok ||
                charges.iter().any(|event| {
                    matches!(
                        event,
                        ZkGasTraceEvent::Step { ok: false, .. } |
                            ZkGasTraceEvent::Precompile { ok: false, .. }
                    )
                });
            let (status, tx_zk) = match last {
                ZkGasTraceEvent::TxCommit { tx_zk } if !refused => ("committed", Some(*tx_zk)),
                ZkGasTraceEvent::TxReset if refused => ("aborted", None),
                ZkGasTraceEvent::TxReset => ("skipped", None),
                _ => return Err(format!("a tx ends with {last:?}, refused charge: {refused}")),
            };
            let intrinsic =
                format!("{{\"e\":\"intrinsic\",\"zk\":\"{zk_charge:#x}\",\"ok\":{ok}}}\n");
            (intrinsic + &charge_lines(charges, replay)?, status, tx_zk)
        }
        _ => return Err(format!("unexpected zk gas events of a tx: {events:?}")),
    };
    let tx_zk = zk_json(tx_zk);
    lines += &format!(
        "{{\"e\":\"tx_end\",\"index\":{index},\"status\":\"{status}\",\"tx_zk\":{tx_zk}}}\n"
    );
    Ok(lines)
}

/// Writes (`write`) or checks the trace file `traces/<id>.jsonl` of corpus `dir` against the
/// generated `trace`. Checking fails when the file is missing or differs, naming the first line
/// that differs.
pub fn sync_trace_file(dir: &Path, id: &str, trace: &str, write: bool) -> Result<(), String> {
    let traces = dir.join("traces");
    let path = traces.join(format!("{id}.jsonl"));
    if write {
        fs::create_dir_all(&traces).map_err(|err| format!("{}: {err}", traces.display()))?;
        return fs::write(&path, trace).map_err(|err| format!("{}: {err}", path.display()));
    }
    let committed = fs::read_to_string(&path).map_err(|err| {
        format!("missing trace traces/{id}.jsonl ({err}); generate it with ZK_GAS_VECTORS_WRITE=1")
    })?;
    if committed == trace {
        return Ok(());
    }
    let same = |(a, b): &(&str, &str)| a == b;
    let line = committed.split('\n').zip(trace.split('\n')).take_while(same).count();
    let at = |text: &str| text.split('\n').nth(line).unwrap_or("end of file").to_owned();
    Err(format!(
        "traces/{id}.jsonl differs from the generated trace at line {line} (counted from 0): \
         committed {}, generated {}; regenerate it with ZK_GAS_VECTORS_WRITE=1 only for an \
         intended change",
        at(&committed),
        at(trace)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn harness_lines_reject_a_step_joined_with_the_state_of_another() {
        let step = ZkGasTraceEvent::Step {
            depth: 1,
            pc: 5,
            opcode: 0x5b,
            gas_before: 100,
            gas_after: 99,
            spawned: false,
            zk_charge: 1,
            ok: true,
        };
        let state = |pc| {
            TraceRecord::Pre(StepPre {
                depth: 1,
                pc,
                opcode: 0x5b,
                gas: 100,
                is_static: false,
                stack_len: 0,
                stack: Vec::new(),
                memory_size: 0,
                facts: StepFacts::None,
            })
        };
        let plain = [ZkGasTraceEvent::TxReset, step].map(TraceRecord::Event);
        let lines = |states: &[usize]| {
            let states = states.iter().map(|pc| state(*pc));
            let replay: Vec<_> = plain.iter().cloned().chain(states).collect();
            harness_lines(&plain, &replay, "success", None)
        };
        assert!(lines(&[5]).is_ok());
        for states in [&[6][..], &[], &[5, 6]] {
            assert!(lines(states).is_err(), "states at {states:?}");
        }
    }

    #[test]
    fn block_tx_lines_reject_diverging_runs_and_a_commit_after_a_refused_charge() {
        let events = |ok, last| {
            [
                ZkGasTraceEvent::TxReset,
                ZkGasTraceEvent::TxIntrinsic { zk_charge: 243_000, ok },
                last,
            ]
            .map(TraceRecord::Event)
        };
        let commit = ZkGasTraceEvent::TxCommit { tx_zk: 243_000 };
        let committed = events(true, commit.clone());
        assert!(block_tx_lines(1, &committed, &committed).is_ok());

        let refused = events(false, ZkGasTraceEvent::TxReset);
        let text = block_tx_lines(1, &refused, &refused).unwrap();
        assert!(text.contains(r#""status":"aborted""#), "{text}");
        let refused_commit = events(false, commit);
        assert!(block_tx_lines(1, &refused_commit, &refused_commit).is_err());

        let err = block_tx_lines(1, &committed, &refused).unwrap_err();
        assert!(err.starts_with("reth plain/inspector trace divergence at event 1"), "{err}");
    }
}
