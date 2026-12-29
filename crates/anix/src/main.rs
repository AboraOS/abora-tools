//! anix, the Rust version for Abora 5.
//!
//! Ported from scripts/core/anix.sh: show, status, version, wallpapers,
//! profiles, generations, init, edit, set, enable, disable, package (add,
//! remove, install, uninstall, list, search, upgrade, try, keep), apply,
//! test, boot, diff, switch, rollback, save, config, gc, help, learn,
//! quickstart, docs, service, history, undo, nixos, doctor.
//!
//! Also plans and languages (run, language, validate-plan, apply-plan,
//! diff-plan) and the terminal menus (--gui).
//! Still handed to the Shell anix named by ABORA_ANIX_SHELL: Abora OS's own
//! commands, which it passes on to abora.sh.

#![forbid(unsafe_code)]

mod checks;
mod commands;
mod config;
mod doctor;
mod git;
mod help;
mod info;
mod menus;
mod packages;
mod plans;
mod rebuild;
mod system;

use std::env;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{exit, Command};

use abora_core::ui;

use config::Config;

/// Run the Shell anix for a command this binary doesn't have yet.
fn hand_to_shell(args: &[String]) -> ! {
    let shell_anix = env::var("ABORA_ANIX_SHELL").unwrap_or_default();
    if shell_anix.is_empty() {
        let command = args.first().map(String::as_str).unwrap_or("");
        ui::error(&format!("'anix {command}' isn't in the Rust anix yet."));
        ui::dim_line("Set ABORA_ANIX_SHELL to the Shell anix to use it.");
        exit(64);
    }
    let error = Command::new(&shell_anix).args(args).exec();
    ui::error(&format!("Could not run {shell_anix}: {error}"));
    exit(1);
}

/// Whether the Abora OS backend (abora.sh) is here, as anix.sh's abora_backend looks for it.
pub fn abora_backend_exists() -> bool {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(path) = env::var("ANIX_ABORA_BACKEND") {
        if !path.is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    if let Ok(shell_anix) = env::var("ABORA_ANIX_SHELL") {
        if let Some(dir) = PathBuf::from(shell_anix).parent() {
            candidates.push(dir.join("abora.sh"));
        }
    }
    candidates.push(PathBuf::from("/etc/abora/abora.sh"));
    candidates.iter().any(|path| path.is_file())
}

/// `anix package <action> ...`.
fn package(config: &Config, rest: &[String]) {
    let action = rest.first().map(String::as_str).unwrap_or("");
    let after: &[String] = if rest.is_empty() { rest } else { &rest[1..] };
    match action {
        "install" | "get" => packages::install(config, after),
        "uninstall" => packages::uninstall(config, after),
        "list" | "ls" | "" => packages::list(config),
        "search" | "find" => packages::search(config, after),
        "upgrade" | "update" => packages::upgrade(config, after),
        "try" | "shell" => packages::try_out(config, after),
        "keep" => packages::keep(config, after),
        "help" | "--help" | "-h" => print!("{}", commands::PACKAGE_USAGE),
        _ => commands::package(config, action, after),
    }
}

fn main() {
    config::put_system_path_first();
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("");
    let rest: &[String] = if args.is_empty() {
        &args[..]
    } else {
        &args[1..]
    };
    let config = Config::from_env();

    match command {
        "version" | "--version" | "-v" => info::version(&config),
        "status" => info::status(&config),
        "show" | "" => info::show(&config),
        "wallpapers" => info::wallpapers(&config),
        "init" => info::init(&config),
        "edit" => info::edit(&config),
        "profiles" | "profile" | "ls" => rebuild::profiles(&config),
        "generations" | "gens" => rebuild::generations(&config),
        "set" => commands::set(&config, rest),
        "enable" => commands::toggle(&config, true, rest),
        "disable" => commands::toggle(&config, false, rest),
        "package" | "pkg" => package(&config, rest),
        "apply" => rebuild::apply(&config),
        "test" => rebuild::test(&config, rest),
        "boot" => rebuild::boot(&config, rest),
        "diff" => rebuild::diff(&config, rest),
        "switch" => rebuild::switch(&config, rest),
        "rollback" => rebuild::rollback(&config, rest),
        "gc" | "clean" => rebuild::gc(rest),
        "save" => git::save(&config, rest.first().map(String::as_str)),
        "config" => {
            let sub = rest.first().map(String::as_str).unwrap_or("show");
            let key = rest.get(1).map(String::as_str).unwrap_or("");
            if sub == "tool" {
                git::tool_config(&config, &rest[1..]);
            } else if key.starts_with("snapshots.")
                || !abora_backend_exists()
                || !system::have("abora-config")
            {
                git::tool_config(&config, rest);
            } else {
                // Abora's own settings, through abora.sh.
                hand_to_shell(&args);
            }
        }
        "install" => {
            // `anix install pre-alpha` is an Abora OS command.
            if rest.first().map(String::as_str) == Some("pre-alpha") {
                hand_to_shell(&args);
            }
            packages::install(&config, rest);
        }
        "uninstall" => packages::uninstall(&config, rest),
        "search" => packages::search(&config, rest),
        "tinypm" => {
            ui::warning("TinyPM was removed in Abora OS 4.2. Use: grab <app>, or anix package");
            ui::blank();
            print!("{}", commands::PACKAGE_USAGE);
            exit(1);
        }
        "help" | "--help" | "-h" => help::help(&config),
        "learn" | "cheatsheet" | "commands" => help::learn(),
        "quickstart" | "start" => info::quickstart(&config),
        "docs" | "doc" => info::docs(),
        "service" => info::service(rest),
        "history" | "transactions" => info::abt("list", rest),
        "undo" => info::abt("undo", rest),
        "nixos" | "release" => doctor::nixos(&config, rest),
        "doctor" => doctor::doctor(&config, rest, || hand_to_shell(&args)),
        "--gui" | "gui" => menus::control_center(&config),
        menus::BUILD_COMMAND => rebuild::build(&config, rest),
        "run" => plans::run(&config, rest),
        "language" | "lang" => plans::language(&config, rest),
        "validate-plan" => plans::validate_plan(rest),
        "apply-plan" => plans::apply_plan_file(&config, rest),
        "diff-plan" => plans::diff_plan(&config, rest),
        "grab" => {
            ui::warning("grab is its own command now, not part of anix: grab <app>");
            exit(1);
        }
        _ => hand_to_shell(&args),
    }
}
