//! The transaction itself: PLAN → VALIDATE → SNAPSHOT → APPLY → VERIFY, and
//! ROLLBACK when APPLY or VERIFY fails.
//!
//! A transaction is kept as a JSON object (`serde_json::Value`), the same shape
//! the Python ABT writes. In C# terms it's like working with a `JObject`.

use std::path::Path;

use abora_core::ui;
use serde_json::{json, Value};

use crate::error::{abt, Result};
use crate::snapshot::{restore, snapshot};
use crate::state::{
    clear_pending, generation_number, log_phase, new_id, now, resolve, save, state_dir,
    system_profile, text, tx_dir,
};
use crate::system::{failed_units, generation, run_command, running_system};

/// Units that fail on their own while a system switches (the switch restarts them).
const VERIFY_IGNORE_UNITS: [&str; 1] = ["nixos-rebuild-switch-to-configuration.service"];

/// `shlex.join` from Python: a command as one line that a shell would split back the same way.
fn join(argv: &[String]) -> String {
    shlex::try_join(argv.iter().map(String::as_str)).unwrap_or_else(|_| argv.join(" "))
}

/// PLAN and SNAPSHOT: record the system as it is now, and copy the config dir.
pub fn begin(name: &str, config: Option<&str>) -> Result<Value> {
    let config = config.map(|path| resolve(Path::new(path)));
    let user = std::env::var("SUDO_USER")
        .ok()
        .filter(|user| !user.is_empty())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default();
    let mut tx = json!({
        "id": new_id(),
        "name": name,
        "config": config,
        "state": "open",
        "user": user,
        "started": now(),
        "before": {
            "generation": generation(),
            "running": running_system(),
            "failed_units": failed_units(),
        },
    });
    save(&tx)?;
    let detail = format!(
        "{name} (generation {})",
        generation_number(&tx["before"]["generation"])
    );
    log_phase(&mut tx, "PLAN", "ok", &detail)?;

    match config {
        Some(config) => {
            let config_path = Path::new(&config);
            if !config_path.is_dir() {
                tx["state"] = json!("rejected");
                let message = format!("config directory {config} doesn't exist");
                log_phase(&mut tx, "SNAPSHOT", "fail", &message)?;
                return abt(message);
            }
            let files = snapshot(config_path, &tx_dir(text(&tx, "id"))?.join("config.tar.gz"))?;
            tx["snapshot"] = json!("config.tar.gz");
            log_phase(
                &mut tx,
                "SNAPSHOT",
                "ok",
                &format!("{files} file(s) from {config}"),
            )?;
        }
        None => log_phase(
            &mut tx,
            "SNAPSHOT",
            "skip",
            "no config directory to snapshot",
        )?,
    }
    Ok(tx)
}

/// Put the config back from the snapshot and switch back to the generation from
/// PLAN. Returns false if any part of that failed.
pub fn rollback(tx: &mut Value, reason: &str) -> Result<bool> {
    log_phase(tx, "ROLLBACK", "start", reason)?;
    let mut ok = true;
    clear_pending(tx);

    let config = tx.get("config").and_then(Value::as_str).map(str::to_string);
    let snapshot_name = tx
        .get("snapshot")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let (Some(config), Some(snapshot_name)) = (config, snapshot_name) {
        let directory = tx_dir(text(tx, "id"))?;
        // Keep the config as it is now, with whatever edits made it fail, so they
        // can be fixed instead of retyped (restore-edits).
        match snapshot(Path::new(&config), &directory.join("edits.tar.gz")) {
            Ok(_) => tx["edits"] = json!("edits.tar.gz"),
            Err(error) => ui::warning(&format!("couldn't keep a copy of the edits: {error}")),
        }
        match restore(Path::new(&config), &directory.join(&snapshot_name)) {
            Ok(()) => log_phase(
                tx,
                "ROLLBACK",
                "ok",
                &format!("config restored in {config}"),
            )?,
            Err(error) => {
                log_phase(
                    tx,
                    "ROLLBACK",
                    "fail",
                    &format!("couldn't restore the config: {error}"),
                )?;
                ok = false;
            }
        }
    }

    let before = tx["before"]["generation"].clone();
    let before_path = text(&before, "path");
    let before_running = text(&tx["before"], "running").to_string();
    let now_generation = generation();
    let now_path = text(&now_generation, "path");
    // Switch back if the profile moved to a new generation, or if the profile
    // didn't move but a different system is running.
    let profile_moved = !now_path.is_empty() && now_path != before_path;
    let running_changed = !before_running.is_empty() && running_system() != before_running;
    if !before_path.is_empty() && (profile_moved || running_changed) {
        ok = switch_to(&before) && ok;
    } else {
        log_phase(tx, "ROLLBACK", "skip", "the running system never changed")?;
    }

    tx["state"] = json!(if ok { "rolled-back" } else { "rollback-failed" });
    save(tx)?;
    if !ok {
        ui::error("The rollback didn't finish. The previous system is still in the boot menu:");
        ui::dim_line(&format!(
            "  reboot and pick generation {}, or run: sudo nixos-rebuild switch --rollback",
            generation_number(&before)
        ));
    }
    if tx.get("edits").is_some() {
        ui::dim_line(&format!(
            "Your edits are kept. Put them back to fix and retry: anix undo --keep-edits {}",
            text(tx, "id")
        ));
    }
    Ok(ok)
}

