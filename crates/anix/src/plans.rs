//! ANIX v2: plans and language adapters. A plan is a list of anix
//! operations (set, enable, disable, package.add, package.remove) written as
//! JSON, or produced from a .anix file, a .yaml file or an installed
//! language adapter. `anix run`, `apply-plan`, `validate-plan`, `diff-plan`
//! and `anix language`. Ported from anix.sh.
//!
//! The plan's shape is checked by abora-plan-tool, as in the Shell anix.

use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use abora_core::ui::{self, GREEN, NC, RED, YELLOW};

use crate::checks;
use crate::commands::confirm;
use crate::config::Config;
use crate::git;
use crate::rebuild;
use crate::system;

const PLAN_VERSION: &str = "1";
const YAML_WARNING: &str = "ANIX YAML is experimental and unstable. Bugs will only be fixed in future patches or Abora OS v5.0. Use .anix files for anything important.";

fn plan_tool() -> String {
    env::var("ABORA_PLAN_TOOL_BIN")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "abora-plan-tool".into())
}

/// Like `$(...)` in a shell: the text without its trailing newlines.
fn strip_newlines(text: &str) -> String {
    text.trim_end_matches('\n').to_string()
}

/// Run it with `stdin` as its input; stdout and stderr together, like `2>&1`.
fn run_merged(mut command: Command, stdin: Vec<u8>) -> (i32, String) {
    let Ok((mut reader, writer)) = std::io::pipe() else {
        return (1, String::new());
    };
    let Ok(writer_copy) = writer.try_clone() else {
        return (1, String::new());
    };
    command
        .stdout(writer_copy)
        .stderr(writer)
        .stdin(Stdio::piped());
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return (127, format!("{error}")),
    };
    // The Command still holds the pipe's write ends: without dropping them,
    // reading would never see the end of the output.
    drop(command);
    if let Some(mut pipe) = child.stdin.take() {
        std::thread::spawn(move || {
            use std::io::Write;
            let _ = pipe.write_all(&stdin);
        });
    }
    let mut output = Vec::new();
    let _ = reader.read_to_end(&mut output);
    let status = child.wait().map(|s| system::code(&s)).unwrap_or(1);
    (status, String::from_utf8_lossy(&output).into_owned())
}

// ── Language adapters ─────────────────────────────────────────────────────────

fn language_dirs() -> (PathBuf, PathBuf) {
    let home = env::var("HOME").unwrap_or_default();
    let user = env::var("ANIX_USER_LANGUAGE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(format!("{home}/.config/anix/languages")));
    let system = env::var("ANIX_SYSTEM_LANGUAGE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/etc/anix/languages"));
    (user, system)
}

/// The *.json manifests, the user's first, each folder sorted.
fn adapter_manifests() -> Vec<PathBuf> {
    let (user, system) = language_dirs();
    let mut all = Vec::new();
    for dir in [user, system] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|e| e == "json") && path.is_file())
            .filter(|path| {
                !path
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            })
            .collect();
        found.sort();
        all.extend(found);
    }
    all
}

fn read_manifest(path: &Path) -> Option<serde_json::Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

/// A JSON value as `jq -r` prints it; None for null and false (`// empty`).
fn jq_text(value: Option<&serde_json::Value>) -> Option<String> {
    match value? {
        serde_json::Value::Null | serde_json::Value::Bool(false) => None,
        serde_json::Value::String(text) => Some(text.clone()),
        other => Some(other.to_string()),
    }
}

fn manifest_id(manifest: &serde_json::Value) -> String {
    jq_text(manifest.get("id")).unwrap_or_default()
}

/// The adapter's command words (`.command[]`).
fn manifest_command(manifest: &serde_json::Value) -> Vec<String> {
    match manifest.get("command") {
        Some(serde_json::Value::Array(items)) => items
            .iter()
            .filter_map(|item| jq_text(Some(item)))
            .collect(),
        _ => Vec::new(),
    }
}

