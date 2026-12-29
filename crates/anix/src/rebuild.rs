//! Rebuilding the system: `anix apply`, `test`, `boot`, `switch`,
//! `rollback`, `diff` and `gc`, the checks before an apply, and the
//! plain-English explanation of a failed rebuild. Ported from anix.sh.

use std::fs;
use std::path::Path;
use std::process::exit;

use abora_core::ui;

use crate::checks;
use crate::commands::confirm;
use crate::config::Config;
use crate::git;
use crate::system::{self, as_root, have};

/// Stage the config folder in Git, so a flake build sees new files.
fn stage_for_flake(config: &Config) {
    if !have("git") || !config.dir.is_dir() {
        return;
    }
    let dir = config.dir_text();
    let check = [
        "-C".to_string(),
        dir.clone(),
        "rev-parse".into(),
        "--is-inside-work-tree".into(),
    ];
    if !system::quietly_succeeds(&mut as_root("git", &check)) {
        return;
    }
    let add = ["-C".to_string(), dir, "add".into(), "-A".into()];
    system::quietly_succeeds(&mut as_root("git", &add));
}

/// Lines of `text` holding `needle`, any case when `any_case`.
fn has(text: &str, needle: &str, any_case: bool) -> bool {
    if any_case {
        text.to_lowercase().contains(&needle.to_lowercase())
    } else {
        text.contains(needle)
    }
}

/// The first line saying "The option ... does not exist".
fn unknown_option_line(log: &str) -> Option<String> {
    for line in log.lines() {
        if let Some(at) = line.find("The option ") {
            if line[at + "The option ".len()..].contains(" does not exist") {
                return Some(line.to_string());
            }
        }
    }
    None
}

/// After a failed rebuild: say in one line what went wrong, then the log's tail.
pub fn explain_nix_failure(log_file: &Path) {
    let Ok(bytes) = fs::read(log_file) else {
        return;
    };
    if bytes.is_empty() {
        return;
    }
    let log = String::from_utf8_lossy(&bytes).into_owned();
    let lines: Vec<&str> = log.lines().collect();

    ui::blank();
    ui::error("Nix stopped before applying the config.");
    if let Some(line) = unknown_option_line(&log) {
        ui::warning("Unknown option in your config.");
        ui::line(format!("  {}{line}{}", ui::DIM, ui::NC));
        if log.contains("The option `abora'") {
            ui::dim_line(
                "Use nested options like 'abora.desktop = \"gnome\";', not 'abora = ...'.",
            );
        }
    } else if has(&log, "unfree", true) {
        ui::warning("This looks like an unfree package block.");
        ui::dim_line("ANIX normally sets 'anix.allowUnfree = true;'. Run: anix enable allowUnfree");
        ui::dim_line("Then retry the command. A one-off install (anix package install) follows the same setting.");
    } else if let Some(at) = lines.iter().position(|line| line.contains("syntax error")) {
        ui::warning("This looks like a Nix syntax error.");
        let start = at.saturating_sub(2);
        let end = (at + 4).min(lines.len());
        let mut context: Vec<&str> = lines[start..end].to_vec();
        while context.last().is_some_and(|line| line.is_empty()) {
            context.pop();
        }
        for line in context {
            ui::line(format!("    {line}"));
        }
    } else {
        ui::warning("Last lines from the Nix error:");
        let start = lines.len().saturating_sub(14);
        for line in &lines[start..] {
            ui::line(format!("    {line}"));
        }
    }
    ui::dim_line(&format!("Full log: {}", log_file.display()));
    ui::blank();
}

/// nixos-rebuild for one action, with its errors kept in a log and explained
/// on failure. Returns its exit code. (anix.sh's run_rebuild.)
pub fn run_rebuild(config: &Config, action: &str, target: &str, work_dir: Option<&Path>) -> i32 {
    let log_file = system::temp_file(&format!("anix-{action}"), ".log");
    stage_for_flake(config);
    let mut words: Vec<String> = Vec::new();
    match action {
        "dry-build" | "build" | "test" | "boot" => {
            words.extend([
                "nixos-rebuild".into(),
                action.into(),
                "--flake".into(),
                target.into(),
            ]);
        }
        "switch" => {
            let name = target.rsplit('#').next().unwrap_or(target);
            words.extend(config.abt_prefix(&format!("anix switch {name}")));
            words.extend([
                "nixos-rebuild".into(),
                "switch".into(),
                "--flake".into(),
                target.into(),
            ]);
        }
        "rollback" => {
            words.extend(["nixos-rebuild".into(), "switch".into(), "--rollback".into()]);
        }
        _ => {
            ui::error(&format!("Unknown rebuild action: {action}"));
            exit(1);
        }
    }
    let mut command = as_root(&words[0], &words[1..]);
    if let Some(dir) = work_dir {
        command.current_dir(dir);
    }
    if work_dir.is_some() {
        command.stdout(std::process::Stdio::null());
    }
    let status = system::run_teeing_stderr(&mut command, &log_file);
    if status != 0 {
        explain_nix_failure(&log_file);
    }
    status
}

