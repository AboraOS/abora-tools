//! Snapshots of the config folder with Git (`anix save`, and the snapshot
//! offered before a switch), the check for secrets before saving, and
//! anix's own settings file (`anix config`). Ported from anix.sh.

use std::env;
use std::fs;
use std::path::Path;
use std::process::{exit, Command};

use abora_core::ui;

use crate::commands::confirm;
use crate::config::Config;
use crate::system::{self, as_root, effective_uid, have, no_sudo, run_or_exit};

fn git_as_user(config: &Config, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command.arg("-C").arg(&config.dir).args(args);
    command
}

fn git_as_root(config: &Config, args: &[&str]) -> Command {
    let mut all = vec!["-C".to_string(), config.dir_text()];
    for arg in args {
        all.push(arg.to_string());
    }
    as_root("git", &all)
}

/// Whether the config folder is a Git repository. Asks as root too, since Git
/// refuses a root-owned /etc/nixos for an ordinary user: without a password
/// prompt (`sudo -n`) normally, or prompting when `privileged`.
pub fn is_repo(config: &Config, privileged: bool) -> bool {
    if !have("git") || !config.dir.is_dir() {
        return false;
    }
    let check = ["rev-parse", "--is-inside-work-tree"];
    if system::quietly_succeeds(&mut git_as_user(config, &check)) {
        return true;
    }
    if no_sudo() || effective_uid() == Some(0) {
        return false;
    }
    let sudo = env::var("ANIX_SUDO_BIN")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "sudo".into());
    if !have(&sudo) {
        return false;
    }
    let mut command = Command::new(&sudo);
    if !privileged {
        command.arg("-n");
    }
    command.arg("git").arg("-C").arg(&config.dir).args(check);
    system::quietly_succeeds(&mut command)
}

/// Whether the snapshot repo has changes not saved yet.
pub fn is_dirty(config: &Config) -> bool {
    if !is_repo(config, false) {
        return false;
    }
    let args = ["status", "--porcelain"];
    let output = system::output_if_ok(&mut git_as_user(config, &args))
        .or_else(|| system::output_if_ok(&mut git_as_root(config, &args)))
        .unwrap_or_default();
    !output.is_empty()
}

pub fn branch_name(config: &Config) -> String {
    if !is_repo(config, false) {
        return "none".into();
    }
    let output = system::output_if_ok(&mut git_as_user(config, &["branch", "--show-current"]))
        .unwrap_or_default();
    if output == "\n" {
        return "detached".into();
    }
    output.trim_end_matches('\n').to_string()
}

pub fn snapshot_count(config: &Config) -> String {
    if !is_repo(config, false) {
        return "0".into();
    }
    match system::output_if_ok(&mut git_as_user(config, &["rev-list", "--count", "HEAD"])) {
        Some(output) => output.trim_end_matches('\n').to_string(),
        None => "0".into(),
    }
}

pub fn ensure_repo(config: &Config) {
    system::require("git");
    if !config.dir.is_dir() {
        run_or_exit(&mut as_root(
            "mkdir",
            &["-p".to_string(), config.dir_text()],
        ));
    }
    if is_repo(config, true) {
        return;
    }
    ui::warning(&format!("{} is not a Git repo yet.", config.dir_text()));
    if confirm("Initialize a local Git repo for ANIX snapshots?", true) {
        let mut init = git_as_root(config, &["-c", "init.defaultBranch=main", "init"]);
        init.stdout(std::process::Stdio::null());
        run_or_exit(&mut init);
    } else {
        ui::error("Snapshot cancelled.");
        exit(1);
    }
}

/// Words that suggest a secret: api_key, token, secret, password, passwd,
/// then optional spaces and `:` or `=`. Lowercase only, like the grep it
/// replaces (`-RInE` has no `-i`).
fn looks_like_secret(line: &str) -> bool {
    let bytes = line.as_bytes();
    let words: [&[u8]; 7] = [
        b"apikey",
        b"api_key",
        b"api-key",
        b"token",
        b"secret",
        b"password",
        b"passwd",
    ];
    for start in 0..bytes.len() {
        for word in words {
            if bytes[start..].starts_with(word) {
                let mut at = start + word.len();
                while at < bytes.len() && matches!(bytes[at], b' ' | b'\t' | b'\r' | 0x0b | 0x0c) {
                    at += 1;
                }
                if at < bytes.len() && matches!(bytes[at], b':' | b'=') {
                    return true;
                }
            }
        }
    }
    false
}