/// The manifest for an adapter id or file extension (like ".toml").
fn find_adapter(selector: &str) -> Option<PathBuf> {
    for path in adapter_manifests() {
        let Some(manifest) = read_manifest(&path) else {
            continue;
        };
        if manifest_id(&manifest) == selector {
            return Some(path);
        }
        if let Some(serde_json::Value::Array(extensions)) = manifest.get("extensions") {
            if extensions
                .iter()
                .any(|e| jq_text(Some(e)).as_deref() == Some(selector))
            {
                return Some(path);
            }
        }
    }
    None
}

fn adapter_ready(manifest: &serde_json::Value) -> bool {
    manifest_command(manifest)
        .first()
        .is_some_and(|first| !first.is_empty() && system::have(first))
}

fn adapter_status(path: &Path) -> String {
    let Some(manifest) = read_manifest(path) else {
        return "manifest is not valid JSON".into();
    };
    let version = jq_text(manifest.get("planVersion")).unwrap_or_default();
    if version != PLAN_VERSION {
        let shown = if version.is_empty() {
            "missing".to_string()
        } else {
            version
        };
        return format!("unsupported planVersion ({shown})");
    }
    let first = manifest_command(&manifest)
        .first()
        .cloned()
        .unwrap_or_default();
    if first.is_empty() {
        return "manifest has no command".into();
    }
    if !system::have(&first) {
        return format!("'{first}' not found on PATH");
    }
    "ready".into()
}

// ── Getting a plan ────────────────────────────────────────────────────────────

/// A plan from a .anix or .yaml file, through abora-plan-tool.
fn built_in_plan(file: &str, kind: &str) -> String {
    let tool = plan_tool();
    system::require(&tool);
    if kind == "build-yaml" {
        ui::set_stdout_to_stderr(true);
        ui::warning(YAML_WARNING);
        ui::set_stdout_to_stderr(false);
    }
    let input = fs::read(file).unwrap_or_default();
    let mut command = Command::new(&tool);
    command.args([kind, "--expected-version", PLAN_VERSION]);
    let (status, output) = run_merged(command, input);
    let output = strip_newlines(&output);
    if status != 0 {
        ui::error(&format!("{file}:{output}"));
        exit(1);
    }
    output
}

/// The plan for a source file, by its extension or `--language`. Like the
/// Shell (where this runs inside `$(...)`), only error lines show on failure.
fn plan_from_source(file: &str, language: &str) -> String {
    if !Path::new(file).is_file() {
        ui::error(&format!("File not found: {file}"));
        exit(1);
    }
    let mut selector = language.to_string();
    if selector.is_empty() {
        if file.ends_with(".anix") {
            return built_in_plan(file, "build-native");
        }
        if file.ends_with(".yaml") || file.ends_with(".yml") {
            return built_in_plan(file, "build-yaml");
        }
        match file.rfind('.') {
            Some(at) => selector = file[at..].to_string(),
            None => {
                ui::error(&format!(
                    "Cannot infer a language for '{file}' — pass --language."
                ));
                exit(1);
            }
        }
    }
    if selector == "anix" {
        return built_in_plan(file, "build-native");
    }
    if selector == "yaml" {
        return built_in_plan(file, "build-yaml");
    }
    let Some(path) = find_adapter(&selector) else {
        ui::error(&format!("No language adapter found for '{selector}'."));
        exit(1);
    };
    let manifest = read_manifest(&path).unwrap_or(serde_json::Value::Null);
    if !adapter_ready(&manifest) {
        ui::error(&format!(
            "Language adapter '{selector}' is installed but its command is not on PATH."
        ));
        exit(1);
    }
    let words = manifest_command(&manifest);
    let mut command = Command::new(&words[0]);
    command.args(&words[1..]).arg(file).stderr(Stdio::inherit());
    match command.output() {
        Ok(output) if output.status.success() => {
            strip_newlines(&String::from_utf8_lossy(&output.stdout))
        }
        _ => {
            ui::error(&format!("Language adapter failed: {selector}"));
            exit(1);
        }
    }
}

/// One plan step: the operation and its one or two fields.
struct Step {
    op: String,
    first: String,
    second: String,
}