fn rebuild_or_exit(config: &Config, action: &str, target: &str) {
    let status = run_rebuild(config, action, target, None);
    if status != 0 {
        exit(status);
    }
}

/// `<config dir>#<profile>`; stops on a bad family or profile name. Like the
/// Shell (where this runs inside `$(...)`), only the error line shows.
pub fn profile_target(config: &Config, family: &str, profile: &str) -> String {
    if family != "nix" {
        ui::error(&format!("Unknown profile family: {family}"));
        exit(1);
    }
    let profile = if profile.is_empty() {
        config.flake_config_name.as_str()
    } else {
        profile
    };
    let valid = !profile.is_empty()
        && profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if !valid {
        ui::error(&format!("Invalid profile name: {profile}"));
        exit(1);
    }
    format!("{}#{profile}", config.dir_text())
}

/// Build the target and show which packages change against the running system.
fn show_package_changes(config: &Config, target: &str) {
    if !have("nix") {
        ui::warning("Cannot show package changes because nix is unavailable.");
        return;
    }
    if !Path::new("/run/current-system").exists() {
        ui::warning("Cannot compare package changes because /run/current-system is missing.");
        return;
    }
    let work = system::temp_dir();
    ui::step(&format!("Building {target} for package comparison"));
    ui::set_stdout_silenced(true);
    let status = run_rebuild(config, "build", target, Some(&work));
    ui::set_stdout_silenced(false);
    if status == 0 {
        let result = work.join("result");
        if result.exists() {
            ui::step("Package changes");
            let mut diff = std::process::Command::new("nix");
            diff.args(["store", "diff-closures", "/run/current-system"])
                .arg(&result);
            system::run(&mut diff);
        } else {
            ui::warning("Build finished, but no result link was created.");
        }
    } else {
        ui::warning("Package comparison build failed; dry-build output is still shown above.");
    }
    let remove = ["-rf".to_string(), work.display().to_string()];
    system::run(&mut as_root("rm", &remove));
}

/// The checks before an apply. False stops the apply. When the desktop
/// differs from the installed one, `ask` decides whether to ask about it or
/// just fail (anix doctor).
pub fn preflight(config: &Config, ask: bool) -> bool {
    let Ok(text) = fs::read_to_string(&config.anix_file) else {
        return true;
    };
    let mut failures = 0;
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');

    for (index, line) in text.lines().enumerate() {
        let rest = line.trim_start_matches(space);
        if let Some(after) = rest.strip_prefix("abora") {
            if after.trim_start_matches(space).starts_with('=') {
                ui::error("ANIX config has a top-level 'abora =' assignment.");
                ui::dim_line(&format!(
                    "Line {}: use 'abora.desktop = \"gnome\";' or ANIX options instead.",
                    index + 1
                ));
                failures += 1;
                break;
            }
        }
    }

    let mut missing_semicolon = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if string_line_without_semicolon(line) {
            missing_semicolon.push(format!("    {}:{line}", index + 1));
        }
    }
    if !missing_semicolon.is_empty() {
        ui::warning("Some ANIX lines may be missing a semicolon.");
        for line in missing_semicolon.iter().take(4) {
            ui::line(line.clone());
        }
        failures += 1;
    }

    if let Some(desktop) = config.read_anix_option("desktop") {
        if !checks::DESKTOPS.contains(&desktop.as_str()) {
            ui::error(&format!("Invalid desktop in ANIX config: {desktop}"));
            ui::dim_line(&format!("Valid desktops: {}", checks::DESKTOPS.join(" ")));
            failures += 1;
        }
        if let Some(current) = config.read_abora_option("desktop") {
            if current != desktop {
                ui::warning(&format!(
                    "ANIX desktop differs from installed Abora desktop: {current} -> {desktop}"
                ));
                ui::dim_line(&format!(
                    "This can download a large DE and make {desktop} the next desktop."
                ));
                if !ask {
                    return false;
                }
                if !confirm("Apply this desktop change?", false) {
                    ui::warning("Apply cancelled.");
                    ui::blank();
                    return false;
                }
            }
        }
    }
    failures == 0
}

