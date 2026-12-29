//! abora-anix-edit: safe edits to anix.nix, for `anix package` and `anix set`.
//!
//!   abora-anix-edit package add    <anix.nix> <name>
//!   abora-anix-edit package remove <anix.nix> <name>
//!   abora-anix-edit package list   <anix.nix>
//!   abora-anix-edit option get <anix.nix> <key>
//!   abora-anix-edit option set <anix.nix> <key> <string|bool|int> <value>
//!
//! Keys are written without the `anix.` prefix: `hostname`, `gaming.steam`.
//! A string value may hold any text; it is escaped for Nix.
//!
//! Exit status:
//!   0  the file was changed, or the list or value was printed
//!   3  nothing to do: already in the list or already set to that value (add,
//!      set), not in the list (remove), or not set (get)
//!   4  get: the setting isn't a plain string, bool or number (its Nix source
//!      goes to stderr)
//!   2  refused: a bad name or value, or anix.nix is shaped in a way this tool
//!      doesn't understand. The file is left exactly as it was.
//!  64  usage error
//!
//! Messages for people are printed by the anix command that calls this; this
//! prints only errors (to stderr), the list and values.

#![forbid(unsafe_code)]

use anix_edit::{list, options};

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::exit;

use list::Outcome;

const USAGE: &str = "Usage: abora-anix-edit package <add|remove> <anix.nix> <name>
       abora-anix-edit package list <anix.nix>
       abora-anix-edit option get <anix.nix> <key>
       abora-anix-edit option set <anix.nix> <key> <string|bool|int> <value>";

fn usage_error() -> ! {
    eprintln!("{USAGE}");
    exit(64);
}

fn refuse(message: &str) -> ! {
    eprintln!("{message}");
    exit(2);
}

/// Replace `path` with `text` in one step: write a temporary file next to it,
/// give it the same permissions, flush it to disk, then rename it over the
/// original. A crash leaves either the old file or the new one, never half.
/// A symlink is followed, so the file it points to is the one replaced.
fn write_atomically(path: &Path, text: &str) -> std::io::Result<()> {
    let target: PathBuf = fs::canonicalize(path)?;
    let permissions = fs::metadata(&target)?.permissions();
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "anix.nix".into());
    let temp = target.with_file_name(format!(".{file_name}.anix-edit-{}", std::process::id()));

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

fn read(path: &str) -> String {
    match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) => refuse(&format!("Can't read {path}: {error}")),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    match args.as_slice() {
        ["package", "list", path] => {
            let text = read(path);
            match list::find_list(&text) {
                Ok(Some(found)) => {
                    for item in found.items {
                        println!("{}", item.text);
                    }
                }
                Ok(None) => {}
                Err(error) => refuse(&error.to_string()),
            }
        }
        ["package", action @ ("add" | "remove"), path, name] => {
            let text = read(path);
            let outcome = if *action == "add" {
                list::add(&text, name)
            } else {
                list::remove(&text, name)
            };
            match outcome {
                Ok(Outcome::Changed(new_text)) => {
                    if let Err(error) = write_atomically(Path::new(path), &new_text) {
                        refuse(&format!("Can't write {path}: {error}"));
                    }
                }
                Ok(Outcome::AlreadyThere) | Ok(Outcome::NotThere) => exit(3),
                Err(error) => refuse(&error.to_string()),
            }
        }
        ["option", "get", path, key] => {
            let text = read(path);
            match options::get(&text, key) {
                Ok(Some(raw)) => match options::decode(&raw) {
                    Some(options::Value::Str(value)) => println!("{value}"),
                    Some(other) => println!("{}", other.to_nix()),
                    None => {
                        eprintln!("anix.{key} isn't a plain value: {raw}");
                        exit(4);
                    }
                },
                Ok(None) => exit(3),
                Err(error) => refuse(&error.to_string()),
            }
        }
        ["option", "set", path, key, kind, value] => {
            let value = match options::Value::parse(kind, value) {
                Ok(value) => value,
                Err(error) => refuse(&error.to_string()),
            };
            let text = read(path);
            match options::set(&text, key, &value) {
                Ok(Outcome::Changed(new_text)) => {
                    if let Err(error) = write_atomically(Path::new(path), &new_text) {
                        refuse(&format!("Can't write {path}: {error}"));
                    }
                }
                Ok(Outcome::AlreadyThere) | Ok(Outcome::NotThere) => exit(3),
                Err(error) => refuse(&error.to_string()),
            }
        }
        _ => usage_error(),
    }
}
