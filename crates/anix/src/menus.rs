//! `anix --gui`: the terminal menus. The same operations the commands have,
//! grouped into numbered menus. Ported from anix.sh.
//!
//! Each action runs as its own `anix` process, like the Shell ran each in a
//! subshell: an action that fails (a typo in a hostname, a failed rebuild)
//! ends that action, not the whole menu.

use std::env;
use std::fs;
use std::io::{self, BufRead, Write};
use std::process::Command;

use abora_core::ui;

use crate::config::Config;
use crate::git;
use crate::info;
use crate::rebuild;
use crate::system;

/// One line typed by the user, like `read -r`: spaces and tabs at either end
/// dropped. None at the end of the input.
fn read_line() -> Option<String> {
    let _ = io::stdout().flush();
    let mut line = String::new();
    // A last line without its newline counts as nothing typed, as with
    // `read -r x || x=""` in the Shell anix.
    let _ = io::stdin().lock().read_line(&mut line);
    let line = line.strip_suffix('\n')?;
    Some(line.trim_matches([' ', '\t']).to_string())
}

/// The menu choice; the end of the input means "Back".
fn read_choice() -> String {
    read_line().unwrap_or_else(|| "0".into())
}

fn prompt(text: &str) {
    print!("{text}");
    let _ = io::stdout().flush();
}

fn pause(menu: &str) {
    prompt(&format!("\nPress Enter to return to {menu}."));
    let _ = read_line();
}

fn choose_a_number() {
    ui::warning("Choose a menu number.");
    ui::blank();
}

/// Run `anix <args>` as its own process; how it ends doesn't end the menu.
fn run_anix(args: &[&str]) {
    run_anix_with(args, &[]);
}

fn run_anix_with(args: &[&str], env: &[(&str, &str)]) {
    let _ = io::stdout().flush();
    let exe = env::current_exe().unwrap_or_else(|_| "anix".into());
    let mut command = Command::new(exe);
    command.args(args);
    for (name, value) in env {
        command.env(name, value);
    }
    let _ = command.status();
}

fn print_lines(lines: &[&str]) {
    for line in lines {
        println!("{line}");
    }
}

/// Ask which flake profile to use, showing the ones flake.nix has.
/// (The Shell anix captured this list and prompt along with the answer, so
/// they never showed and the profile name came out wrong.)
fn pick_profile(config: &Config) -> String {
    let mut names = rebuild::profile_names(config);
    if names.is_empty() {
        names.push(config.flake_config_name.clone());
    }
    println!("\nAvailable profiles:");
    for name in &names {
        println!("  {name}");
    }
    prompt(&format!("Profile [{}]: ", config.flake_config_name));
    let answer = read_line().unwrap_or_default();
    if answer.is_empty() {
        config.flake_config_name.clone()
    } else {
        answer
    }
}

fn show_doc(file: &str) {
    match fs::read_to_string(file) {
        Ok(text) => {
            println!("\nANIX Docs");
            // Like `sed -n '1,220p'`.
            for line in text.split_inclusive('\n').take(220) {
                print!("{line}");
            }
        }
        Err(_) => ui::warning(&format!("This local doc was not found: {file}")),
    }
}