/// `anix.<name> = "<text>"` with nothing after it: `^\s*anix\.[A-Za-z0-9_.-]+\s*=\s*"[^"]*"\s*$`.
fn string_line_without_semicolon(line: &str) -> bool {
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');
    let Some(rest) = line.trim_start_matches(space).strip_prefix("anix.") else {
        return false;
    };
    let name_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
        .unwrap_or(rest.len());
    if name_len == 0 {
        return false;
    }
    let Some(rest) = rest[name_len..].trim_start_matches(space).strip_prefix('=') else {
        return false;
    };
    let Some(rest) = rest.trim_start_matches(space).strip_prefix('"') else {
        return false;
    };
    let Some(end) = rest.find('"') else {
        return false;
    };
    rest[end + 1..].trim_matches(space).is_empty()
}

pub fn apply(config: &Config) {
    config.ensure_anix_file();
    ui::banner(
        "ANIX Apply",
        &format!("Rebuilding with {}", config.anix_file_text()),
    );
    if !preflight(config, true) {
        ui::error("Fix the ANIX config before applying.");
        ui::blank();
        exit(1);
    }
    ui::step("Running nixos-rebuild switch");
    ui::blank();
    stage_for_flake(config);
    let mut words = config.abt_prefix("anix apply");
    words.extend([
        "nixos-rebuild".into(),
        "switch".into(),
        "--flake".into(),
        format!("{}#{}", config.dir_text(), config.flake_config_name),
    ]);
    system::run_or_exit(&mut as_root(&words[0], &words[1..]));
    ui::blank();
    ui::success("Done. The ANIX layer is now active.");
    ui::blank();
}

fn family_and_profile(config: &Config, args: &[String]) -> (String, String) {
    let family = args
        .first()
        .filter(|a| !a.is_empty())
        .cloned()
        .unwrap_or_else(|| "nix".into());
    let profile = args
        .get(1)
        .filter(|a| !a.is_empty())
        .cloned()
        .unwrap_or_else(|| config.flake_config_name.clone());
    (family, profile)
}

/// `anix test [nix] [profile]`: activate it now, but not at the next boot.
pub fn test(config: &Config, args: &[String]) {
    let (family, profile) = family_and_profile(config, args);
    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Test", &format!("{family}/{profile}"));
    git::maybe_snapshot(config, &format!("anix: snapshot before testing {profile}"));
    rebuild_or_exit(config, "test", &target);
    ui::blank();
    ui::success(&format!("Test activation finished for {profile}."));
    ui::blank();
}

/// Build a profile without activating it (the terminal menu's "Build profile").
pub fn build(config: &Config, args: &[String]) {
    let (family, profile) = family_and_profile(config, args);
    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Build", &format!("{family}/{profile}"));
    rebuild_or_exit(config, "build", &target);
    ui::blank();
    ui::success(&format!("Build finished for {profile}."));
    ui::blank();
}

/// `anix boot [nix] [profile]`: make it the next boot, without switching now.
pub fn boot(config: &Config, args: &[String]) {
    let (family, profile) = family_and_profile(config, args);
    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Boot", &format!("{family}/{profile}"));
    git::maybe_snapshot(
        config,
        &format!("anix: snapshot before boot profile {profile}"),
    );
    rebuild_or_exit(config, "boot", &target);
    ui::blank();
    ui::success(&format!(
        "Boot profile prepared for {profile}. Reboot when ready."
    ));
    ui::blank();
}

/// `anix diff [nix] [profile]`: what would change.
pub fn diff(config: &Config, args: &[String]) {
    let (family, profile) = family_and_profile(config, args);
    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Diff", &format!("{family}/{profile}"));
    rebuild_or_exit(config, "dry-build", &target);
    ui::blank();
    show_package_changes(config, &target);
    ui::blank();
}

