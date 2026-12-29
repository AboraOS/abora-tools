//! anix, the Rust version for Abora 5.
//!
//! The commands that edit anix.nix (set, enable, disable, package add and
//! remove) are ported. Everything else is handed to the Shell anix named by
//! ABORA_ANIX_SHELL, so this binary can take over one command at a time:
//!
//!   anix set <key> <value>
//!   anix enable|disable <feature>
//!   anix package add|remove <name>

#![forbid(unsafe_code)]

mod checks;
mod commands;
mod config;

use std::env;
use std::os::unix::process::CommandExt;
use std::process::{exit, Command};

use abora_core::ui;

use config::Config;

/// Run the Shell anix for a command this binary doesn't have yet.
fn hand_to_shell(args: &[String]) -> ! {
    let shell_anix = env::var("ABORA_ANIX_SHELL").unwrap_or_default();
    if shell_anix.is_empty() {
        let command = args.first().map(String::as_str).unwrap_or("");
        ui::error(&format!("'anix {command}' isn't in the Rust anix yet."));
        ui::dim_line("It has: set, enable, disable, package add, package remove.");
        exit(64);
    }
    let error = Command::new(&shell_anix).args(args).exec();
    ui::error(&format!("Could not run {shell_anix}: {error}"));
    exit(1);
}

fn main() {
    config::put_system_path_first();
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("");
    let rest = if args.is_empty() {
        &args[..]
    } else {
        &args[1..]
    };
    let config = Config::from_env();

    match command {
        "set" => commands::set(&config, rest),
        "enable" => commands::toggle(&config, true, rest),
        "disable" => commands::toggle(&config, false, rest),
        "package" | "pkg" => {
            let action = rest.first().map(String::as_str).unwrap_or("");
            match action {
                "add" | "remove" | "rm" => commands::package(&config, action, &rest[1..]),
                "install" | "get" | "uninstall" | "list" | "ls" | "" | "search" | "find"
                | "upgrade" | "update" | "try" | "shell" | "keep" => hand_to_shell(&args),
                "help" | "--help" | "-h" => print!("{}", commands::PACKAGE_USAGE),
                _ => commands::package(&config, action, &rest[1..]),
            }
        }
        _ => hand_to_shell(&args),
    }
}