/// `grep -RInE <secret words> <dir>`: text files only, .git and .anix folders
/// and *.lock files skipped, symlinks inside not followed.
fn find_secret_lines(dir: &Path, found: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            if name != ".git" && name != ".anix" {
                find_secret_lines(&path, found);
            }
            continue;
        }
        if !kind.is_file() || name.ends_with(".lock") {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        for (number, line) in text.lines().enumerate() {
            if looks_like_secret(line) {
                found.push(format!("{}:{}:{line}", path.display(), number + 1));
            }
        }
    }
}

/// Warn about lines that look like secrets before they go into a snapshot.
/// Returns whether to go on.
fn warn_possible_secrets(config: &Config) -> bool {
    if !config.dir.is_dir() {
        return true;
    }
    let mut found = Vec::new();
    find_secret_lines(&config.dir, &mut found);
    // $config_dir/abora is Abora's own tree, rewritten by every update.
    let dir_text = config.dir_text();
    let own_tree = format!("{}/abora/", dir_text.trim_end_matches('/'));
    let matches: Vec<String> = found
        .into_iter()
        .filter(|line| !line.contains(&own_tree))
        .take(8)
        .collect();
    if matches.is_empty() {
        return true;
    }
    ui::warning("Possible secret found in your Nix config.");
    ui::dim_line("Move real secrets to sops-nix or agenix before saving snapshots.");
    for line in &matches {
        ui::line(format!("    {line}"));
    }
    ui::blank();
    confirm("Continue with the local snapshot anyway?", false)
}

/// `anix save [message]`: commit the config folder.
pub fn save(config: &Config, message: Option<&str>) {
    let message = message
        .filter(|m| !m.is_empty())
        .unwrap_or("anix: local config snapshot");
    ensure_repo(config);
    if !warn_possible_secrets(config) {
        ui::error("Snapshot cancelled.");
        exit(1);
    }
    run_or_exit(&mut git_as_root(config, &["add", "-A"]));
    if system::run(&mut git_as_root(config, &["diff", "--cached", "--quiet"])) == 0 {
        ui::warning("No config changes to snapshot.");
        ui::blank();
        return;
    }
    let name = env::var("ANIX_GIT_USER_NAME")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "ANIX".into());
    let email = env::var("ANIX_GIT_USER_EMAIL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "anix@localhost".into());
    let user_name = format!("user.name={name}");
    let user_email = format!("user.email={email}");
    let mut commit = git_as_root(
        config,
        &["-c", &user_name, "-c", &user_email, "commit", "-m", message],
    );
    commit.stdout(std::process::Stdio::null());
    run_or_exit(&mut commit);

    ui::success(&format!("Saved local snapshot: {message}"));
    if system::is_yes(Some(tool_setting(config, "snapshots.push", "false"))) {
        ui::step("Pushing snapshot because snapshots.push is true");
        run_or_exit(&mut git_as_root(config, &["push"]));
    } else {
        ui::dim_line(
            "Snapshot stayed local. Enable pushing with: anix config set snapshots.push true",
        );
    }
    ui::blank();
}

/// Before a switch: offer a snapshot when there's no history yet, or unsaved changes.
pub fn maybe_snapshot(config: &Config, message: &str) {
    if !is_repo(config, true) {
        if !config.dir.is_dir() {
            return;
        }
        ui::warning(&format!(
            "No local snapshot history exists for {}.",
            config.dir_text()
        ));
        if confirm("Create a snapshot before switching?", true) {
            save(config, Some(message));
        } else {
            ui::warning("Continuing without a snapshot.");
            ui::blank();
        }
        return;
    }
    if !is_dirty(config) {
        return;
    }
    ui::warning("You have unsaved local changes.");
    if confirm("Save snapshot before switching?", true) {
        save(config, Some(message));
    } else {
        ui::warning("Continuing without a snapshot.");
        ui::blank();
    }
}

// ── anix's own settings (anix config) ─────────────────────────────────────────

/// What follows `<key> =` on a `key=value` line (anix.sh's anix_config_get sed).
fn tool_line_value(line: &str, key: &str) -> Option<String> {
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');
    let rest = line.trim_start_matches(space).strip_prefix(key)?;
    let rest = rest.trim_start_matches(space).strip_prefix('=')?;
    let value = rest.trim_start_matches(space);
    if !value.is_empty() {
        return Some(value.to_string());
    }
    // `(.+)` takes back one space when only spaces are left.
    rest.chars().last().map(|c| c.to_string())
}

