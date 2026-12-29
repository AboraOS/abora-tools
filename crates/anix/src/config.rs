//! Where anix's files are, creating anix.nix, opening the ABT transaction,
//! and getting root: the shared groundwork of every command that changes
//! the config. Mirrors anix.sh (paths, ensure_anix_file, run_as_root).

use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;

use abora_core::ui;

use crate::system::{self, need_root};

/// The same PATH prefix anix.sh puts first, so system tools are found the same way.
const SYSTEM_PATH: &str = "/run/wrappers/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

const TEMPLATE: &str = include_str!("template.nix");

pub fn put_system_path_first() {
    let current = env::var("PATH").unwrap_or_default();
    env::set_var("PATH", format!("{SYSTEM_PATH}:{current}"));
}

/// Every path anix reads or writes, each with its ANIX_* override.
/// Every path anix reads or writes, each with its ANIX_* override (the same
/// variables as anix.sh, so tests can point a whole run at a temp folder).
pub struct Config {
    pub dir: PathBuf,
    pub anix_file: PathBuf,
    pub abora_local_file: PathBuf,
    pub wallpaper_dir: PathBuf,
    pub flake_config_name: String,
    pub tool_config: PathBuf,
    pub state_dir: PathBuf,
    pub current_system_link: PathBuf,
    pub system_profile_link: PathBuf,
    pub nix_bin: String,
    pub version: String,
}