/// A `op<TAB>field<TAB>value` line, split the way `IFS=$'\t' read` does.
fn parse_step(line: &str) -> Step {
    let line = line.trim_matches('\t');
    let (op, rest) = line.split_once('\t').unwrap_or((line, ""));
    let rest = rest.trim_start_matches('\t');
    let (first, second) = rest.split_once('\t').unwrap_or((rest, ""));
    Step {
        op: op.to_string(),
        first: first.to_string(),
        second: second.trim_start_matches('\t').to_string(),
    }
}

struct Plan {
    language: String,
    steps: Vec<Step>,
}

/// Check a plan with abora-plan-tool, then the feature names; errors are
/// printed. None when it isn't valid.
fn parse_plan(plan: &str) -> Option<Plan> {
    let tool = plan_tool();
    system::require(&tool);
    let mut command = Command::new(&tool);
    command.args(["parse", "--expected-version", PLAN_VERSION]);
    let (status, output) = run_merged(command, format!("{plan}\n").into_bytes());
    let output = strip_newlines(&output);
    if status != 0 {
        for line in output.lines() {
            if !line.is_empty() {
                ui::error(line);
            }
        }
        return None;
    }
    let (header, rest) = output.split_once('\n').unwrap_or((output.as_str(), ""));
    let language = header
        .strip_prefix("language\t")
        .unwrap_or(header)
        .to_string();
    let steps: Vec<Step> = if rest.is_empty() {
        Vec::new()
    } else {
        rest.split('\n').map(parse_step).collect()
    };

    let mut failures = 0;
    for (index, step) in steps.iter().enumerate() {
        if (step.op == "enable" || step.op == "disable")
            && checks::feature_key(&step.first).is_none()
        {
            ui::error(&format!(
                "operation {index}: unknown feature '{}'",
                step.first
            ));
            failures += 1;
        }
    }
    if failures > 0 {
        return None;
    }
    Some(Plan { language, steps })
}

// ── Applying a plan ───────────────────────────────────────────────────────────

/// A new file next to `path` named `<path>.plan.XXXXXX`, holding a copy of it
/// with the same permissions. (The Shell's mktemp copy was 0600, and moving it
/// back left anix.nix readable by root only.)
fn staged_copy(path: &Path) -> PathBuf {
    let staged = system::new_unique_file(&format!("{}.plan", path.display()), "");
    let copied = fs::read(path).and_then(|text| fs::write(&staged, text));
    if let Err(error) = copied {
        ui::error(&format!("Can't write {}: {error}", staged.display()));
        exit(1);
    }
    if let Ok(meta) = fs::metadata(path) {
        let _ = fs::set_permissions(&staged, meta.permissions());
    }
    staged
}

fn apply_plan(config: &Config, plan: &str, skip_confirm: bool) {
    let Some(plan) = parse_plan(plan) else {
        ui::error("Refusing to apply an invalid plan.");
        exit(1);
    };
    let count = plan.steps.len();
    if count == 0 {
        ui::warning("Plan has no operations.");
        return;
    }
    let language = if plan.language.is_empty() {
        "unknown"
    } else {
        plan.language.as_str()
    };
    ui::banner(
        "ANIX Plan",
        &format!("{count} operation(s) from {language}"),
    );

    system::need_root();
    config.ensure_anix_file();
    let staged = staged_copy(&config.anix_file);

    // Each step runs as its own anix on the staged copy (the Shell ran each in
    // a subshell), so a failing step stops here instead of ending anix.
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("anix"));
    let mut failed: Option<(usize, i32)> = None;
    for (index, step) in plan.steps.iter().enumerate() {
        let words: Vec<&str> = match step.op.as_str() {
            "set" => vec!["set", &step.first, &step.second],
            "enable" => vec!["enable", &step.first],
            "disable" => vec!["disable", &step.first],
            "package.add" => vec!["package", "add", &step.first],
            "package.remove" => vec!["package", "remove", &step.first],
            _ => continue,
        };
        let mut command = Command::new(&exe);
        command.args(&words).env("ANIX_CONFIG_FILE", &staged);
        let status = system::run(&mut command);
        if status != 0 {
            failed = Some((index, status));
            break;
        }
    }

    if let Some((index, status)) = failed {
        let _ = fs::remove_file(&staged);
        ui::error(&format!(
            "Plan operation {} of {count} failed; no changes were written to {}.",
            index + 1,
            config.anix_file_text()
        ));
        exit(status);
    }
    if let Err(error) = fs::rename(&staged, &config.anix_file) {
        ui::error(&format!("Can't write {}: {error}", config.anix_file_text()));
        exit(1);
    }

    if !skip_confirm && !confirm("Apply this plan with 'nixos-rebuild switch'?", false) {
        ui::warning(&format!(
            "Plan written to {} but not applied — run 'anix apply' when ready.",
            config.anix_file_text()
        ));
        ui::blank();
        return;
    }
    rebuild::apply(config);
}

