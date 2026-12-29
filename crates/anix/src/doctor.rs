//! `anix doctor` (checks of the Nix/Abora management layer) and `anix nixos`
//! (which NixOS release the system follows). Ported from anix.sh.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

use abora_core::ui;

use crate::checks;
use crate::commands::confirm;
use crate::config::Config;
use crate::git;
use crate::rebuild;
use crate::system::{self, as_root, have};

// ── anix doctor ───────────────────────────────────────────────────────────────

/// The first file within two levels of `dir` this user can't read (like
/// `find -maxdepth 2 -type f ! -readable -print -quit`).
fn first_unreadable(dir: &Path, depth: u32) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_file() && fs::File::open(&path).is_err() {
            return Some(path);
        }
        if kind.is_dir() && depth < 2 {
            if let Some(found) = first_unreadable(&path, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

struct Tally {
    failures: u32,
    warnings: u32,
}

impl Tally {
    fn ok(&self, label: &str) {
        ui::success(label);
    }
    fn warn(&mut self, label: &str) {
        ui::warning(label);
        self.warnings += 1;
    }
    fn fail(&mut self, label: &str) {
        ui::error(label);
        self.failures += 1;
    }
}

/// `anix doctor [--fix]`. Abora's own, bigger doctor (abora.sh) takes over
/// when it's installed, unless --fix or ANIX_DOCTOR_LAYER_ONLY asks for this one.
pub fn doctor(config: &Config, args: &[String], hand_to_abora: impl Fn()) {
    let first = args.first().map(String::as_str).unwrap_or("");
    let layer_only = system::env_is_yes("ANIX_DOCTOR_LAYER_ONLY");
    if !(layer_only || first == "--fix" || first == "--repair" || !crate::abora_backend_exists()) {
        hand_to_abora();
    }

    let mut fix = false;
    for option in args {
        if option == "--fix" || option == "--repair" {
            fix = true;
        } else {
            ui::error(&format!("Unknown doctor option: {option}"));
            exit(1);
        }
    }
    let mut tally = Tally {
        failures: 0,
        warnings: 0,
    };
    let dir = config.dir_text();

    ui::banner("ANIX Doctor", "Checking the Nix/Abora management layer.");

    if have("nix") {
        tally.ok("nix command is available");
    } else {
        tally.fail("nix command is missing");
    }
    if have("nixos-rebuild") {
        tally.ok("nixos-rebuild is available");
    } else {
        tally.fail("nixos-rebuild is missing");
    }

    if config.dir.is_dir() {
        tally.ok(&format!("config directory exists: {dir}"));
    } else if fix {
        system::run_or_exit(&mut as_root("mkdir", &["-p", dir.as_str()]));
        tally.ok(&format!("created config directory: {dir}"));
    } else {
        tally.fail(&format!("config directory is missing: {dir}"));
    }

    if config.dir.join("flake.nix").is_file() {
        tally.ok("flake.nix exists");
        let unreadable = first_unreadable(&config.dir, 1);
        let is_root = system::effective_uid() == Some(0);
        if let Some(file) = unreadable.filter(|_| !is_root) {
            // Nix copies the whole directory to evaluate it, so one root-only file
            // (abora-local.nix holds the password hash) fails it for a normal user.
            tally.warn(&format!(
                "flake not evaluated: {} is readable by root only; run with sudo to check it",
                file.display()
            ));
        } else {
            let mut show = Command::new("nix");
            show.args([
                "--extra-experimental-features",
                "nix-command flakes",
                "flake",
                "show",
            ])
            .arg("--no-write-lock-file")
            .arg(&config.dir);
            if have("nix") && system::quietly_succeeds(&mut show) {
                tally.ok("flake outputs evaluate");
            } else {
                tally.fail("flake outputs do not evaluate");
            }
        }
    } else {
        tally.warn(&format!("no flake.nix found in {dir}"));
    }

    if git::is_repo(config, false) {
        tally.ok("config directory is a Git repo");
        if git::is_dirty(config) {
            tally.warn("config repo has unsaved changes");
        } else {
            tally.ok("config repo is clean");
        }
    } else if fix {
        git::ensure_repo(config);
        tally.ok("initialized config Git repo");
    } else {
        tally.warn("config directory is not a Git repo; snapshots will initialize one");
    }

    if config.anix_file.is_file() {
        tally.ok(&format!("ANIX config exists: {}", config.anix_file_text()));
        if rebuild::preflight(config, false) {
            tally.ok("ANIX config preflight passed");
        } else {
            tally.fail("ANIX config preflight failed");
        }
        if let Some(desktop) = config.read_anix_option("desktop") {
            if checks::DESKTOPS.contains(&desktop.as_str()) {
                tally.ok(&format!("ANIX desktop is valid: {desktop}"));
            } else {
                tally.fail(&format!("ANIX desktop is invalid: {desktop}"));
            }
        }
    } else if fix {
        config.ensure_anix_file();
        tally.ok(&format!("created ANIX config: {}", config.anix_file_text()));
    } else {
        tally.warn("ANIX config does not exist yet; run 'anix init'");
    }

    if Path::new("/nix/var/nix/profiles/system").exists() {
        tally.ok("system generation profile exists");
    } else {
        tally.warn("system generation profile was not found");
    }

    ui::blank();
    if tally.failures > 0 {
        ui::error(&format!(
            "Doctor found {} problem(s) and {} warning(s).",
            tally.failures, tally.warnings
        ));
        exit(1);
    }
    if tally.warnings > 0 {
        ui::warning(&format!("Doctor found {} warning(s).", tally.warnings));
    } else {
        ui::success("Doctor found no problems.");
    }
    ui::blank();
}

// ── anix nixos ────────────────────────────────────────────────────────────────

const NIXOS_USAGE: &str = "Usage:
  anix nixos                 show which NixOS release this system follows
  anix nixos stable          follow the stable release (steadier)
  anix nixos unstable        follow nixos-unstable (rolling, newest software)

Switching edits the nixpkgs input of /etc/nixos/flake.nix and relocks it; then
`anix apply` rebuilds, with a rollback if the new system fails.
";

const NIXPKGS_LINE_START: &str = "inputs.nixpkgs.url = \"github:NixOS/nixpkgs/";

fn describe(branch: &str) -> String {
    if branch == "nixos-unstable" {
        "unstable (rolling, newest software)".into()
    } else if let Some(version) = branch.strip_prefix("nixos-") {
        format!("stable {version} (security and bug fixes only)")
    } else {
        branch.into()
    }
}

/// For a `inputs.nixpkgs.url = "github:NixOS/nixpkgs/<branch>";` line: the
/// text before the branch, the branch, and the text from its closing quote.
fn split_nixpkgs_line(line: &str) -> Option<(String, String, String)> {
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');
    let indent_len = line.len() - line.trim_start_matches(space).len();
    let rest = line[indent_len..].strip_prefix(NIXPKGS_LINE_START)?;
    let quote = rest.find('"')?;
    if !rest[quote..].starts_with("\";") {
        return None;
    }
    let head = format!("{}{NIXPKGS_LINE_START}", &line[..indent_len]);
    Some((head, rest[..quote].to_string(), rest[quote..].to_string()))
}

fn flake_branch(text: &str) -> Option<String> {
    text.lines()
        .find_map(split_nixpkgs_line)
        .map(|(_, branch, _)| branch)
}

fn two_digits_dot_two_digits(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 5
        && bytes[0].is_ascii_digit()
        && bytes[1].is_ascii_digit()
        && bytes[2] == b'.'
        && bytes[3].is_ascii_digit()
        && bytes[4].is_ascii_digit()
}

/// The stable release this Abora names (`nixos-YY.MM`), if any.
fn stable_branch() -> Option<String> {
    let file =
        env::var("ANIX_NIXOS_STABLE_FILE").unwrap_or_else(|_| "/etc/abora/nixos-stable".into());
    let text = fs::read_to_string(file).ok()?;
    let branch: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let version = branch.strip_prefix("nixos-")?;
    if two_digits_dot_two_digits(version) {
        Some(branch)
    } else {
        None
    }
}

fn is_known_branch(branch: &str) -> bool {
    match branch.strip_prefix("nixos-") {
        Some("unstable") => true,
        Some(version) => two_digits_dot_two_digits(version),
        None => false,
    }
}

fn install_file(source: &Path, destination: &Path) {
    let words = [
        "-m".to_string(),
        "0644".into(),
        source.display().to_string(),
        destination.display().to_string(),
    ];
    system::run_or_exit(&mut as_root("install", &words));
}

/// `anix nixos [status|stable|unstable]`.
pub fn nixos(config: &Config, args: &[String]) {
    let action = args.first().map(String::as_str).unwrap_or("status");
    match action {
        "status" | "" | "stable" | "unstable" => {}
        "help" | "--help" | "-h" => {
            print!("{NIXOS_USAGE}");
            return;
        }
        _ => {
            ui::error(&format!("Unknown release: {action}"));
            print!("{NIXOS_USAGE}");
            exit(1);
        }
    }
    let flake = config.dir.join("flake.nix");
    let Ok(flake_text) = fs::read_to_string(&flake) else {
        ui::error(&format!("No flake.nix in {}.", config.dir_text()));
        exit(1);
    };
    let current = flake_branch(&flake_text).unwrap_or_default();
    let stable = stable_branch().unwrap_or_default();
    let or = |value: &str, fallback: &str| {
        if value.is_empty() {
            fallback.to_string()
        } else {
            value.to_string()
        }
    };

    if action == "status" || action.is_empty() {
        ui::banner("NixOS release", "Which package set this system follows.");
        ui::card_start("Release");
        ui::kv("following", &describe(&or(&current, "unknown")));
        ui::kv("branch", &or(&current, "unknown"));
        ui::kv("stable is", &or(&stable, "not named by this Abora release"));
        ui::card_end();
        ui::dim_line("Switch with: anix nixos stable | anix nixos unstable");
        ui::blank();
        return;
    }

    let flake_shown = flake.display().to_string();
    if !flake_text.contains("description = \"Abora installed system\";") {
        ui::error("This flake.nix wasn't written by Abora, so ANIX won't edit it.");
        ui::dim_line(&format!(
            "Change the nixpkgs input in {flake_shown} yourself, then run: anix apply"
        ));
        exit(1);
    }
    if !is_known_branch(&current) {
        ui::error(&format!(
            "Couldn't read the nixpkgs branch from {flake_shown}."
        ));
        exit(1);
    }
    let target = if action == "stable" {
        if stable.is_empty() {
            ui::error("This Abora release doesn't name a stable NixOS release.");
            exit(1);
        }
        stable.clone()
    } else {
        "nixos-unstable".to_string()
    };
    if current == target {
        ui::success(&format!("Already following {}.", describe(&target)));
        ui::blank();
        return;
    }

    ui::banner(
        "NixOS release",
        &format!("{} -> {}", describe(&current), describe(&target)),
    );
    let mut default_yes = true;
    if action == "stable" {
        ui::warning("Stable has older software than unstable, so this moves some packages back.");
        ui::dim_line("Your files and settings stay. Programs that already upgraded their data may not read it.");
        ui::dim_line(
            "A failed rebuild rolls back on its own; the old generation stays in the boot menu.",
        );
        default_yes = false;
    }
    if !confirm(&format!("Switch to {}?", describe(&target)), default_yes) {
        ui::dim_line("Left as it was.");
        exit(0);
    }
    system::require(&config.nix_bin);

    // The new flake.nix: every nixpkgs line pointed at the target branch.
    let mut new_text = String::new();
    for piece in flake_text.split_inclusive('\n') {
        let (line, newline) = match piece.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (piece, ""),
        };
        match split_nixpkgs_line(line) {
            Some((head, _, tail)) => new_text.push_str(&format!("{head}{target}{tail}")),
            None => new_text.push_str(line),
        }
        new_text.push_str(newline);
    }
    if flake_branch(&new_text).as_deref() != Some(target.as_str()) {
        ui::error(&format!("Couldn't edit the nixpkgs line of {flake_shown}."));
        exit(1);
    }

    let release_note = config.dir.join("abora/nixos-release");
    let lock = config.dir.join("flake.lock");
    let temp_with = |text: &str| {
        let path = system::temp_file("tmp", "");
        if let Err(error) = fs::write(&path, text) {
            ui::error(&format!("Can't write {}: {error}", path.display()));
            exit(1);
        }
        path
    };
    let new_flake = temp_with(&new_text);
    let new_note = temp_with(&format!("{target}\n"));
    let saved_flake = temp_with(&flake_text);
    let saved_lock = fs::read(&lock).ok().map(|bytes| {
        let path = system::temp_file("tmp", "");
        let _ = fs::write(&path, bytes);
        path
    });
    let saved_note = fs::read(&release_note).ok().map(|bytes| {
        let path = system::temp_file("tmp", "");
        let _ = fs::write(&path, bytes);
        path
    });
    let clean_up = || {
        for path in [
            Some(&new_flake),
            Some(&new_note),
            Some(&saved_flake),
            saved_lock.as_ref(),
            saved_note.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = fs::remove_file(path);
        }
    };

    install_file(&new_flake, &flake);
    let abora_dir = config.dir.join("abora").display().to_string();
    system::run_or_exit(&mut as_root("mkdir", &["-p", abora_dir.as_str()]));
    install_file(&new_note, &release_note);
    ui::step(&format!("Resolving {target} (needs internet)"));
    let mut update = as_root(
        &config.nix_bin,
        &[
            "--extra-experimental-features",
            "nix-command flakes",
            "flake",
            "update",
            "nixpkgs",
            "--flake",
        ],
    );
    update.arg(&config.dir);
    if system::run(&mut update) != 0 {
        ui::error(&format!(
            "Couldn't resolve {target}. Putting everything back."
        ));
        install_file(&saved_flake, &flake);
        if let Some(saved) = &saved_lock {
            install_file(saved, &lock);
        }
        match &saved_note {
            Some(saved) => install_file(saved, &release_note),
            None => {
                let note = release_note.display().to_string();
                system::run_or_exit(&mut as_root("rm", &["-f", note.as_str()]));
            }
        }
        clean_up();
        exit(1);
    }
    clean_up();
    ui::success(&format!("Now following {}.", describe(&target)));
    ui::dim_line("Run 'anix apply' to rebuild with it.");
    ui::blank();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nixpkgs_lines() {
        let line = "  inputs.nixpkgs.url = \"github:NixOS/nixpkgs/nixos-25.11\"; # pinned";
        let (head, branch, tail) = split_nixpkgs_line(line).unwrap();
        assert_eq!(branch, "nixos-25.11");
        assert_eq!(format!("{head}{branch}{tail}"), line);
        assert!(split_nixpkgs_line("inputs.nixpkgs.url=\"github:NixOS/nixpkgs/x\";").is_none());
        assert!(is_known_branch("nixos-unstable"));
        assert!(is_known_branch("nixos-25.11"));
        assert!(!is_known_branch("nixos-25.1"));
        assert_eq!(
            describe("nixos-25.11"),
            "stable 25.11 (security and bug fixes only)"
        );
    }
}