impl Config {
    pub fn from_env() -> Config {
        let var = |name: &str, fallback: &str| -> String {
            env::var(name).unwrap_or_else(|_| fallback.to_string())
        };
        let dir = PathBuf::from(var("ANIX_SYSTEM_CONFIG", "/etc/nixos"));
        let anix_file = env::var("ANIX_CONFIG_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| dir.join("anix.nix"));
        let state_dir = env::var("ANIX_STATE_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| dir.join(".anix"));
        let tool_config = env::var("ANIX_TOOL_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|_| state_dir.join("config"));
        Config {
            abora_local_file: dir.join("abora-local.nix"),
            wallpaper_dir: PathBuf::from(var("ANIX_WALLPAPER_DIR", "/etc/abora/wallpapers")),
            flake_config_name: var("ANIX_FLAKE_CONFIG_NAME", "abora"),
            current_system_link: PathBuf::from(var("ANIX_CURRENT_SYSTEM", "/run/current-system")),
            system_profile_link: PathBuf::from(var(
                "ANIX_SYSTEM_PROFILE",
                "/nix/var/nix/profiles/system",
            )),
            nix_bin: var("ANIX_NIX_BIN", "nix"),
            version: anix_version(),
            dir,
            anix_file,
            state_dir,
            tool_config,
        }
    }

    /// The config folder as anix.sh prints it (the variable as given).
    pub fn dir_text(&self) -> String {
        self.dir.display().to_string()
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
    /// Create anix.nix from the template if it's missing (seeded from what the
    /// installer chose), or repair an old header that doesn't take `pkgs`.
    /// Root is only asked for when one of those is needed.
    pub fn ensure_anix_file(&self) {
        if self.anix_file.is_file() {
            self.repair_module_args();
            return;
        }
        need_root();
        if let Err(error) = fs::create_dir_all(&self.dir) {
            ui::error(&format!("Can't create {}: {error}", self.dir.display()));
            exit(1);
        }
        if let Err(error) = fs::write(&self.anix_file, self.render_template()) {
            ui::error(&format!("Can't write {}: {error}", self.anix_file_text()));
            exit(1);
        }
    }

    /// The template filled in from abora-local.nix (anix.sh's render_template).
    pub fn render_template(&self) -> String {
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
        fill_template(TEMPLATE, &values)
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
        need_root();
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
        if !system::have("abora-abt") {
            return;
        }
        let dir = self.dir_text();
        let mut command = system::as_root(
            "abora-abt",
            &["pending", "--name", "anix config changes", "--config", &dir],
        );
        system::quietly_succeeds(&mut command);
    }

    /// The `abora-abt run ... --` words that wrap a rebuild in an ABT
    /// transaction (abora-ui.sh's abora_abt_prefix); empty without ABT.
    pub fn abt_prefix(&self, name: &str) -> Vec<String> {
        if matches!(
            env::var("ABORA_NO_ABT").as_deref(),
            Ok("1" | "yes" | "true")
        ) {
            return Vec::new();
        }
        if !system::have("abora-abt") {
            return Vec::new();
        }
        vec![
            "abora-abt".into(),
            "run".into(),
            "--name".into(),
            name.into(),
            "--config".into(),
            self.dir_text(),
            "--".into(),
        ]
    }

    /// `anix.<key> = true|false;` (anix.sh's read_anix_bool_option).
    pub fn read_anix_bool(&self, key: &str) -> Option<String> {
        let text = self.read_anix();
        for line in text.lines() {
            let Some(rest) = setting_value(line, "anix", key) else {
                continue;
            };
            for word in ["true", "false"] {
                if rest
                    .strip_prefix(word)
                    .is_some_and(|tail| tail.starts_with(';'))
                {
                    return Some(word.to_string());
                }
            }
        }
        None
    }

    /// The raw text of `anix.<key> = <text>;` up to the first `;`, as
    /// show_config reads allowUnfree and the services.
    pub fn read_anix_raw(&self, key: &str) -> Option<String> {
        let text = self.read_anix();
        for line in text.lines() {
            let Some(after_equals) = setting_after_equals(line, "anix", key) else {
                continue;
            };
            let Some(semicolon) = after_equals.find(';') else {
                continue;
            };
            let before = &after_equals[..semicolon];
            let trimmed = before.trim_start_matches(is_space);
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
            // `[^;]+` takes back one space when only spaces are left.
            if let Some(last) = before.chars().last() {
                return Some(last.to_string());
            }
        }
        None
    }

    /// The words inside the first one-line `anix.packages = with pkgs; [ ... ];`
    /// (anix.sh's declared_packages).
    pub fn declared_packages(&self) -> Vec<String> {
        let text = self.read_anix();
        for line in text.lines() {
            let Some(after_equals) = setting_after_equals(line, "anix", "packages") else {
                continue;
            };
            let rest = after_equals.trim_start_matches(is_space);
            let Some(rest) = rest.strip_prefix("with pkgs; [") else {
                continue;
            };
            let Some(end) = rest.rfind("];") else {
                continue;
            };
            return rest[..end].split_whitespace().map(String::from).collect();
        }
        Vec::new()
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
/// `[[:space:]]` in a sed pattern.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\x0b' | '\x0c')
}

/// For a line `<spaces><prefix>.<key><spaces>=`, what follows the `=`.
fn setting_after_equals(line: &str, prefix: &str, key: &str) -> Option<String> {
    let rest = line.trim_start_matches(is_space);
    let rest = rest
        .strip_prefix(prefix)?
        .strip_prefix('.')?
        .strip_prefix(key)?;
    let rest = rest.trim_start_matches(is_space).strip_prefix('=')?;
    Some(rest.to_string())
}

/// Like setting_after_equals, with the spaces after the `=` skipped too.
fn setting_value(line: &str, prefix: &str, key: &str) -> Option<String> {
    let rest = setting_after_equals(line, prefix, key)?;
    Some(rest.trim_start_matches(is_space).to_string())
}

/// The value of the first `<prefix>.<key> = "<value>";` line, like the sed in
/// anix.sh: the value is everything up to the next quote, which must be
/// followed by ";" (anything may come after that).
fn first_string_setting(text: &str, prefix: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let Some(rest) = setting_value(line, prefix, key) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix('"') else {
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

/// The anix version: ANIX_VERSION, else /etc/abora/VERSION, else "unknown".
fn anix_version() -> String {
    if let Ok(version) = env::var("ANIX_VERSION") {
        if !version.is_empty() {
            return version;
        }
    }
    match fs::read_to_string("/etc/abora/VERSION") {
        Ok(text) => text.chars().filter(|c| !c.is_whitespace()).collect(),
        Err(_) => "unknown".into(),
    }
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
