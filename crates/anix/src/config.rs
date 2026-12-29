//! Where anix's files are, creating anix.nix, opening the ABT transaction,
//! and getting root: the shared groundwork of every command that changes
//! the config. Mirrors anix.sh (paths, ensure_anix_file, run_as_root).

use std::env;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{exit, Command, Stdio};

use abora_core::ui;

/// The same PATH prefix anix.sh puts first, so system tools are found the same way.
const SYSTEM_PATH: &str = "/run/wrappers/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

const TEMPLATE: &str = include_str!("template.nix");

/// ANIX_* overrides accept these spellings for "yes", like anix.sh's is_yes.
pub fn is_yes(value: Option<String>) -> bool {
    matches!(
        value.as_deref(),
        Some("1" | "yes" | "true" | "on" | "y" | "Y" | "YES" | "TRUE" | "ON")
    )
}

pub fn put_system_path_first() {
    let current = env::var("PATH").unwrap_or_default();
    env::set_var("PATH", format!("{SYSTEM_PATH}:{current}"));
}

/// Every path anix reads or writes, each with its ANIX_* override.
pub struct Config {
    pub dir: PathBuf,
    pub anix_file: PathBuf,
    pub abora_local_file: PathBuf,
    pub wallpaper_dir: PathBuf,
}

impl Config {
    pub fn from_env() -> Config {
        let dir =
            PathBuf::from(env::var("ANIX_SYSTEM_CONFIG").unwrap_or_else(|_| "/etc/nixos".into()));
        let anix_file = env::var("ANIX_CONFIG_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| dir.join("anix.nix"));
        let wallpaper_dir = PathBuf::from(
            env::var("ANIX_WALLPAPER_DIR").unwrap_or_else(|_| "/etc/abora/wallpapers".into()),
        );
        Config {
            abora_local_file: dir.join("abora-local.nix"),
            dir,
            anix_file,
            wallpaper_dir,
        }
    }

    pub fn anix_file_text(&self) -> String {
        self.anix_file.display().to_string()
    }

    pub fn read_anix(&self) -> String {
        fs::read_to_string(&self.anix_file).unwrap_or_default()
    }

    /// Replace anix.nix in one step (write a temporary file, then rename it),
    /// keeping its permissions.
    pub fn write_anix(&self, text: &str) {
        if let Err(error) = write_atomically(&self.anix_file, text) {
            ui::error(&format!("Can't write {}: {error}", self.anix_file_text()));
            exit(1);
        }
    }

    /// `abora.<key> = "<value>";` from abora-local.nix (written by the installer).
    pub fn read_abora_option(&self, key: &str) -> Option<String> {
        let text = fs::read_to_string(&self.abora_local_file).ok()?;
        first_string_setting(&text, "abora", key)
    }

    /// `anix.<key> = "<value>";` from anix.nix, read line by line like anix.sh's read_anix_option.
    pub fn read_anix_option(&self, key: &str) -> Option<String> {
        first_string_setting(&self.read_anix(), "anix", key)
    }

    /// The installer's desktop, else the one anix set, else "unknown".
    pub fn current_desktop(&self) -> String {
        self.read_abora_option("desktop")
            .or_else(|| self.read_anix_option("desktop"))
            .unwrap_or_else(|| "unknown".into())
    }

    /// Create anix.nix from the template if it's missing (seeded from what the
    /// installer chose), or repair an old header that doesn't take `pkgs`.
    pub fn ensure_anix_file(&self) {
        need_root();
        if self.anix_file.is_file() {
            self.repair_module_args();
            return;
        }
        if let Err(error) = fs::create_dir_all(&self.dir) {
            ui::error(&format!("Can't create {}: {error}", self.dir.display()));
            exit(1);
        }
        let seed = |key: &str, fallback: &str| {
            self.read_abora_option(key)
                .unwrap_or_else(|| fallback.into())
        };
        let console = seed("keyboard.console", "us");
        let values = [
            ("hostname", seed("hostname", "abora")),
            ("timezone", seed("timezone", "UTC")),
            ("keyboard_console", console.clone()),
            ("keyboard_xkb", seed("keyboard.xkb", &console)),
            ("desktop", seed("desktop", "gnome")),
            ("wallpaper", seed("wallpaper", "titlis-alps.jpg")),
        ];
        let text = fill_template(TEMPLATE, &values);
        if let Err(error) = fs::write(&self.anix_file, text) {
            ui::error(&format!("Can't write {}: {error}", self.anix_file_text()));
            exit(1);
        }
    }

    /// Older anix.nix files have a `{ ... }:` header without `pkgs`, which breaks
    /// as soon as the body says `with pkgs;`. Add `pkgs, ` to it, touching
    /// nothing else. (anix.sh's repair_anix_module_args.)
    fn repair_module_args(&self) {
        let text = self.read_anix();
        if !mentions_with_pkgs(&text) {
            return;
        }
        let Some(header) = text.lines().find(|line| is_arg_header(line)) else {
            return;
        };
        if has_word(header, "pkgs") {
            return;
        }
        let mut out = String::with_capacity(text.len() + 6);
        let mut done = false;
        for line in text.split_inclusive('\n') {
            let indent_len = line.len() - line.trim_start_matches([' ', '\t']).len();
            if !done && line[indent_len..].starts_with('{') {
                let after_brace = &line[indent_len + 1..];
                let rest = after_brace.trim_start_matches(|c: char| c.is_whitespace() && c != '\n');
                out.push_str(&line[..indent_len]);
                out.push_str("{ pkgs, ");
                out.push_str(rest);
                done = true;
            } else {
                out.push_str(line);
            }
        }
        self.write_anix(&out);
    }

    /// Open (or join) the ABT transaction that snapshots the config before an
    /// edit, so `abora-abt` can undo it. Skipped when ABT isn't installed.
    pub fn abt_pending(&self) {
        if matches!(
            env::var("ABORA_NO_ABT").as_deref(),
            Ok("1" | "yes" | "true")
        ) {
            return;
        }
        if find_in_path("abora-abt").is_none() {
            return;
        }
        let mut command = Command::new("abora-abt");
        command
            .args(["pending", "--name", "anix config changes", "--config"])
            .arg(&self.dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if is_yes(env::var("ANIX_NO_SUDO").ok()) {
            if let Ok(root_path) = env::var("ANIX_ROOT_PATH") {
                command.env("PATH", root_path);
            }
        }
        let _ = command.status();
    }
}

/// Replace each `${name}` in the template with its value, in one pass (like
/// the shell's here-document), so a value that itself looks like `${...}`
/// is written as it is.
fn fill_template(template: &str, values: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len() + 64);
    let mut rest = template;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let found = after.find('}').and_then(|end| {
            let name = &after[..end];
            values
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (end, value))
        });
        match found {
            Some((end, value)) => {
                out.push_str(value);
                rest = &after[end + 1..];
            }
            None => {
                out.push_str("${");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The value of the first `<prefix>.<key> = "<value>";` line, like the sed in
/// anix.sh: the value is everything up to the next quote, which must be
/// followed by ";" (anything may come after that).
fn first_string_setting(text: &str, prefix: &str, key: &str) -> Option<String> {
    let name = format!("{prefix}.{key}");
    for line in text.lines() {
        let Some(rest) = line.trim_start_matches([' ', '\t']).strip_prefix(&name) else {
            continue;
        };
        let rest = rest.trim_start_matches([' ', '\t']);
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let Some(rest) = rest.trim_start_matches([' ', '\t']).strip_prefix('"') else {
            continue;
        };
        let Some(end) = rest.find('"') else {
            continue;
        };
        if end > 0 && rest[end + 1..].starts_with(';') {
            return Some(rest[..end].to_string());
        }
    }
    None
}

/// Whether the text says `with pkgs;` anywhere (with any spacing).
fn mentions_with_pkgs(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find("with") {
        let after = &rest[at + 4..];
        let spaced = after.trim_start();
        if spaced.len() < after.len() {
            if let Some(tail) = spaced.strip_prefix("pkgs") {
                if tail.trim_start().starts_with(';') {
                    return true;
                }
            }
        }
        rest = after;
    }
    false
}

/// A one-line module header like `{ lib, ... }:`.
fn is_arg_header(line: &str) -> bool {
    let line = line.trim_start().trim_end();
    let Some(inner) = line.strip_prefix('{').and_then(|l| l.strip_suffix("}:")) else {
        return false;
    };
    !inner.contains(['{', '}'])
}

fn has_word(text: &str, word: &str) -> bool {
    let is_word_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(word).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + word.len()..].chars().next();
        !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
    })
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

/// The effective user id, read from /proc so no unsafe code is needed.
fn effective_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    line.split_whitespace().nth(2)?.parse().ok()
}

