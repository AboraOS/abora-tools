//! One-off packages with `nix profile` (install, uninstall, upgrade, search,
//! try, keep) and `anix package list`. Ported from anix.sh. Adding and
//! removing packages in anix.nix is in commands.rs.

use std::fs;
use std::os::unix::process::CommandExt;
use std::process::{exit, Command};

use abora_core::ui;

use crate::commands;
use crate::config::Config;
use crate::system;

/// The packages installed with `anix package install` (from `nix profile list
/// --json`), or None when nix couldn't list them.
pub fn installed_names(config: &Config) -> Option<Vec<String>> {
    let mut command = Command::new(&config.nix_bin);
    command.args(["profile", "list", "--json"]);
    let output = system::output_if_ok(&mut command)?;
    if output.is_empty() {
        return Some(Vec::new());
    }
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&output) else {
        return Some(Vec::new());
    };
    let mut names = Vec::new();
    match json.get("elements") {
        // Newer nix: { "elements": { "<name>": {...} } }, listed sorted like jq's keys.
        Some(serde_json::Value::Object(elements)) => {
            let mut keys: Vec<String> = elements.keys().cloned().collect();
            keys.sort();
            names.extend(keys);
        }
        // Older nix: { "elements": [ { "attrPath": "legacyPackages.x86_64-linux.hello" } ] }.
        // An element without an attrPath has no name to show (the Shell printed "null").
        Some(serde_json::Value::Array(elements)) => {
            for element in elements {
                let path = element
                    .get("attrPath")
                    .and_then(|p| p.as_str())
                    .unwrap_or("");
                let last = path.rsplit('.').next().unwrap_or("");
                names.push(last.to_string());
            }
        }
        _ => {}
    }
    names.retain(|name| !name.is_empty());
    Some(names)
}

fn is_installed(config: &Config, name: &str) -> bool {
    installed_names(config)
        .unwrap_or_default()
        .iter()
        .any(|n| n == name)
}

/// A name nix can take: `^[A-Za-z0-9_+][A-Za-z0-9._+-]*$`, without `..`.
fn check_package_name(name: &str) {
    let first_ok = name.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '+'));
    let rest_ok = name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'));
    if !first_ok || !rest_ok || name.contains("..") {
        ui::error(&format!("Invalid package name: {name}"));
        exit(1);
    }
}

/// github:owner/repo and friends.
pub fn is_flake_ref(text: &str) -> bool {
    let schemes = ["github:", "gitlab:", "sourcehut:", "git+https:", "git+ssh:"];
    let Some(scheme) = schemes.iter().find(|s| text.starts_with(**s)) else {
        return false;
    };
    let rest = &text[scheme.len()..];
    !rest.is_empty()
        && rest.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '.' | '_' | '/' | '+' | '@' | ':' | '#' | '?' | '=' | '&' | '~' | '-'
                )
        })
        && !text.contains("..")
}

/// The short name of a flake reference: after `#`, else the repo name.
pub fn flake_ref_name(reference: &str) -> String {
    let name = if let Some(at) = reference.rfind('#') {
        reference[at + 1..].to_string()
    } else {
        let without_query = reference.split('?').next().unwrap_or(reference);
        let scheme_end = without_query.find(':').map(|at| at + 1).unwrap_or(0);
        if ["github:", "gitlab:", "sourcehut:"]
            .iter()
            .any(|s| without_query.starts_with(s))
        {
            // `cut -d/ -f2`: the second /-separated field, "" when there's no slash.
            let after = &without_query[scheme_end..];
            if after.contains('/') {
                after.split('/').nth(1).unwrap_or("").to_string()
            } else {
                after.to_string()
            }
        } else {
            let last = without_query.rsplit('/').next().unwrap_or("");
            last.strip_suffix(".git").unwrap_or(last).to_string()
        }
    };
    if name.is_empty() {
        reference.to_string()
    } else {
        name
    }
}

/// The extra nix arguments every package command takes: the config's pinned
/// nixpkgs when there's a flake.lock, and unfree packages when the config allows them.
fn nixpkgs_args(config: &Config, command: &mut Command) -> Vec<String> {
    let mut args = Vec::new();
    if config.dir.join("flake.lock").is_file() {
        args.push("--inputs-from".into());
        args.push(config.dir_text());
    }
    if config.read_anix_bool("allowUnfree").as_deref() == Some("true") {
        command.env("NIXPKGS_ALLOW_UNFREE", "1");
        args.push("--impure".into());
    }
    args
}

