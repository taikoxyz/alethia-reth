//! Assert-only runner for Lean-generated production meter conformance vectors.

use std::fs;

use alloy_primitives::{Address, U64};
use serde::Deserialize;

use super::{
    corpus::corpus, meter::ZkGasMeter, schedule::ZkGasSchedule, unzen::UNZEN_ZK_GAS_SCHEDULE,
};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeterCorpus {
    schema_version: u64,
    schedule: String,
    vectors: Vec<MeterVector>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeterVector {
    id: String,
    block_limit: U64,
    actions: Vec<MeterAction>,
    expected: Vec<MeterSnapshot>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum MeterAction {
    Opcode { op: u8, gas: U64 },
    Spawn { op: u8 },
    Precompile { address: Address, gas: U64 },
    Intrinsic {},
    Commit {},
    Reset {},
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct MeterSnapshot {
    ok: bool,
    tx_zk: U64,
    block_zk: U64,
}

#[test]
fn meter_vectors_match_lean() {
    // Expectations are owned by Lean. Even ZK_GAS_VECTORS_WRITE=1 remains assert-only here.
    let Some((dir, _)) = corpus() else { return };
    let text = fs::read_to_string(dir.join("meter-vectors.json")).expect("read meter corpus");
    let corpus: MeterCorpus = serde_json::from_str(&text).expect("parse meter corpus");
    assert_eq!((corpus.schema_version, corpus.schedule.as_str()), (1, "unzen"));
    assert!(!corpus.vectors.is_empty(), "meter corpus must contain at least one vector");
    for MeterVector { id, block_limit, actions, expected } in &corpus.vectors {
        assert_eq!(actions.len(), expected.len(), "{id}: one snapshot per action");
        let schedule = ZkGasSchedule { block_limit: block_limit.to(), ..UNZEN_ZK_GAS_SCHEDULE };
        let mut meter = ZkGasMeter::new(&schedule);
        for (index, (action, expected)) in actions.iter().zip(expected).enumerate() {
            let result = match action {
                MeterAction::Opcode { op, gas } => meter.charge_opcode(*op, gas.to()),
                MeterAction::Spawn { op } => meter.charge_spawn_opcode(*op),
                MeterAction::Precompile { address, gas } => {
                    meter.charge_precompile(address, gas.to())
                }
                MeterAction::Intrinsic {} => meter.charge_tx_intrinsic(),
                MeterAction::Commit {} => meter.commit_transaction(),
                MeterAction::Reset {} => {
                    meter.reset_transaction();
                    Ok(())
                }
            };
            let actual = MeterSnapshot {
                ok: result.is_ok(),
                tx_zk: U64::from(meter.tx_zk_gas_used()),
                block_zk: U64::from(meter.block_zk_gas_used()),
            };
            assert_eq!(actual, *expected, "{id}: action {index} {action:?}");
        }
    }
}