/// `anix switch nix <profile> [--now]`.
pub fn switch(config: &Config, args: &[String]) {
    let family = args.first().cloned().unwrap_or_default();
    let profile = args.get(1).cloned().unwrap_or_default();
    let mut rest: &[String] = if args.is_empty() { args } else { &args[1..] };
    if !profile.is_empty() {
        rest = &rest[1..];
    }
    let mut now = false;
    for option in rest {
        if option == "--now" {
            now = true;
        } else {
            ui::error(&format!("Unknown switch option: {option}"));
            exit(1);
        }
    }
    if family.is_empty() || profile.is_empty() {
        ui::error("Usage: anix switch nix <profile> [--now]");
        ui::blank();
        exit(1);
    }
    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Switch", &format!("{family}/{profile}"));
    git::maybe_snapshot(
        config,
        &format!("anix: snapshot before switching to {profile}"),
    );
    if !now {
        ui::step(&format!("Checking {target}"));
        rebuild_or_exit(config, "dry-build", &target);
        ui::blank();
        if !confirm(&format!("Switch to {profile} now?"), true) {
            ui::warning("Switch cancelled.");
            ui::blank();
            return;
        }
    }
    ui::step(&format!("Switching to {target}"));
    rebuild_or_exit(config, "switch", &target);
    ui::blank();
    ui::success(&format!("Now running profile: {profile}"));
    ui::blank();
}

/// `anix rollback [nix] [profile] [--now]`: the previous generation, or a profile.
pub fn rollback(config: &Config, args: &[String]) {
    let mut family = args
        .first()
        .filter(|a| !a.is_empty())
        .cloned()
        .unwrap_or_else(|| "nix".into());
    let mut now = false;
    let mut rest: &[String] = args;
    if family == "--now" {
        family = "nix".into();
        now = true;
        rest = &rest[1..];
    } else if !rest.is_empty() {
        rest = &rest[1..];
    }
    let mut profile = String::new();
    if let Some(first) = rest.first() {
        if !first.starts_with("--") {
            profile = first.clone();
        }
    }
    if !profile.is_empty() {
        rest = &rest[1..];
    }
    for option in rest {
        if option == "--now" {
            now = true;
        } else {
            ui::error(&format!("Unknown rollback option: {option}"));
            exit(1);
        }
    }
    if family != "nix" {
        ui::error(&format!("Unknown rollback family: {family}"));
        ui::dim_line("Use: anix rollback nix [profile] [--now]");
        ui::blank();
        exit(1);
    }

    if profile.is_empty() {
        ui::banner("ANIX Rollback", "Using the previous NixOS generation");
        if !now && !confirm("Rollback to the previous generation?", true) {
            ui::warning("Rollback cancelled.");
            ui::blank();
            return;
        }
        rebuild_or_exit(config, "rollback", "");
        ui::blank();
        ui::success("Rollback complete.");
        ui::blank();
        return;
    }

    let target = profile_target(config, &family, &profile);
    ui::banner("ANIX Rollback", &format!("{family}/{profile}"));
    git::maybe_snapshot(
        config,
        &format!("anix: snapshot before rollback to {profile}"),
    );
    if !now {
        ui::step(&format!("Dry-building {target}"));
        rebuild_or_exit(config, "dry-build", &target);
        ui::blank();
        show_package_changes(config, &target);
        ui::blank();
        ui::dim_line("Review the package and activation changes above.");
        if !confirm(&format!("Rollback/switch to {profile} now?"), true) {
            ui::warning("Rollback cancelled.");
            ui::blank();
            return;
        }
    }
    ui::step(&format!("Rebuilding {target}"));
    rebuild_or_exit(config, "switch", &target);
    ui::blank();
    ui::success(&format!("Profile rollback complete: {profile}"));
    ui::blank();
}

/// `anix gc [old|user]`.
pub fn gc(args: &[String]) {
    let mode = args
        .first()
        .filter(|a| !a.is_empty())
        .map(String::as_str)
        .unwrap_or("old");
    system::require("nix-collect-garbage");
    match mode {
        "old" => {
            if !confirm("Delete old Nix generations and garbage collect?", false) {
                ui::warning("Garbage collection cancelled.");
                ui::blank();
                // Non-zero, so a caller doesn't report a cancelled run as done.
                exit(1);
            }
            system::run_or_exit(&mut as_root("nix-collect-garbage", &["-d"]));
        }
        "user" => {
            system::run_or_exit(&mut std::process::Command::new("nix-collect-garbage"));
        }
        _ => {
            ui::error("Usage: anix gc [old|user]");
            exit(1);
        }
    }
    ui::blank();
    ui::success("Garbage collection complete.");
    ui::blank();
}