/// Changing the config needs root. Like anix.sh's run_as_root: ANIX_NO_SUDO
/// (tests) runs as the current user; otherwise re-run this same command
/// through sudo, once, before the first change.
pub fn need_root() {
    if is_yes(env::var("ANIX_NO_SUDO").ok()) || effective_uid() == Some(0) {
        return;
    }
    if find_in_path("sudo").is_none() {
        ui::error("This command needs root privileges.");
        exit(1);
    }
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("anix"));
    let error = Command::new("sudo")
        .arg(exe)
        .args(env::args_os().skip(1))
        .exec();
    ui::error(&format!("Could not run sudo: {error}"));
    exit(1);
}

fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let target = fs::canonicalize(path)?;
    let permissions = fs::metadata(&target)?.permissions();
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "anix.nix".into());
    let temp = target.with_file_name(format!(".{name}.anix-{}", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&temp)?;
        file.write_all(text.as_bytes())?;
        file.set_permissions(permissions)?;
        file.sync_all()?;
        fs::rename(&temp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_settings_read_like_the_sed() {
        let text = "  abora.desktop = \"gnome\"; # c\n  abora.hostname=\"\";\n  abora.hostname = \"box\";\n";
        assert_eq!(
            first_string_setting(text, "abora", "desktop").as_deref(),
            Some("gnome")
        );
        // An empty value doesn't count (the sed needs at least one character).
        assert_eq!(
            first_string_setting(text, "abora", "hostname").as_deref(),
            Some("box")
        );
        assert_eq!(first_string_setting(text, "abora", "timezone"), None);
        assert_eq!(
            first_string_setting("  abora.desktopX = \"a\";", "abora", "desktop"),
            None
        );
    }

    #[test]
    fn template_is_filled_once() {
        let values = [("a", "${b}".to_string()), ("b", "x".to_string())];
        assert_eq!(
            fill_template("[${a}] [${b}] [${c}]", &values),
            "[${b}] [x] [${c}]"
        );
    }

    #[test]
    fn headers_and_words() {
        assert!(is_arg_header("{ ... }:"));
        assert!(is_arg_header("  { lib, ... }:  "));
        assert!(!is_arg_header("{"));
        assert!(!is_arg_header("{ a = { }; }:"));
        assert!(has_word("{ pkgs, ... }:", "pkgs"));
        assert!(!has_word("{ mypkgs, ... }:", "pkgs"));
        assert!(mentions_with_pkgs("x = with  pkgs ; [ ];"));
        assert!(!mentions_with_pkgs("withpkgs;"));
    }
}