/// Run nix; on failure explain the usual causes in one line. Returns success.
fn run_nix(command: &mut Command) -> bool {
    let log = system::temp_file("anix-package", "");
    let status = system::run_teeing_stderr(command, &log);
    if status == 0 {
        let _ = fs::remove_file(&log);
        return true;
    }
    let text = fs::read_to_string(&log).unwrap_or_default();
    let lower = text.to_lowercase();
    ui::blank();
    if lower.contains("unfree") {
        ui::error("That package is unfree and anix.allowUnfree is off.");
        ui::dim_line("Run 'anix enable allowUnfree', then 'anix apply', and try again.");
    } else if text.contains("does not provide attribute") || flake_does_not_provide(&text) {
        ui::error("nixpkgs has no package by that name.");
        ui::dim_line("Search for it: anix package search <word>");
    } else if lower.contains("unable to download")
        || lower.contains("could not resolve host")
        || lower.contains("connection timed out")
    {
        ui::error("Nix couldn't download the package. Check the network: abora network");
    } else {
        ui::error("Nix failed. Last lines:");
        let lines: Vec<&str> = if text.is_empty() {
            Vec::new()
        } else {
            text.split('\n').collect()
        };
        let lines = if text.ends_with('\n') {
            &lines[..lines.len() - 1]
        } else {
            &lines[..]
        };
        let start = lines.len().saturating_sub(8);
        for line in &lines[start..] {
            ui::line(format!("    {line}"));
        }
    }
    let _ = fs::remove_file(&log);
    false
}

/// `flake '.*' does not provide` on one line.
fn flake_does_not_provide(text: &str) -> bool {
    text.lines().any(|line| {
        line.find("flake '")
            .is_some_and(|at| line[at + 7..].contains("' does not provide"))
    })
}

fn nix_command(config: &Config, first: &[&str]) -> (Command, Vec<String>) {
    let mut command = Command::new(&config.nix_bin);
    let extra = nixpkgs_args(config, &mut command);
    command.args(first);
    (command, extra)
}

/// `nix profile add` on newer nix, `nix profile install` on older.
fn profile_add_verb(config: &Config) -> &'static str {
    let mut command = Command::new(&config.nix_bin);
    command.args(["profile", "add", "--help"]);
    if system::quietly_succeeds(&mut command) {
        "add"
    } else {
        "install"
    }
}

pub fn install(config: &Config, names: &[String]) {
    if names.is_empty() {
        ui::error("Usage: anix package install <pkg>...");
        exit(1);
    }
    system::require(&config.nix_bin);
    let verb = profile_add_verb(config);
    for package in names {
        let (installable, name) = if is_flake_ref(package) {
            let name = flake_ref_name(package);
            ui::step(&format!("Installing {name} from {package}"));
            ui::dim_line("This builds the flake's own code. Install flakes you trust.");
            (package.clone(), name)
        } else {
            check_package_name(package);
            (format!("nixpkgs#{package}"), package.clone())
        };
        if is_installed(config, &name) {
            ui::warning(&format!(
                "{name} is already installed. Update it with: anix package upgrade"
            ));
            continue;
        }
        if config.declared_packages().contains(&name) {
            ui::dim_line(&format!(
                "{name} is also in anix.packages; installing a second copy for this user."
            ));
        }
        if installable.starts_with("nixpkgs#") {
            ui::step(&format!("Installing {name} from the system's nixpkgs"));
        }
        let (mut command, extra) = nix_command(config, &["profile", verb]);
        command.args(&extra).arg(&installable);
        if !run_nix(&mut command) {
            exit(1);
        }
        ui::success(&format!(
            "Installed {name}. It's ready now, no rebuild needed."
        ));
    }
    ui::dim_line("Keep it in your system config too: anix package keep <pkg>");
    ui::blank();
}

pub fn uninstall(config: &Config, names: &[String]) {
    if names.is_empty() {
        ui::error("Usage: anix package uninstall <pkg>...");
        exit(1);
    }
    system::require(&config.nix_bin);
    for package in names {
        check_package_name(package);
        if !is_installed(config, package) {
            if config.declared_packages().contains(package) {
                ui::warning(&format!(
                    "{package} comes from anix.packages, not a one-off install."
                ));
                ui::dim_line(&format!(
                    "Remove it from the config instead: anix package remove {package} && anix apply"
                ));
            } else {
                ui::warning(&format!("{package} isn't installed."));
            }
            continue;
        }
        let mut command = Command::new(&config.nix_bin);
        command.args(["profile", "remove", package]);
        if !run_nix(&mut command) {
            exit(1);
        }
        ui::success(&format!("Uninstalled {package}."));
    }
    ui::blank();
}

