//! What both runners of the shared zk gas vector corpus need: the run mode, the vector files, the
//! per-vector loop and the pre-state. Test-only; `alethia-reth-payload`'s block runner includes
//! this file by path, so the `zk-gas-trace` feature needs no serde.

use std::{
    any::Any,
    collections::BTreeMap,
    ffi::OsString,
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
    /// Storage slot to value.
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

/// What the corpus test does, from `ZK_GAS_VECTORS_WRITE`, `CI`, `ZK_GAS_VECTORS_DIR` and
/// `ZK_GAS_VECTORS_REQUIRED`.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CorpusMode {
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
pub(super) fn corpus_mode(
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

/// The corpus directory and whether to write it, or `None` when no corpus is configured.
pub(super) fn corpus() -> Option<(PathBuf, bool)> {
    match corpus_mode(
        std::env::var_os("ZK_GAS_VECTORS_WRITE"),
        std::env::var_os("CI"),
        std::env::var_os("ZK_GAS_VECTORS_DIR"),
        std::env::var_os("ZK_GAS_VECTORS_REQUIRED"),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    {
        CorpusMode::Skip => {
            eprintln!("skip: ZK_GAS_VECTORS_DIR unset");
            None
        }
        CorpusMode::Assert(dir) => Some((dir, false)),
        CorpusMode::Write(dir) => Some((dir, true)),
    }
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

/// Writes `actual` into the vector file at `path` (`write`), or passes it to `compare` with the
/// file's `expected` values, whose absence is an error.
pub(super) fn check_expected<E: Serialize>(
    path: &Path,
    expected: Option<&E>,
    actual: &E,
    write: bool,
    compare: impl Fn(&E, &E) -> Result<(), String>,
) -> Result<(), String> {
    if write {
        return write_expected(path, actual);
    }
    match expected {
        Some(expected) => compare(expected, actual),
        None => Err("no expected values; generate them with ZK_GAS_VECTORS_WRITE=1".to_owned()),
    }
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