/// A setting from anix's own config file: the fallback when there's no file,
/// "" when the file doesn't have it (like anix.sh).
pub fn tool_setting(config: &Config, key: &str, fallback: &str) -> String {
    let Ok(text) = fs::read_to_string(&config.tool_config) else {
        return fallback.into();
    };
    for line in text.lines() {
        if let Some(value) = tool_line_value(line, key) {
            return value;
        }
    }
    String::new()
}

pub fn set_tool_setting(config: &Config, key: &str, value: &str) {
    system::need_root();
    if let Err(error) = fs::create_dir_all(&config.state_dir) {
        ui::error(&format!(
            "Can't create {}: {error}",
            config.state_dir.display()
        ));
        exit(1);
    }
    let old = fs::read_to_string(&config.tool_config).ok();
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');
    let has_key = |line: &str| {
        line.trim_start_matches(space)
            .strip_prefix(key)
            .is_some_and(|rest| rest.trim_start_matches(space).starts_with('='))
    };
    let text = match old {
        Some(old) if old.lines().any(has_key) => {
            let mut out = String::new();
            for piece in old.split_inclusive('\n') {
                let (line, newline) = match piece.strip_suffix('\n') {
                    Some(line) => (line, "\n"),
                    None => (piece, ""),
                };
                if has_key(line) {
                    // Keep everything up to the value: spaces, key, "=", spaces.
                    let equals = line.find('=').unwrap_or(line.len());
                    let after = &line[equals + 1..];
                    let spaces = after.len() - after.trim_start_matches(space).len();
                    out.push_str(&line[..equals + 1 + spaces]);
                    out.push_str(value);
                } else {
                    out.push_str(line);
                }
                out.push_str(newline);
            }
            out
        }
        Some(old) => format!("{old}{key}={value}\n"),
        None => format!("{key}={value}\n"),
    };
    if let Err(error) = fs::write(&config.tool_config, text) {
        ui::error(&format!(
            "Can't write {}: {error}",
            config.tool_config.display()
        ));
        exit(1);
    }
}

/// `anix config [show|set <key> <value>]` for anix's own settings.
pub fn tool_config(config: &Config, args: &[String]) {
    let command = args.first().map(String::as_str).unwrap_or("show");
    let key = args.get(1).map(String::as_str).unwrap_or("");
    let value = args.get(2).map(String::as_str).unwrap_or("");
    match command {
        "show" | "" => {
            ui::banner("ANIX Config", &config.tool_config.display().to_string());
            ui::card_start("Tool Settings");
            ui::kv(
                "snapshots.push",
                &tool_setting(config, "snapshots.push", "false"),
            );
            ui::card_end();
            ui::blank();
        }
        "set" => {
            if key.is_empty() || value.is_empty() {
                ui::error("Usage: anix config set <key> <value>");
                exit(1);
            }
            let value = match key {
                "snapshots.push" => {
                    let yes = system::is_yes(Some(value.to_string()));
                    if !yes && !matches!(value, "false" | "no" | "off" | "0") {
                        ui::error("snapshots.push must be true or false.");
                        exit(1);
                    }
                    if yes {
                        "true"
                    } else {
                        "false"
                    }
                }
                _ => {
                    ui::error(&format!("Unknown ANIX config key: {key}"));
                    ui::dim_line("Known keys: snapshots.push");
                    exit(1);
                }
            };
            set_tool_setting(config, key, value);
            ui::success(&format!("'{key}' set to '{value}'"));
            ui::blank();
        }
        _ => {
            ui::error(&format!("Unknown config command: {command}"));
            exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_words() {
        assert!(looks_like_secret("  api_key = \"x\";"));
        assert!(!looks_like_secret("PASSWORD: hunter2"));
        assert!(looks_like_secret("token="));
        assert!(!looks_like_secret("tokens are fine"));
        assert!(!looks_like_secret("password"));
    }

    #[test]
    fn tool_values() {
        assert_eq!(
            tool_line_value("snapshots.push=true", "snapshots.push").as_deref(),
            Some("true")
        );
        assert_eq!(
            tool_line_value("  snapshots.push =  no ", "snapshots.push").as_deref(),
            Some("no ")
        );
        assert_eq!(tool_line_value("snapshots.push=", "snapshots.push"), None);
        assert_eq!(
            tool_line_value("snapshots.push=  ", "snapshots.push").as_deref(),
            Some(" ")
        );
        assert_eq!(tool_line_value("other=1", "snapshots.push"), None);
    }
}