pub fn list(config: &Config) {
    let declared = config.declared_packages();
    let installed = installed_names(config).unwrap_or_default();
    ui::banner(
        "ANIX Packages",
        "Declared in anix.nix, and installed without a rebuild.",
    );
    ui::card_start("Declared (anix.packages)");
    if declared.is_empty() {
        ui::dim_line("none. Add one with: anix package add <pkg>");
    }
    for name in &declared {
        ui::line(format!("  {name}"));
    }
    ui::card_end();
    ui::card_start("Installed (anix package install)");
    if installed.is_empty() {
        ui::dim_line("none. Try one with: anix package install <pkg>");
    }
    for name in &installed {
        ui::line(format!("  {name}"));
    }
    ui::card_end();
    ui::blank();
}

pub fn search(config: &Config, words: &[String]) {
    if words.is_empty() {
        ui::error("Usage: anix package search <word>...");
        exit(1);
    }
    system::require(&config.nix_bin);
    let (mut command, extra) = nix_command(config, &["search"]);
    command.args(&extra).arg("nixpkgs").args(words);
    if !run_nix(&mut command) {
        exit(1);
    }
}

pub fn upgrade(config: &Config, names: &[String]) {
    system::require(&config.nix_bin);
    if names.is_empty() {
        let (mut command, extra) = nix_command(config, &["profile", "upgrade"]);
        command.args(&extra).arg("--all");
        if !run_nix(&mut command) {
            exit(1);
        }
        ui::success("Upgraded every installed package.");
    } else {
        for package in names {
            check_package_name(package);
            let (mut command, extra) = nix_command(config, &["profile", "upgrade"]);
            command.args(&extra).arg(package);
            if !run_nix(&mut command) {
                exit(1);
            }
            ui::success(&format!("Upgraded {package}."));
        }
    }
    ui::dim_line("Declared packages update with the system: abora update");
    ui::blank();
}

/// `anix package try <pkg> [-- command...]`: a shell with it, nothing installed.
pub fn try_out(config: &Config, args: &[String]) {
    let Some(package) = args.first().filter(|p| !p.is_empty()) else {
        ui::error("Usage: anix package try <pkg> [-- command...]");
        exit(1);
    };
    let installable = if is_flake_ref(package) {
        package.clone()
    } else {
        check_package_name(package);
        format!("nixpkgs#{package}")
    };
    system::require(&config.nix_bin);
    let (mut command, extra) = nix_command(config, &["shell"]);
    command.args(&extra).arg(&installable);
    let mut rest = &args[1..];
    if rest.first().map(String::as_str) == Some("--") {
        rest = &rest[1..];
    }
    if rest.is_empty() {
        ui::dim_line(&format!(
            "Starting a shell with {package}. Type 'exit' to leave; nothing stays installed."
        ));
    } else {
        command.arg("--command").args(rest);
    }
    let error = command.exec();
    ui::error(&format!("Could not run {}: {error}", config.nix_bin));
    exit(1);
}

/// `anix package keep <pkg>`: add an installed package to anix.nix.
pub fn keep(config: &Config, args: &[String]) {
    let Some(package) = args.first().filter(|p| !p.is_empty()) else {
        ui::error("Usage: anix package keep <pkg>");
        exit(1);
    };
    check_package_name(package);
    commands::package(config, "add", std::slice::from_ref(package));
    if is_installed(config, package) {
        ui::dim_line(&format!(
            "After 'anix apply', drop the one-off copy: anix package uninstall {package}"
        ));
        ui::blank();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flake_references() {
        assert!(is_flake_ref("github:owner/repo"));
        assert!(is_flake_ref("github:owner/repo#tool"));
        assert!(!is_flake_ref("github:owner/../x"));
        assert!(!is_flake_ref("https://example.com"));
        assert!(!is_flake_ref("github:"));
        assert_eq!(flake_ref_name("github:owner/repo#tool"), "tool");
        assert_eq!(flake_ref_name("github:owner/repo"), "repo");
        assert_eq!(flake_ref_name("github:owner/repo?ref=x"), "repo");
        assert_eq!(flake_ref_name("git+https://example.com/a/tool.git"), "tool");
    }
}