/// Point the system profile back at `before` and activate it, like
/// `nixos-rebuild switch --rollback`.
fn switch_to(before: &Value) -> bool {
    let nix_env = std::env::var("ABT_NIX_ENV")
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "nix-env".to_string());
    let number = generation_number(before);
    if let Some(n) = before.get("number").and_then(Value::as_i64) {
        let profile = system_profile().to_string_lossy().into_owned();
        let argv = [
            nix_env,
            "-p".into(),
            profile,
            "--switch-generation".into(),
            n.to_string(),
        ];
        if run_command(&argv, "nix-env") != 0 {
            ui::error(&format!("couldn't make generation {n} current again"));
            return false;
        }
    }
    let activate = Path::new(text(before, "path"))
        .join("bin")
        .join("switch-to-configuration");
    let argv = [
        activate.to_string_lossy().into_owned(),
        "switch".to_string(),
    ];
    if run_command(&argv, "switch-to-configuration") != 0 {
        ui::error(&format!("couldn't activate generation {number}"));
        return false;
    }
    ui::success(&format!("ROLLBACK  back on generation {number}"));
    true
}

/// VALIDATE, APPLY and VERIFY. Returns the exit status: 0 committed, 1 failed.
pub fn commit(
    tx: &mut Value,
    command: &[String],
    validate: &[String],
    verify: &[Vec<String>],
) -> Result<i32> {
    if text(tx, "state") != "open" {
        return abt(format!(
            "transaction {} is {}, not open",
            text(tx, "id"),
            text(tx, "state")
        ));
    }
    tx["command"] = json!(command);
    tx["validate"] = json!(validate);
    tx["verify"] = json!(verify);
    save(tx)?;

    if validate.is_empty() {
        log_phase(tx, "VALIDATE", "skip", "no check given")?;
    } else {
        log_phase(tx, "VALIDATE", "start", &join(validate))?;
        if run_command(validate, "validate") != 0 {
            log_phase(
                tx,
                "VALIDATE",
                "fail",
                "the check failed; nothing was applied",
            )?;
            let restored = if tx.get("snapshot").is_some() {
                rollback(tx, "validation failed")?
            } else {
                true
            };
            tx["state"] = json!(if restored {
                "rejected"
            } else {
                "rollback-failed"
            });
            save(tx)?;
            return Ok(1);
        }
        log_phase(tx, "VALIDATE", "ok", "")?;
    }

    log_phase(tx, "APPLY", "start", &join(command))?;
    let status = run_command(command, "apply");
    if status != 0 {
        log_phase(tx, "APPLY", "fail", &format!("exit {status}"))?;
        rollback(tx, "the change failed")?;
        return Ok(1);
    }
    log_phase(tx, "APPLY", "ok", "")?;

    let problems = verify_change(tx, verify);
    if !problems.is_empty() {
        for problem in &problems {
            log_phase(tx, "VERIFY", "fail", problem)?;
        }
        rollback(tx, "verification failed")?;
        return Ok(1);
    }
    let detail = format!("generation {} is running", generation_number(&generation()));
    log_phase(tx, "VERIFY", "ok", &detail)?;
    tx["state"] = json!("committed");
    clear_pending(tx);
    tx["after"] = json!({"generation": generation(), "running": running_system()});
    tx["finished"] = json!(now());
    save(tx)?;
    Ok(0)
}

