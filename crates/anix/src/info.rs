//! Commands that show things, plus `anix init` and `anix edit`:
//! show, status, version, wallpapers. Ported from anix.sh.

use std::env;
use std::fs;
use std::os::unix::process::CommandExt;
use std::process::{exit, Command};

use abora_core::ui::{self, BLUE, CYAN, DIM, NC};

use crate::checks;
use crate::config::Config;
use crate::git;
use crate::packages;
use crate::system;

/// `anix show` (and plain `anix`): the settings in anix.nix.
pub fn show(config: &Config) {
    if !config.anix_file.is_file() {
        ui::banner("ANIX", "No ANIX config exists yet.");
        ui::dim_line(&format!(
            "Run 'anix init' to create {}.",
            config.anix_file_text()
        ));
        ui::blank();
        return;
    }
    let text_of = |key: &str| config.read_anix_option(key).unwrap_or_default();
    let raw_of = |key: &str| config.read_anix_raw(key).unwrap_or_default();
    let bool_of = |key: &str| config.read_anix_bool(key).unwrap_or_default();
    let or_dash = |value: String| {
        if value.is_empty() {
            "—".to_string()
        } else {
            value
        }
    };

    ui::banner("ANIX", &config.anix_file_text());
    ui::card_start("Current Settings");
    ui::kv("hostname", &or_dash(text_of("hostname")));
    ui::kv("timezone", &or_dash(text_of("timezone")));
    ui::line(format!(
        "  {BLUE}│{NC}  {DIM}{:<18}{NC}  {CYAN}{}{NC} / {DIM}{}{NC}",
        "keyboard",
        or_dash(text_of("keyboard.console")),
        or_dash(text_of("keyboard.xkb"))
    ));
    ui::kv("desktop", &or_dash(text_of("desktop")));
    ui::kv("wallpaper", &or_dash(text_of("wallpaper")));
    ui::kv("shell", &or_dash(text_of("shell")));
    ui::kv("allowUnfree", &or_dash(raw_of("allowUnfree")));
    ui::kv("gaming", &or_dash(bool_of("gaming.enable")));
    ui::kv("steam", &or_dash(bool_of("gaming.steam")));
    ui::kv(
        "big picture",
        &or_dash(bool_of("gaming.bigPictureShortcut")),
    );
    ui::kv("gamescope", &or_dash(bool_of("gaming.gamescopeSession")));
    ui::kv("controllers", &or_dash(bool_of("gaming.controllerSupport")));
    ui::kv("MangoHud", &or_dash(bool_of("gaming.mangohud")));
    ui::kv("GameMode", &or_dash(bool_of("gaming.gamemode")));
    ui::kv("vulkan tools", &or_dash(bool_of("gaming.vulkanTools")));
    ui::kv("launchers", &or_dash(bool_of("gaming.launchers")));
    ui::kv(
        "gaming autostart",
        &or_dash(bool_of("gaming.bigPictureAutostart")),
    );
    ui::card_end();

    ui::card_start("Services");
    ui::kv("Bluetooth", &or_dash(raw_of("services.bluetooth")));
    ui::kv("Flatpak", &or_dash(raw_of("services.flatpak")));
    ui::kv("Audio", &or_dash(raw_of("services.audio")));
    ui::kv("OpenSSH", &or_dash(raw_of("services.openssh")));
    ui::kv("GC", &or_dash(raw_of("garbageCollect.enable")));
    ui::card_end();

    ui::blank();
    ui::dim_line("Run 'anix set <key> <value>' to change a setting.");
    ui::dim_line("Run 'anix apply' to rebuild with the ANIX layer.");
    ui::blank();
}

