//! `anix set`, `anix enable`/`disable` and `anix package add`/`remove`.
//! Same checks, prompts and messages as anix.sh; the edits themselves go
//! through anix-edit, which reads anix.nix the way Nix does instead of
//! matching lines with sed.

use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::process::exit;

use abora_core::ui::{self, DIM, NC, YELLOW};
use anix_edit::list::{self, EditError, Outcome};
use anix_edit::options::{self, Value};

use crate::checks;
use crate::config::Config;
use crate::system::is_yes;

pub const PACKAGE_USAGE: &str = include_str!("package_usage.txt");

fn fail(message: &str) -> ! {
    ui::error(message);
    exit(1);
}

/// The plain reason inside an anix-edit error, without its "anix.nix:" prefix.
fn reason(error: &EditError) -> String {
    match error {
        EditError::BadName(message) | EditError::NotUnderstood(message) => message.clone(),
    }
}

/// anix.sh's confirm: ANIX_ASSUME_YES says yes; without a terminal to ask
/// on, take the default instead of waiting forever.
pub fn confirm(prompt: &str, default_yes: bool) -> bool {
    if is_yes(env::var("ANIX_ASSUME_YES").ok()) {
        return true;
    }
    if !io::stdin().is_terminal() {
        return default_yes;
    }
    let choices = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("  {YELLOW}{prompt} {choices}{NC} ");
    let _ = io::stdout().flush();
    let mut answer = String::new();
    let _ = io::stdin().lock().read_line(&mut answer);
    match answer.trim_end_matches(['\n', '\r']) {
        "" => default_yes,
        "y" | "Y" | "yes" | "YES" => true,
        _ => false,
    }
}

/// Create anix.nix if needed and open the ABT transaction, before the first change.
fn prepare(config: &Config) {
    crate::system::need_root();
    config.ensure_anix_file();
    config.abt_pending();
}

/// Write `anix.<key> = <value>;`, or stop with a message saying why it can't be done.
fn write_setting(config: &Config, key: &str, value: &Value) {
    let text = config.read_anix();
    match options::set(&text, key, value) {
        Ok(Outcome::Changed(new_text)) => config.write_anix(&new_text),
        Ok(_) => {}
        Err(error) => {
            ui::error(&format!(
                "Could not set anix.{key} in {}: {}",
                config.anix_file_text(),
                reason(&error)
            ));
            ui::dim_line(&format!(
                "Change it by hand to: anix.{key} = {};",
                value.to_nix()
            ));
            exit(1);
        }
    }
    // Check the file instead of trusting the edit.
    let written = options::get(&config.read_anix(), key).ok().flatten();
    if written.as_deref().and_then(options::decode).as_ref() != Some(value) {
        ui::error(&format!(
            "Could not set anix.{key} in {}.",
            config.anix_file_text()
        ));
        ui::dim_line(&format!(
            "Change it by hand to: anix.{key} = {};",
            value.to_nix()
        ));
        exit(1);
    }
}

pub fn set(config: &Config, args: &[String]) {
    let key = args.first().cloned().unwrap_or_default();
    let value = args.get(1).cloned().unwrap_or_default();
    if key.is_empty() || value.is_empty() {
        ui::error("Usage: anix set <key> <value>");
        println!();
        exit(1);
    }
    // Kept from anix.sh, where these could break out of the sed edit. The
    // Rust edit quotes values properly, but no setting needs them anyway.
    if value.contains('"') || value.contains('\\') || value.contains("${") {
        fail(&format!(
            "Invalid value '{value}' — it cannot contain '\"', '\\', or '${{'."
        ));
    }
    if value.chars().any(|c| c.is_control()) {
        fail(&format!(
            "Invalid value for {key} — it cannot contain line breaks or other control characters."
        ));
    }

    // Every value is checked before anything changes (or sudo asks for a password).
    let mut key = key;
    let mut value = value;
    match key.as_str() {
        "hostname" => {
            if !checks::valid_hostname(&value) {
                fail(&format!("Invalid hostname '{value}'."));
            }
        }
        "timezone" => {
            if !checks::valid_timezone(&value) {
                fail(&format!(
                    "Unknown timezone '{value}'. Use UTC or Region/City, for example Europe/Paris."
                ));
            }
        }
        "keyboard" | "keyboard.console" => {
            key = "keyboard.console".into();
            if !checks::valid_console_keymap(&value) {
                fail(&format!(
                    "Invalid console keymap '{value}' — expected a keymap name like 'us' or 'de-latin1'."
                ));
            }
        }
        "keyboard.xkb" => {
            if !checks::valid_xkb_layouts(&value) {
                fail(&format!(
                    "Invalid keyboard layout '{value}' — expected layout codes like 'us' or 'us,de'."
                ));
            }
        }
        "desktop" => {
            if !checks::DESKTOPS.contains(&value.as_str()) {
                ui::error(&format!("Unknown desktop: {value}"));
                println!("  {DIM}Valid options:{NC} {}\n", checks::DESKTOPS.join(" "));
                exit(1);
            }
        }
        "wallpaper" => {
            let candidates = checks::wallpaper_candidates(&config.wallpaper_dir);
            if !candidates.contains(&value) {
                ui::error(&format!("Unknown wallpaper: {value}"));
                println!("  {DIM}Available wallpapers:{NC}");
                for name in &candidates {
                    println!("    {name}");
                }
                println!();
                exit(1);
            }
        }
        "shell" => {
            if !matches!(value.as_str(), "bash" | "zsh" | "fish") {
                fail("Shell must be bash, zsh, or fish.");
            }
        }
        "gc.days" => {
            if !checks::valid_gc_days(&value) {
                fail(&format!(
                    "Invalid gc.days '{value}' — expected a number of days like '14d'."
                ));
            }
            key = "garbageCollect.options".into();
            value = format!("--delete-older-than {value}");
        }
        "garbageCollect.dates" | "gc.dates" => {
            key = "garbageCollect.dates".into();
            if !checks::valid_gc_dates(&value) {
                fail(&format!(
                    "Invalid gc.dates '{value}' — expected a systemd calendar time like 'weekly' or 'Sun 03:00'."
                ));
            }
        }
        "kernel" | "gaming.kernel" => {
            key = "gaming.kernel".into();
            if !matches!(value.as_str(), "default" | "cachyos") {
                fail("Kernel must be 'default' or 'cachyos' (the Abora Gaming Kernel).");
            }
        }
        _ => {
            ui::error(&format!("Unknown key: {key}"));
            println!(
                "  {DIM}Settable keys:{NC} hostname timezone keyboard keyboard.xkb desktop wallpaper shell gc.days gc.dates kernel\n"
            );
            exit(1);
        }
    }

    prepare(config);

    if key == "gaming.kernel" && value == "cachyos" {
        // The Gaming Kernel only applies with the gaming layer on.
        write_setting(config, "gaming.enable", &Value::Bool(true));
    }

    if key == "desktop" {
        let current = config.current_desktop();
        if current != "unknown" && current != value {
            ui::warning(&format!("Desktop change: {current} -> {value}"));
            ui::dim_line(&format!(
                "This can download a large desktop stack and boot into {value} after apply."
            ));
            if !confirm("Keep this desktop change?", false) {
                ui::warning("Desktop change cancelled.");
                println!();
                return;
            }
        }
    }

    write_setting(config, &key, &Value::Str(value.clone()));
    ui::success(&format!("'anix.{key}' set to '{value}'"));
    ui::dim_line("Run 'anix apply' to rebuild with the ANIX layer.");
    println!();
}