/// What's wrong after APPLY, if anything.
fn verify_change(tx: &Value, verify: &[Vec<String>]) -> Vec<String> {
    let mut problems = Vec::new();
    let now_generation = generation();
    let now_path = text(&now_generation, "path");
    let running = running_system();
    let before_path = text(&tx["before"]["generation"], "path");

    // A switch makes the new generation current and running. (A build/boot/test
    // that doesn't, or a change that didn't touch the system at all, leaves both
    // where they were, which is fine.)
    if !now_path.is_empty() && now_path != before_path && !running.is_empty() && running != now_path
    {
        let command: Vec<&str> = tx["command"]
            .as_array()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if command.is_empty() || !command.contains(&"boot") {
            problems.push("the new generation was built but isn't the one running".to_string());
        }
    }

    let failed_before: Vec<&str> = tx["before"]["failed_units"]
        .as_array()
        .map(|items| items.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let new_failures: Vec<String> = failed_units()
        .into_iter()
        .filter(|unit| !failed_before.contains(&unit.as_str()))
        .filter(|unit| !VERIFY_IGNORE_UNITS.contains(&unit.as_str()))
        .collect();
    if !new_failures.is_empty() {
        problems.push(format!(
            "newly failed service(s): {}",
            new_failures.join(", ")
        ));
    }

    for check in verify {
        if run_command(check, "verify") != 0 {
            problems.push(format!("check failed: {}", join(check)));
        }
    }
    problems
}

pub fn restore_edits(tx: &mut Value) -> Result<i32> {
    let edits = text(tx, "edits").to_string();
    let config = text(tx, "config").to_string();
    if edits.is_empty() || config.is_empty() {
        return abt(format!(
            "transaction {} has no kept edits (only a rolled-back one with a config does)",
            text(tx, "id")
        ));
    }
    restore(Path::new(&config), &tx_dir(text(tx, "id"))?.join(&edits))?;
    ui::success(&format!(
        "Edits from {} are back in {config}. Fix what failed, then apply again.",
        text(tx, "id")
    ));
    tx["edits_restored"] = json!(now());
    save(tx)?;
    Ok(0)
}

pub fn abort(tx: &mut Value) -> Result<i32> {
    if text(tx, "state") != "open" {
        return abt(format!(
            "transaction {} is {}, not open",
            text(tx, "id"),
            text(tx, "state")
        ));
    }
    let ok = rollback(tx, "aborted before anything was applied")?;
    tx["state"] = json!(if ok { "aborted" } else { "rollback-failed" });
    save(tx)?;
    Ok(if ok { 0 } else { 1 })
}

pub fn undo(tx: &mut Value) -> Result<i32> {
    if text(tx, "state") != "committed" {
        return abt(format!(
            "only a committed transaction can be undone; {} is {}",
            text(tx, "id"),
            text(tx, "state")
        ));
    }
    let reason = format!("undoing {}", text(tx, "name"));
    let ok = rollback(tx, &reason)?;
    tx["state"] = json!(if ok { "undone" } else { "rollback-failed" });
    save(tx)?;
    Ok(if ok { 0 } else { 1 })
}

/// Every transaction, newest first.
pub fn transactions() -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(state_dir()) else {
        return Vec::new();
    };
    let mut directories: Vec<_> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    directories.sort();
    directories.reverse();
    directories
        .iter()
        .filter_map(|directory| std::fs::read_to_string(directory.join("transaction.json")).ok())
        .filter_map(|text| serde_json::from_str(&text).ok())
        .collect()
}