/// `anix status`: what anix sees right now.
pub fn status(config: &Config) {
    let dirty = if git::is_dirty(config) { "yes" } else { "no" };
    let flake = if config.dir.join("flake.nix").is_file() {
        "present"
    } else {
        "missing"
    };
    let mut generation = "unknown".to_string();
    if config.current_system_link.exists() {
        generation = match fs::read_link(&config.current_system_link) {
            Ok(target) => target.display().to_string(),
            Err(_) => "active".into(),
        };
    }
    let anix_config = if config.anix_file.is_file() {
        "present"
    } else {
        "missing"
    };

    ui::banner("ANIX Status", "What ANIX sees right now.");
    ui::card_start("System");
    ui::kv("version", &config.version);
    ui::kv("config_dir", &config.dir_text());
    ui::kv("anix_config", anix_config);
    ui::kv("flake", flake);
    ui::kv("default_profile", &config.flake_config_name);
    ui::kv("generation", &generation);
    ui::card_end();

    ui::card_start("Snapshots");
    ui::kv(
        "git_repo",
        if git::is_repo(config, false) {
            "yes"
        } else {
            "no"
        },
    );
    ui::kv("branch", &git::branch_name(config));
    ui::kv("dirty", dirty);
    ui::kv("commits", &git::snapshot_count(config));
    ui::kv(
        "push",
        &git::tool_setting(config, "snapshots.push", "false"),
    );
    ui::card_end();

    let declared = config.declared_packages().len();
    let installed = packages::installed_names(config)
        .map(|names| names.len())
        .unwrap_or(0);
    ui::card_start("Packages");
    ui::kv("declared", &format!("{declared} in anix.packages"));
    ui::kv(
        "installed",
        &format!("{installed} with anix package install"),
    );
    ui::card_end();
    ui::blank();
}

/// `anix version`.
pub fn version(config: &Config) {
    ui::banner(
        &format!("ANIX v{}", config.version),
        "Abora/NixOS profile manager.",
    );
    ui::card_start("Runtime");
    ui::kv("config_dir", &config.dir_text());
    ui::kv("config", &config.anix_file_text());
    ui::kv("flake_config", &config.flake_config_name);
    ui::kv("git_branch", &git::branch_name(config));
    ui::kv("snapshots", &git::snapshot_count(config));
    ui::card_end();
    ui::blank();
}

/// `anix wallpapers`.
pub fn wallpapers(config: &Config) {
    ui::banner(
        "ANIX Wallpapers",
        "These names work with 'anix set wallpaper <name>'.",
    );
    ui::card_start("Available Wallpapers");
    for name in checks::wallpaper_candidates(&config.wallpaper_dir) {
        ui::card_line(&name);
    }
    ui::card_end();
    ui::blank();
}

/// `anix init`: create anix.nix if there isn't one.
pub fn init(config: &Config) {
    if config.anix_file.is_file() {
        ui::warning(&format!(
            "ANIX config already exists at {}.",
            config.anix_file_text()
        ));
        ui::dim_line("Use 'anix show' or edit the file directly.");
        ui::blank();
        return;
    }
    config.ensure_anix_file();
    ui::success(&format!("Created {}", config.anix_file_text()));
    ui::dim_line("Run 'anix apply' when you are ready.");
    ui::blank();
}

/// `anix edit`: open anix.nix in $EDITOR (or $VISUAL, or nano).
pub fn edit(config: &Config) {
    let pick = |name: &str| env::var(name).ok().filter(|v| !v.is_empty());
    let editor = pick("EDITOR")
        .or_else(|| pick("VISUAL"))
        .unwrap_or_else(|| "nano".into());
    config.ensure_anix_file();
    if !system::have(&editor) {
        ui::error(&format!("Editor not found: {editor}"));
        ui::dim_line("Set EDITOR or VISUAL, then run anix edit again.");
        ui::blank();
        exit(1);
    }
    let error = Command::new(&editor).arg(&config.anix_file).exec();
    ui::error(&format!("Could not run {editor}: {error}"));
    exit(1);
}