fn settings_menu(config: &Config) {
    loop {
        ui::banner("ANIX Settings", "Change common ANIX values.");
        print_lines(&[
            "\nSettings",
            "  1  Show current config",
            "  2  Hostname",
            "  3  Timezone",
            "  4  Console keyboard",
            "  5  Desktop keyboard",
            "  6  Desktop",
            "  7  Wallpaper",
            "  8  Shell",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        let key = match read_choice().as_str() {
            "1" => {
                run_anix(&["show"]);
                pause("settings");
                continue;
            }
            "2" => "hostname",
            "3" => "timezone",
            "4" => "keyboard.console",
            "5" => "keyboard.xkb",
            "6" => "desktop",
            "7" => "wallpaper",
            "8" => "shell",
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        };
        let current = config
            .read_anix_option(key)
            .filter(|v| !v.is_empty())
            .or_else(|| config.read_abora_option(key))
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "unset".into());
        prompt(&format!("  Current [{current}]: "));
        let value = read_line().unwrap_or_default();
        if value.is_empty() {
            continue;
        }
        run_anix(&["set", key, &value]);
        pause("settings");
    }
}

fn features_menu() {
    loop {
        ui::banner("ANIX Features", "Toggle ANIX feature flags.");
        print_lines(&[
            "\nFeatures",
            "  1  Allow unfree",
            "  2  Experimental Nix / flakes",
            "  3  Bluetooth",
            "  4  Printing",
            "  5  Flatpak",
            "  6  Audio",
            "  7  OpenSSH",
            "  8  Thermald",
            "  9  TLP",
            "  10 Garbage collect",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        let feature = match read_choice().as_str() {
            "1" => "allowUnfree",
            "2" => "experimentalNix",
            "3" => "bluetooth",
            "4" => "printing",
            "5" => "flatpak",
            "6" => "audio",
            "7" => "openssh",
            "8" => "thermald",
            "9" => "tlp",
            "10" => "garbageCollect",
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        };
        prompt("  State [on/off]: ");
        let verb = match read_line().unwrap_or_default().as_str() {
            "on" | "enable" | "enabled" | "true" | "yes" | "y" => "enable",
            "off" | "disable" | "disabled" | "false" | "no" | "n" => "disable",
            _ => {
                ui::warning("Type on or off.");
                ui::blank();
                continue;
            }
        };
        run_anix(&[verb, feature]);
        pause("features");
    }
}

fn profiles_menu(config: &Config) {
    loop {
        ui::banner("ANIX Profiles", "Inspect, build, and switch profiles.");
        print_lines(&[
            "  1  List profiles",
            "  2  Show generations",
            "  3  Diff profile",
            "  4  Build profile",
            "  5  Test profile",
            "  6  Boot profile",
            "  7  Switch profile",
            "  8  Rollback previous generation",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        let choice = read_choice();
        let with_profile = |command: &str| {
            let profile = pick_profile(config);
            run_anix(&[command, "nix", &profile]);
        };
        match choice.as_str() {
            "1" => run_anix(&["profiles"]),
            "2" => run_anix(&["generations"]),
            "3" => with_profile("diff"),
            "4" => with_profile(BUILD_COMMAND),
            "5" => with_profile("test"),
            "6" => with_profile("boot"),
            "7" => with_profile("switch"),
            "8" => run_anix(&["rollback"]),
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        }
        pause("profiles");
    }
}

/// The internal command the Profiles menu builds with; `anix` has no `build`
/// command of its own.
pub const BUILD_COMMAND: &str = "__menu-build";

fn snapshots_menu(config: &Config) {
    loop {
        let current = git::tool_setting(config, "snapshots.push", "false");
        ui::banner("ANIX Snapshots", "Manage local config history.");
        print_lines(&[
            "  1  Status",
            "  2  Save snapshot",
            &format!("  3  Toggle snapshots.push (current: {current})"),
            "  4  Show ANIX tool config",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        match read_choice().as_str() {
            "1" => run_anix(&["status"]),
            "2" => {
                prompt("  Message [anix: local config snapshot]: ");
                let message = read_line().unwrap_or_default();
                let message = if message.is_empty() {
                    "anix: local config snapshot".to_string()
                } else {
                    message
                };
                run_anix(&["save", &message]);
            }
            "3" => {
                let new_value = if system::is_yes(Some(current.clone())) {
                    "false"
                } else {
                    "true"
                };
                run_anix(&["config", "tool", "set", "snapshots.push", new_value]);
            }
            "4" => run_anix(&["config", "tool", "show"]),
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        }
        pause("snapshots");
    }
}

fn packages_menu() {
    loop {
        ui::banner(
            "ANIX Packages",
            "Install packages now, or declare them in anix.nix.",
        );
        print_lines(&[
            "  1  List packages",
            "  2  Install a package now (no rebuild)",
            "  3  Add package to anix.packages",
            "  4  Remove package from anix.packages",
            "  5  Uninstall a package installed now",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        let (question, action) = match read_choice().as_str() {
            "1" => {
                run_anix(&["package", "list"]);
                pause("packages");
                continue;
            }
            "2" => ("  Package to install: ", "install"),
            "3" => ("  Package to add: ", "add"),
            "4" => ("  Package to remove: ", "remove"),
            "5" => ("  Package to uninstall: ", "uninstall"),
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        };
        prompt(question);
        let name = read_line().unwrap_or_default();
        if !name.is_empty() {
            run_anix(&["package", action, &name]);
        }
        pause("packages");
    }
}

fn maintenance_menu() {
    loop {
        ui::banner(
            "ANIX Maintenance",
            "Prepare, repair, and apply the ANIX layer.",
        );
        print_lines(&[
            "  1  Quickstart",
            "  2  Doctor",
            "  3  Doctor repair",
            "  4  Apply",
            "  5  Docs",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        // The menu's doctor is always the ANIX layer one, as in the Shell anix.
        let layer_only = [("ANIX_DOCTOR_LAYER_ONLY", "1")];
        match read_choice().as_str() {
            "1" => run_anix(&["quickstart"]),
            "2" => run_anix_with(&["doctor"], &layer_only),
            "3" => run_anix_with(&["doctor", "--fix"], &layer_only),
            "4" => run_anix(&["apply"]),
            "5" => run_anix(&["docs"]),
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        }
        pause("maintenance");
    }
}

fn docs_menu() {
    let [anix, packages, tools, recovery] = info::doc_files();
    loop {
        ui::banner("ANIX Docs", "Open local documentation in terminal mode.");
        print_lines(&[
            "  1  ANIX guide",
            "  2  Packages guide",
            "  3  Abora tools guide",
            "  4  Recovery guide",
            "  0  Back\n",
        ]);
        prompt("  Select: ");
        match read_choice().as_str() {
            "1" => show_doc(&anix),
            "2" => show_doc(&packages),
            "3" => show_doc(&tools),
            "4" => show_doc(&recovery),
            "0" | "" => return,
            _ => {
                choose_a_number();
                continue;
            }
        }
        pause("docs");
    }
}

/// `anix --gui`: the ANIX Control Center.
pub fn control_center(config: &Config) {
    loop {
        ui::banner(
            "ANIX Control Center",
            "Settings, features, profiles, snapshots, packages and maintenance.",
        );
        print_lines(&[
            "  1  Overview",
            "  2  Settings",
            "  3  Features",
            "  4  Profiles",
            "  5  Snapshots",
            "  6  Packages",
            "  7  Maintenance",
            "  8  Docs",
            "  0  Exit\n",
        ]);
        prompt("  Select: ");
        match read_choice().as_str() {
            "1" => {
                run_anix(&["status"]);
                pause("overview");
            }
            "2" => settings_menu(config),
            "3" => features_menu(),
            "4" => profiles_menu(config),
            "5" => snapshots_menu(config),
            "6" => packages_menu(),
            "7" => maintenance_menu(),
            "8" => docs_menu(),
            "0" | "" => return,
            _ => ui::warning("Choose a menu number."),
        }
    }
}