/// The system generations, as nix-env lists them, else from the profile links.
fn generation_lines(config: &Config) -> Vec<String> {
    let link = &config.system_profile_link;
    let first = format!("{}-1-link", link.display());
    if have("nix-env") && (link.exists() || Path::new(&first).exists()) {
        let mut command = std::process::Command::new("nix-env");
        command.arg("--list-generations").arg("--profile").arg(link);
        let output = command
            .stderr(std::process::Stdio::null())
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        return output
            .trim_end_matches('\n')
            .lines()
            .map(String::from)
            .collect();
    }
    let Some(parent) = link.parent() else {
        return Vec::new();
    };
    let base = link
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let prefix = format!("{base}-");
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(parent) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.len() >= prefix.len() + 5
                && name.starts_with(&prefix)
                && name.ends_with("-link")
            {
                names.push(name);
            }
        }
    }
    names.sort_by(|a, b| system::version_order(a, b));
    names
}

/// `anix generations`.
pub fn generations(config: &Config) {
    let lines = generation_lines(config);
    ui::banner(
        "ANIX Generations",
        &config.system_profile_link.display().to_string(),
    );
    if lines.is_empty() {
        ui::warning("No system generations were found.");
        ui::blank();
        return;
    }
    let limit: usize = std::env::var("ANIX_GENERATION_LIMIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(12);
    ui::card_start("System Generations");
    let start = lines.len().saturating_sub(limit);
    for line in &lines[start..] {
        if !line.is_empty() {
            ui::card_line(line);
        }
    }
    ui::card_end();
    ui::blank();
}

/// The nixosConfigurations in the config's flake.nix.
pub fn profile_names(config: &Config) -> Vec<String> {
    let flake_file = config.dir.join("flake.nix");
    if have("nix") && flake_file.is_file() {
        let mut command = std::process::Command::new("nix");
        command
            .args([
                "--extra-experimental-features",
                "nix-command flakes",
                "eval",
                "--json",
            ])
            .arg(format!("{}#nixosConfigurations", config.dir_text()))
            .args(["--apply", "builtins.attrNames"]);
        if let Some(output) = system::output_if_ok(&mut command) {
            if let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&output) {
                let names: Vec<String> = items
                    .iter()
                    .filter_map(|item| item.as_str().map(String::from))
                    .collect();
                if !names.is_empty() {
                    return names;
                }
            }
        }
    }
    let Ok(text) = fs::read_to_string(&flake_file) else {
        return Vec::new();
    };
    let space = |c: char| matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c');
    let mut names = Vec::new();
    for line in text.lines() {
        let rest = line.trim_start_matches(space);
        let name_len = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')))
            .unwrap_or(rest.len());
        if name_len == 0 {
            continue;
        }
        let Some(after) = rest[name_len..].trim_start_matches(space).strip_prefix('=') else {
            continue;
        };
        if after
            .trim_start_matches(space)
            .starts_with("nixpkgs.lib.nixosSystem")
        {
            names.push(rest[..name_len].to_string());
        }
    }
    names.sort();
    names.dedup();
    names
}

/// `anix profiles`.
pub fn profiles(config: &Config) {
    let names = profile_names(config);
    ui::banner("ANIX Profiles", &format!("{}/flake.nix", config.dir_text()));
    if names.is_empty() {
        ui::warning("No flake profiles were discovered.");
        ui::dim_line("Expected outputs under nixosConfigurations.");
        ui::blank();
        return;
    }
    ui::card_start("Available Profiles");
    for name in &names {
        ui::card_line(name);
    }
    ui::card_end();
    ui::blank();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_semicolons() {
        assert!(string_line_without_semicolon("  anix.hostname = \"box\""));
        assert!(string_line_without_semicolon("anix.hostname=\"box\"  "));
        assert!(!string_line_without_semicolon("  anix.hostname = \"box\";"));
        assert!(!string_line_without_semicolon("  anix.enable = true"));
    }

    #[test]
    fn unknown_options() {
        let log = "x\nerror: The option `anix.foo' does not exist. Definition values:\n";
        assert!(unknown_option_line(log).unwrap().contains("anix.foo"));
        assert!(unknown_option_line("The option exists").is_none());
    }
}