/// `anix quickstart`: create anix.nix, offer snapshot history, show the status.
pub fn quickstart(config: &Config) {
    ui::banner("ANIX Quickstart", "Prepare the friendly NixOS layer.");
    config.ensure_anix_file();
    ui::success(&format!(
        "ANIX config is present: {}",
        config.anix_file_text()
    ));
    if git::is_repo(config, false) {
        ui::success(&format!("Snapshot repo is ready: {}", config.dir_text()));
    } else {
        ui::warning("Snapshot repo is not initialized.");
        if crate::commands::confirm("Initialize local snapshot history now?", true) {
            git::ensure_repo(config);
            ui::success("Snapshot repo is ready.");
        }
    }
    ui::blank();
    status(config);
    let name = &config.flake_config_name;
    ui::dim_line(&format!(
        "Next: run 'anix diff nix {name}' or 'anix switch nix {name}'."
    ));
    ui::blank();
}

/// The local guides: ANIX, Packages, Abora tools, Recovery.
pub fn doc_files() -> [String; 4] {
    let var = |name: &str, fallback: String| env::var(name).unwrap_or(fallback);
    let dir = var("ANIX_DOCS_DIR", "/etc/abora/docs/wiki".into());
    [
        var("ANIX_DOC_FILE", format!("{dir}/ANIX-V1.md")),
        var("ANIX_PACKAGES_DOC_FILE", format!("{dir}/Packages.md")),
        var("ANIX_ABORA_TOOLS_DOC_FILE", format!("{dir}/Abora-Tools.md")),
        var("ANIX_RECOVERY_DOC_FILE", format!("{dir}/Recovery.md")),
    ]
}

/// `anix docs`: where the local documentation is.
pub fn docs() {
    let [anix, packages, tools, recovery] = doc_files();
    ui::banner(
        "ANIX Docs",
        "Local documentation for ANIX and optional companion tools.",
    );
    ui::card_start("Docs");
    ui::kv("ANIX", &anix);
    ui::kv("Packages", &packages);
    ui::kv("Abora tools", &tools);
    ui::kv("Recovery", &recovery);
    ui::card_end();
    ui::blank();
    ui::dim_line("Packaged docs can live anywhere; override the paths with ANIX_* env vars.");
    ui::blank();
}

/// `anix service <action> <unit>`: systemctl, as root.
pub fn service(args: &[String]) {
    let action = args
        .first()
        .filter(|a| !a.is_empty())
        .map(String::as_str)
        .unwrap_or("status");
    let unit = args.get(1).map(String::as_str).unwrap_or("");
    if unit.is_empty() {
        ui::error("Usage: anix service <start|stop|restart|status|enable|disable> <unit>");
        exit(1);
    }
    let mut command = match action {
        "start" | "stop" | "restart" | "status" => system::as_root("systemctl", &[action, unit]),
        "enable" | "disable" => system::as_root("systemctl", &[action, "--now", unit]),
        _ => {
            ui::error(&format!("Unknown service action: {action}"));
            exit(1);
        }
    };
    exit(system::run(&mut command));
}

/// `anix history` and `anix undo`: Abora's transaction engine.
pub fn abt(action: &str, args: &[String]) {
    if !system::have("abora-abt") {
        ui::error("Abora's transaction engine (abora-abt) isn't installed here.");
        ui::dim_line("Generations are still there: anix generations, anix rollback nix");
        exit(1);
    }
    let mut words: Vec<String> = Vec::new();
    if action == "undo" {
        // --keep-edits: a change that failed and was rolled back kept the edits
        // that broke it; this puts them back to fix, then apply again.
        if args.len() == 2 && args[0] == "--keep-edits" {
            words.extend(["restore-edits".to_string(), args[1].clone()]);
        } else if args.len() == 1 {
            words.extend(["undo".to_string(), args[0].clone()]);
        } else {
            ui::error(
                "Usage: anix undo <id> | anix undo --keep-edits <id>   (ids from 'anix history')",
            );
            exit(1);
        }
    } else {
        words.push(action.to_string());
        words.extend(args.iter().cloned());
    }
    exit(system::run(&mut system::as_root("abora-abt", &words)));
}
