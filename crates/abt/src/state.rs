//! Where transactions are kept, and reading and writing them.
//!
//! Each transaction is a directory in the state directory (default
//! /var/lib/abora/abt) holding `transaction.json` and its config snapshot. The
//! JSON has the same shape the Python ABT writes, so either version can read
//! what the other wrote while systems move from one to the other.

use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};

use abora_core::ui;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{abt, Result};

/// A path from an environment variable, or a default. The tests point these at a
/// fake system in a temporary directory.
fn env_path(name: &str, default: &str) -> PathBuf {
    match std::env::var(name) {
        Ok(value) if !value.is_empty() => PathBuf::from(value),
        _ => PathBuf::from(default),
    }
}

pub fn state_dir() -> PathBuf {
    env_path("ABT_STATE_DIR", "/var/lib/abora/abt")
}

pub fn system_profile() -> PathBuf {
    env_path("ABT_SYSTEM_PROFILE", "/nix/var/nix/profiles/system")
}

pub fn current_system() -> PathBuf {
    env_path("ABT_CURRENT_SYSTEM", "/run/current-system")
}

/// The time now, the way the Python ABT writes it: 2026-12-28T19:04:05-0500.
pub fn now() -> String {
    chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%z")
        .to_string()
}

/// A new transaction id: the time plus four random hex digits, e.g. 20261228-190405-3fa2.
pub fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::BuildHasher;
    // RandomState is seeded randomly by the standard library, so hashing anything
    // with it gives a random number without needing a random-number crate.
    let random = RandomState::new().hash_one(std::process::id()) & 0xffff;
    format!(
        "{}-{random:04x}",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    )
}

/// The directory of a transaction. Refuses ids that could point anywhere else.
pub fn tx_dir(tx_id: &str) -> Result<PathBuf> {
    if tx_id.is_empty() || tx_id.contains('/') || tx_id.starts_with('.') {
        return abt(format!("not a transaction id: '{tx_id}'"));
    }
    Ok(state_dir().join(tx_id))
}

pub fn load(tx_id: &str) -> Result<Value> {
    let path = tx_dir(tx_id)?.join("transaction.json");
    let text = fs::read_to_string(&path).ok();
    match text.and_then(|text| serde_json::from_str(&text).ok()) {
        Some(tx) => Ok(tx),
        None => abt(format!(
            "no transaction {tx_id} in {}",
            state_dir().display()
        )),
    }
}

pub fn save(tx: &Value) -> Result<()> {
    let directory = tx_dir(text(tx, "id"))?;
    let state = state_dir();
    // Snapshots hold /etc/nixos, which has the hashed user password and can have
    // Wi-Fi keys, so the whole state directory is root-only.
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&state)?;
    fs::set_permissions(&state, fs::Permissions::from_mode(0o700))?;
    if !directory.is_dir() {
        fs::DirBuilder::new().mode(0o700).create(&directory)?;
    }
    // Write to a temporary file and rename it over the old one, so a crash never
    // leaves a half-written transaction.json.
    let tmp = directory.join("transaction.json.tmp");
    let mut json = serde_json::to_string_pretty(tx).expect("a JSON value always serializes");
    json.push('\n');
    fs::write(&tmp, json)?;
    fs::rename(&tmp, directory.join("transaction.json"))?;
    Ok(())
}

/// Record a phase in the transaction, save it, and show it on screen.
pub fn log_phase(tx: &mut Value, phase: &str, status: &str, detail: &str) -> Result<()> {
    let entry = json!({"phase": phase, "status": status, "detail": detail, "at": now()});
    match tx.get_mut("phases").and_then(Value::as_array_mut) {
        Some(phases) => phases.push(entry),
        None => tx["phases"] = json!([entry]),
    }
    save(tx)?;

    let line = format!("{phase:<9} {detail}");
    let line = line.trim_end();
    match status {
        "ok" => ui::success(line),
        "skip" => ui::dim_line(&format!("–  {line}")),
        "start" => ui::step(line),
        _ => ui::error(line),
    }
    Ok(())
}

/// The file that remembers which transaction is open for edits to a config directory.
pub fn pending_file(config: &str) -> PathBuf {
    let hash = Sha256::digest(config.as_bytes());
    let hex: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
    state_dir().join("pending").join(&hex[..16])
}

/// The open pending transaction for this config directory, if there is one.
pub fn pending_tx(config: Option<&str>) -> Option<Value> {
    let config = config?;
    let path = pending_file(&resolve(Path::new(config)));
    let tx_id = fs::read_to_string(path).ok()?;
    let tx = load(tx_id.trim()).ok()?;
    if text(&tx, "state") == "open" {
        Some(tx)
    } else {
        None
    }
}

pub fn clear_pending(tx: &Value) {
    if let Some(config) = tx.get("config").and_then(Value::as_str) {
        let _ = fs::remove_file(pending_file(config));
    }
}

/// An absolute path with symlinks resolved, or as close as possible if it doesn't
/// exist (Python's `Path.resolve()`).
pub fn resolve(path: &Path) -> String {
    let resolved = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    resolved.to_string_lossy().into_owned()
}

/// A string field of a JSON object, or "" when it's missing or not a string.
pub fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

/// A generation's number for messages: "?" when unknown, like the Python version.
pub fn generation_number(generation: &Value) -> String {
    match generation.get("number") {
        None => "?".to_string(),
        Some(Value::Null) => "None".to_string(),
        Some(number) => number.to_string(),
    }
}