/// The file's text, as `$(cat file)` gives it.
fn read_plan_file(file: &str) -> String {
    strip_newlines(&String::from_utf8_lossy(
        &fs::read(file).unwrap_or_default(),
    ))
}

fn file_given(file: Option<&String>) -> Option<String> {
    file.filter(|f| !f.is_empty() && Path::new(f.as_str()).is_file())
        .cloned()
}

/// `anix validate-plan <plan.json>`.
pub fn validate_plan(args: &[String]) {
    let Some(file) = file_given(args.first()) else {
        ui::error("Usage: anix validate-plan <plan.json>");
        exit(1);
    };
    match parse_plan(&read_plan_file(&file)) {
        Some(plan) => {
            ui::success(&format!(
                "Plan is valid: {} operation(s).",
                plan.steps.len()
            ));
            ui::blank();
        }
        None => {
            ui::error("Plan is invalid.");
            exit(1);
        }
    }
}

/// `anix apply-plan <plan.json> [--yes]`.
pub fn apply_plan_file(config: &Config, args: &[String]) {
    let yes = matches!(args.get(1).map(String::as_str), Some("--yes" | "-y"));
    let Some(file) = file_given(args.first()) else {
        ui::error("Usage: anix apply-plan <plan.json> [--yes]");
        exit(1);
    };
    apply_plan(config, &read_plan_file(&file), yes);
}

/// `anix run <file> [--language <id>] [--yes]`.
pub fn run(config: &Config, args: &[String]) {
    let file = args.first().cloned().unwrap_or_default();
    let mut language = String::new();
    let mut yes = false;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--language" => {
                let Some(value) = args.get(index + 1).filter(|v| !v.is_empty()) else {
                    ui::error("Usage: anix run <file> [--language <id>] [--yes]");
                    exit(1);
                };
                language = value.clone();
                index += 2;
            }
            "--yes" | "-y" => {
                yes = true;
                index += 1;
            }
            other => {
                ui::error(&format!("Unknown option: {other}"));
                exit(1);
            }
        }
    }
    if file.is_empty() {
        ui::error("Usage: anix run <file> [--language <id>] [--yes]");
        exit(1);
    }
    let plan = plan_from_source(&file, &language);
    apply_plan(config, &plan, yes);
}

/// Whether an `anix.packages = with pkgs; [ ... ]` line lists `name`: inside
/// the brackets, a space or `[` before it and a space or `]` after it. The
/// name is matched as written; the Shell's grep read `.` and `+` in it as
/// regex operators.
fn listed_package(text: &str, name: &str) -> bool {
    let start = "anix.packages = with pkgs; [";
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | 0x0b | 0x0c);
    for line in text.lines() {
        for (at, _) in line.match_indices(start) {
            let after = &line[at + start.len()..];
            // Up to and with the first `]`.
            let list = match after.find(']') {
                Some(end) => &after[..=end],
                None => after,
            };
            let bytes = list.as_bytes();
            for (position, _) in list.match_indices(name) {
                let before_ok =
                    position > 0 && (space(bytes[position - 1]) || bytes[position - 1] == b'[');
                let next = bytes.get(position + name.len()).copied();
                let after_ok = next.is_some_and(|b| space(b) || b == b']');
                if before_ok && after_ok {
                    return true;
                }
            }
        }
    }
    false
}