pub fn toggle(config: &Config, wanted: bool, args: &[String]) {
    let Some(name) = args.first().filter(|name| !name.is_empty()) else {
        fail("Usage: anix enable <feature> OR anix disable <feature>");
    };
    let Some(key) = checks::feature_key(name) else {
        ui::error(&format!("Unknown feature: {name}"));
        ui::dim_line(&format!("Known: {}", checks::KNOWN_FEATURES));
        exit(1);
    };

    // The kernel isn't on/off but a choice: enable/disable are shortcuts
    // for `anix set kernel cachyos|default`.
    if key == "gaming.kernel" {
        let choice = if wanted { "cachyos" } else { "default" };
        set(config, &["kernel".to_string(), choice.to_string()]);
        return;
    }

    prepare(config);
    for (other_key, other_value) in checks::gaming_dependencies(wanted, key) {
        write_setting(config, other_key, &Value::Bool(other_value));
    }
    write_setting(config, key, &Value::Bool(wanted));
    ui::success(&format!("'anix.{key}' set to '{wanted}'"));
    ui::dim_line("Run 'anix apply' to rebuild.");
    println!();
}

/// `anix package add|remove|rm <name>`. Other package actions are handled
/// by the caller.
pub fn package(config: &Config, action: &str, args: &[String]) {
    let Some(name) = args.first().filter(|name| !name.is_empty()) else {
        eprint!("{PACKAGE_USAGE}");
        exit(1);
    };
    if list::check_name(name).is_err() {
        fail(&format!("Invalid package name: {name}"));
    }
    let adding = match action {
        "add" => true,
        "remove" | "rm" => false,
        _ => {
            eprint!("{PACKAGE_USAGE}");
            exit(1);
        }
    };

    prepare(config);
    let text = config.read_anix();
    let result = if adding {
        list::add(&text, name)
    } else {
        list::remove(&text, name)
    };
    match result {
        Ok(Outcome::Changed(new_text)) => {
            config.write_anix(&new_text);
            if adding {
                ui::success(&format!("Added package: {name}"));
            } else {
                ui::success(&format!("Removed package: {name}"));
            }
        }
        Ok(Outcome::AlreadyThere) => {
            ui::warning(&format!("{name} is already in anix.packages"));
            ui::dim_line("Run 'anix apply' to rebuild.");
            println!();
            return;
        }
        Ok(Outcome::NotThere) => {
            ui::warning(&format!(
                "{name} is not in anix.packages; nothing to remove"
            ));
            println!();
            return;
        }
        Err(error) => {
            let file = config.anix_file_text();
            ui::error(&format!(
                "anix can't edit anix.packages in {file} safely: {}",
                reason(&error)
            ));
            let verb = if adding { "Add" } else { "Remove" };
            ui::dim_line(&format!(
                "{verb} '{name}' by hand in {file}, then run 'anix apply'."
            ));
            exit(1);
        }
    }
    ui::dim_line("Run 'anix apply' to rebuild.");
    println!();
}
