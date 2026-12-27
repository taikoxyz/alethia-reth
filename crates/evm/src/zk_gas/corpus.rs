//! What both runners of the shared zk gas vector corpus need: the run mode, the vector files, the
//! per-vector loop and the pre-state. Test-only; `alethia-reth-payload`'s block runner includes
//! this file by path, so the `zk-gas-trace` feature needs no serde.

use std::{
    any::Any,
    collections::BTreeMap,
    fmt, fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};

use alloy_primitives::{Address, Bytes, U64, U256};
use evm2::{AccountInfo, bytecode::Bytecode, evm::InMemoryDB};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Pre-state of one account. Only `balance` is required.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AllocAccount {
    /// Balance in wei.
    pub(super) balance: U256,
    #[serde(default)]
    pub(super) nonce: U64,
    /// Runtime bytecode; empty for an account without code.
    #[serde(default)]
    pub(super) code: Bytes,
    #[serde(default)]
    pub(super) storage: BTreeMap<U256, U256>,
}

/// In-memory pre-state holding every `alloc` account.
pub(super) fn alloc_db(alloc: &BTreeMap<Address, AllocAccount>) -> InMemoryDB {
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

/// The corpus directory and whether to write expected values into it, from `ZK_GAS_VECTORS_DIR`
/// and `ZK_GAS_VECTORS_WRITE=1`. Without a directory the corpus tests skip, unless write mode or
/// `ZK_GAS_VECTORS_REQUIRED=1` needs one. Values are generated locally, so write mode panics when
/// `CI` is set.
pub(super) fn corpus() -> Option<(PathBuf, bool)> {
    let flag = |name| std::env::var_os(name).is_some_and(|value| value == "1");
    let write = flag("ZK_GAS_VECTORS_WRITE");
    assert!(!write || std::env::var_os("CI").is_none(), "ZK_GAS_VECTORS_WRITE=1 is refused in CI");
    let Some(dir) = std::env::var_os("ZK_GAS_VECTORS_DIR") else {
        assert!(!write && !flag("ZK_GAS_VECTORS_REQUIRED"), "ZK_GAS_VECTORS_DIR is required");
        eprintln!("skip: ZK_GAS_VECTORS_DIR unset");
        return None;
    };
    Some((dir.into(), write))
}

/// Loads every vector of `layer` from `<dir>/cases/*.json`, sorted by path.
///
/// Fails when a file cannot be read or parsed, or when no vector of `layer` exists.
pub(super) fn load_vectors<T: DeserializeOwned>(
    dir: &Path,
    layer: &str,
) -> Result<Vec<(PathBuf, T)>, String> {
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

/// Runs `check(dir, path, vector, write)` on every vector of `layer`, and fails with every error
/// and panic it met.
pub(super) fn for_each_vector<T: DeserializeOwned>(
    layer: &str,
    check: impl Fn(&Path, &Path, &T, bool) -> Result<(), String>,
) {
    let Some((dir, write)) = corpus() else { return };
    let vectors = load_vectors::<T>(&dir, layer).unwrap_or_else(|err| panic!("{err}"));
    let failures: Vec<String> = vectors
        .iter()
        .filter_map(|(path, vector)| {
            catch_unwind(AssertUnwindSafe(|| check(&dir, path, vector, write)))
                .unwrap_or_else(|payload| Err(panic_message(payload.as_ref())))
                .err()
                .map(|err| format!("{}: {err}", path.display()))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} {layer} vectors failed:\n{}",
        failures.len(),
        vectors.len(),
        failures.join("\n")
    );
}

/// Writes `actual` into the vector file at `path` (`write`), or compares it field by field with the
/// file's `expected` values, whose absence is an error.
pub(super) fn check_expected<E: Serialize>(
    path: &Path,
    expected: Option<&E>,
    actual: &E,
    write: bool,
) -> Result<(), String> {
    if write {
        return write_expected(path, actual);
    }
    let Some(expected) = expected else {
        return Err("no expected values; generate them with ZK_GAS_VECTORS_WRITE=1".to_owned());
    };
    let fields = |value: &E| match serde_json::to_value(value) {
        Ok(serde_json::Value::Object(fields)) => fields,
        other => panic!("expected values serialize to a JSON object, got {other:?}"),
    };
    let got = fields(actual);
    let differences: Vec<String> = fields(expected)
        .iter()
        .filter(|(field, want)| got.get(*field) != Some(*want))
        .map(|(field, want)| format!("{field}: expected {want}, got {}", got[field]))
        .collect();
    if differences.is_empty() { Ok(()) } else { Err(differences.join("; ")) }
}

/// Replaces the top-level `expected` value in place, appending it when absent.
/// The dev-dependency's `preserve_order` feature retains every other key's position.
pub(super) fn write_expected(path: &Path, expected: &impl Serialize) -> Result<(), String> {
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

fn panic_message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|message| (*message).to_owned()))
        .unwrap_or_else(|| "panic with a non-string payload".to_owned())
}