/// `anix diff-plan <file>`: what a plan would change, without changing it.
pub fn diff_plan(config: &Config, args: &[String]) {
    let Some(file) = file_given(args.first()) else {
        ui::error("Usage: anix diff-plan <file>");
        exit(1);
    };
    let text = read_plan_file(&file);
    let is_json = matches!(
        serde_json::from_str::<serde_json::Value>(&text),
        Ok(value) if !matches!(value, serde_json::Value::Null | serde_json::Value::Bool(false))
    );
    let plan_text = if is_json {
        text
    } else {
        plan_from_source(&file, "")
    };
    let Some(plan) = parse_plan(&plan_text) else {
        ui::error("Refusing to diff an invalid plan.");
        exit(1);
    };
    let language = if plan.language.is_empty() {
        "unknown"
    } else {
        plan.language.as_str()
    };
    ui::banner("ANIX Plan Diff", language);

    let anix_text = if config.anix_file.is_file() {
        config.read_anix()
    } else {
        String::new()
    };
    let have_file = config.anix_file.is_file();
    for step in &plan.steps {
        match step.op.as_str() {
            "set" => {
                let current = if have_file {
                    config.read_anix_option(&step.first).unwrap_or_default()
                } else {
                    String::new()
                };
                let label = if current.is_empty() {
                    "ADD"
                } else if current == step.second {
                    "SAME"
                } else {
                    "CHANGE"
                };
                let mut line = format!("  {label:<7} set {} = \"{}\"", step.first, step.second);
                if label == "CHANGE" {
                    line.push_str(&format!(" (was \"{current}\")"));
                }
                ui::line(line);
            }
            "enable" | "disable" => {
                let wanted = if step.op == "enable" { "true" } else { "false" };
                let key = checks::feature_key(&step.first).unwrap_or("");
                let current = if key == "gaming.kernel" {
                    match config.read_anix_option("gaming.kernel").as_deref() {
                        Some("cachyos") => "true".to_string(),
                        Some("default") => "false".to_string(),
                        _ => String::new(),
                    }
                } else {
                    config.read_anix_bool(key).unwrap_or_default()
                };
                let label = |current: &str| {
                    if current.is_empty() {
                        if wanted == "true" {
                            "ADD"
                        } else {
                            "REMOVE"
                        }
                    } else if current == wanted {
                        "SAME"
                    } else {
                        "CHANGE"
                    }
                };
                ui::line(format!(
                    "  {:<7} {} {}",
                    label(&current),
                    step.op,
                    step.first
                ));
                for (dependency, _) in diff_dependencies(wanted == "true", key) {
                    if dependency == key {
                        continue;
                    }
                    let dependency_current = config.read_anix_bool(dependency).unwrap_or_default();
                    let dependency_label = label(&dependency_current);
                    if dependency_label == "SAME" {
                        continue;
                    }
                    let verb = if wanted == "true" {
                        "enable"
                    } else {
                        "disable"
                    };
                    ui::line(format!(
                        "          also {dependency_label} {verb} {dependency}"
                    ));
                }
            }
            "package.add" => {
                let label = if have_file && listed_package(&anix_text, &step.first) {
                    "SAME"
                } else {
                    "ADD"
                };
                ui::line(format!("  {label:<7} package {}", step.first));
            }
            "package.remove" => {
                let label = if have_file && listed_package(&anix_text, &step.first) {
                    "REMOVE"
                } else {
                    "SAME"
                };
                ui::line(format!("  {label:<7} package {}", step.first));
            }
            _ => {}
        }
    }
    ui::blank();
}

/// The dependencies diff-plan reports: the gaming ones, plus the Gaming
/// Kernel needing the gaming layer.
fn diff_dependencies(wanted: bool, key: &str) -> Vec<(&'static str, bool)> {
    if wanted && key == "gaming.kernel" {
        return vec![("gaming.enable", true)];
    }
    checks::gaming_dependencies(wanted, key)
}

// ── anix language ─────────────────────────────────────────────────────────────

fn language_row(color: &str, id: &str, name: &str, status: &str, command: &str, detail: &str) {
    ui::line(format!(
        "  {color}{id:<10}  {name:<12}  {status:<10}  {command:<18}  {detail}{NC}"
    ));
}

/// `anix language [list|use <id>]`.
pub fn language(config: &Config, args: &[String]) {
    let action = args.first().map(String::as_str).unwrap_or("list");
    match action {
        "list" => {
            let current = git::tool_setting(config, "language", "anix");
            ui::banner("ANIX Languages", "Frontends that can produce an ANIX Plan.");
            language_row(ui::DIM, "ID", "NAME", "STATUS", "COMMAND", "DETAIL");
            let marker = |id: &str| if current == id { " (default)" } else { "" };
            language_row(
                GREEN,
                "anix",
                "ANIX Native",
                "ready",
                "built in",
                &format!("no adapter needed{}", marker("anix")),
            );
            language_row(
                YELLOW,
                "yaml",
                "ANIX YAML",
                "ready",
                "built in",
                &format!("UNSTABLE, experimental: .yaml/.yml files{}", marker("yaml")),
            );
            let mut seen: Vec<String> = Vec::new();
            for path in adapter_manifests() {
                let manifest = read_manifest(&path);
                let id = manifest.as_ref().map(manifest_id).unwrap_or_default();
                if id.is_empty() {
                    language_row(
                        RED,
                        "?",
                        "?",
                        "invalid",
                        "-",
                        &format!("malformed manifest: {}", path.display()),
                    );
                    continue;
                }
                if seen.contains(&id) {
                    continue;
                }
                seen.push(id.clone());
                let manifest = manifest.unwrap_or(serde_json::Value::Null);
                let name = jq_text(manifest.get("name")).unwrap_or_else(|| id.clone());
                let command = match manifest.get("command") {
                    Some(serde_json::Value::Array(items)) => {
                        jq_text(items.first()).unwrap_or_else(|| "-".into())
                    }
                    _ => "-".into(),
                };
                let mut reason = adapter_status(&path);
                let (color, status) = if reason == "ready" {
                    reason = path.display().to_string();
                    (GREEN, "ready")
                } else {
                    (RED, "not ready")
                };
                if id == current {
                    reason.push_str(" (default)");
                }
                language_row(color, &id, &name, status, &command, &reason);
            }
            ui::blank();
            if seen.is_empty() {
                let (user, system) = language_dirs();
                ui::dim_line(&format!(
                    "No installed adapters in {} or {}.",
                    user.display(),
                    system.display()
                ));
            }
            ui::dim_line("Run 'anix language use <id>' to change the default for 'anix run'.");
            ui::blank();
        }
        "use" => {
            let id = args.get(1).map(String::as_str).unwrap_or("");
            if id.is_empty() {
                ui::error("Usage: anix language use <id>");
                exit(1);
            }
            if id != "anix" && id != "yaml" && find_adapter(id).is_none() {
                ui::error(&format!("Unknown language: {id}"));
                ui::dim_line("Run 'anix language list' to see installed adapters.");
                exit(1);
            }
            git::set_tool_setting(config, "language", id);
            if id == "yaml" {
                ui::warning(YAML_WARNING);
            }
            ui::success(&format!("Default language set to '{id}'."));
            ui::blank();
        }
        _ => {
            ui::error("Usage: anix language <list|use> [id]");
            exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_split_like_read() {
        let step = parse_step("set\thostname\tmy box");
        assert_eq!(
            (step.op.as_str(), step.first.as_str(), step.second.as_str()),
            ("set", "hostname", "my box")
        );
        let step = parse_step("enable\tbluetooth");
        assert_eq!(
            (step.op.as_str(), step.first.as_str(), step.second.as_str()),
            ("enable", "bluetooth", "")
        );
    }

    #[test]
    fn listed_packages() {
        let text = "  anix.packages = with pkgs; [ firefox git ];\n";
        assert!(listed_package(text, "firefox"));
        assert!(listed_package(text, "git"));
        assert!(!listed_package(text, "fire"));
        assert!(!listed_package(
            "anix.packages = with pkgs; [firefox];",
            "firefox"
        ));
        assert!(!listed_package("x = [ firefox ];", "firefox"));
    }
}
