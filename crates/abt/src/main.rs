//! abora-abt: ABT, the Abora Transaction engine (part of ASA, the Abora Safety Architecture).
//!
//! The Rust port of `scripts/safety/abora-abt.py` from the Abora-OS repo. Same
//! commands, same output, same files in the state directory, and it passes the
//! same behaviour tests (tests/parity/abt_parity.py).

#![forbid(unsafe_code)]

mod error;
mod snapshot;
mod state;
mod system;
mod transaction;

use abora_core::ui;
use serde_json::Value;

use error::{abt, Error, Result};
use state::{generation_number, load, pending_file, pending_tx, state_dir, text};
use transaction::{abort, begin, commit, restore_edits, transactions, undo};

const USAGE: &str = "\
abora-abt: ABT, the Abora Transaction engine (part of ASA, the Abora Safety Architecture).

Every change ABT runs goes through the same steps, and stops safely at the first one that fails:
  PLAN      record what's about to happen, the current system generation and the failed units
  VALIDATE  run the caller's check (e.g. a dry build); a failure here has changed nothing
  SNAPSHOT  copy the config directory, so the change can be undone
  APPLY     run the change (e.g. nixos-rebuild switch)
  VERIFY    the new generation is the running one, no service newly failed, the caller's checks pass
  ROLLBACK  if APPLY or VERIFY failed: put the config back and switch to the generation from PLAN

Usage:
  abora-abt run --name NAME [--config DIR] [--validate CMD] [--verify CMD]... -- COMMAND...
  abora-abt begin --name NAME [--config DIR]       prints a transaction id; snapshots DIR now
  abora-abt commit ID [--validate CMD] [--verify CMD]... -- COMMAND...
  abora-abt abort ID                               restore the snapshot from begin, apply nothing
  abora-abt list [--limit N]
  abora-abt show ID
  abora-abt undo ID                                roll back a transaction that went through
  abora-abt pending --name NAME --config DIR       open (or reuse) the transaction for edits to DIR
  abora-abt restore-edits ID                       put back the edits a rolled-back transaction undid

`begin` + `commit` is for callers that edit the config themselves between the two (anix config set,
anix desktop set): the snapshot is taken before their edits, so a failed apply undoes the edits too.
`run` is begin and commit at once, for a change that's only the command.
`pending` is begin for edits made by separate commands (anix set, then later anix apply): the first edit
after an apply opens a transaction and later ones reuse it, so its snapshot is the config from before all of
them, and the next `run --config DIR` commits it. When it's rolled back, the edits aren't lost: the config as
it was when the change failed is kept with the transaction, and `restore-edits` puts it back to fix and retry.";

/// The PATH ABT runs with: NixOS's system tools first, so a user's PATH can't swap them.
const SYSTEM_PATH: &str = "/run/wrappers/bin:/run/current-system/sw/bin:/nix/var/nix/profiles/default/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

/// The options before `--`.
#[derive(Default)]
struct Options {
    name: Option<String>,
    config: Option<String>,
    validate: Vec<String>,
    verify: Vec<Vec<String>>,
    limit: usize,
    positional: Vec<String>,
}

/// Split a value the way a shell would: "nix build .#x" -> ["nix", "build", ".#x"].
fn split(value: &str) -> Result<Vec<String>> {
    match shlex::split(value) {
        Some(words) => Ok(words),
        None => abt(format!(
            "can't split {value:?} into words (unbalanced quotes?)"
        )),
    }
}

/// Options before `--`, the command after it.
fn parse(args: &[String]) -> Result<(Options, Vec<String>)> {
    let mut options = Options {
        limit: 10,
        ..Options::default()
    };
    let mut command = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            command = args[i + 1..].to_vec();
            break;
        }
        if matches!(
            arg,
            "--name" | "--config" | "--validate" | "--verify" | "--limit"
        ) {
            let Some(value) = args.get(i + 1) else {
                return abt(format!("{arg} needs a value"));
            };
            match arg {
                "--name" => options.name = Some(value.clone()),
                "--config" => options.config = Some(value.clone()),
                "--validate" => options.validate = split(value)?,
                "--verify" => options.verify.push(split(value)?),
                _ => match value.parse() {
                    Ok(limit) => options.limit = limit,
                    Err(_) => return abt(format!("--limit needs a number, not {value:?}")),
                },
            }
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            return abt(format!("unknown option {arg}"));
        }
        options.positional.push(arg.to_string());
        i += 1;
    }
    Ok((options, command))
}

fn run(action: &str, rest: &[String]) -> Result<i32> {
    let (options, command) = parse(rest)?;
    match action {
        "run" => {
            let Some(name) = options.name.as_deref().filter(|_| !command.is_empty()) else {
                return abt("run needs --name and a command after --");
            };
            // Edits made since the last apply already opened a transaction; commit
            // that one, so a failure undoes them too.
            let mut tx = match pending_tx(options.config.as_deref()) {
                Some(tx) => tx,
                None => begin(name, options.config.as_deref())?,
            };
            commit(&mut tx, &command, &options.validate, &options.verify)
        }
        "pending" => {
            let (Some(name), Some(config)) = (options.name.as_deref(), options.config.as_deref())
            else {
                return abt("pending needs --name and --config");
            };
            // Only the id on stdout, so a caller can take it with $(abora-abt pending ...).
            ui::set_stdout_to_stderr(true);
            let tx = match pending_tx(Some(config)) {
                Some(tx) => tx,
                None => {
                    let tx = begin(name, Some(config))?;
                    let path = pending_file(text(&tx, "config"));
                    if let Some(parent) = path.parent() {
                        use std::os::unix::fs::DirBuilderExt;
                        std::fs::DirBuilder::new()
                            .recursive(true)
                            .mode(0o700)
                            .create(parent)?;
                    }
                    std::fs::write(&path, format!("{}\n", text(&tx, "id")))?;
                    tx
                }
            };
            ui::set_stdout_to_stderr(false);
            println!("{}", text(&tx, "id"));
            Ok(0)
        }
        "begin" => {
            let Some(name) = options.name.as_deref() else {
                return abt("begin needs --name");
            };
            ui::set_stdout_to_stderr(true);
            let tx = begin(name, options.config.as_deref())?;
            ui::set_stdout_to_stderr(false);
            println!("{}", text(&tx, "id"));
            Ok(0)
        }
        "commit" | "abort" | "show" | "undo" | "restore-edits" => {
            if options.positional.len() != 1 {
                return abt(format!("{action} needs one transaction id"));
            }
            let mut tx = load(&options.positional[0])?;
            match action {
                "commit" => {
                    if command.is_empty() {
                        return abt("commit needs a command after --");
                    }
                    commit(&mut tx, &command, &options.validate, &options.verify)
                }
                "abort" => abort(&mut tx),
                "undo" => undo(&mut tx),
                "restore-edits" => restore_edits(&mut tx),
                _ => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&tx).expect("a JSON value always serializes")
                    );
                    Ok(0)
                }
            }
        }
        "list" => {
            for tx in transactions().iter().take(options.limit) {
                let before = generation_number(&tx["before"]["generation"]);
                let after = match tx["after"]["generation"].get("number") {
                    None | Some(Value::Null) => String::new(),
                    Some(number) => number.to_string(),
                };
                let arrow = if after.is_empty() || after == "0" {
                    before
                } else {
                    format!("{before} → {after}")
                };
                let state = tx.get("state").and_then(Value::as_str).unwrap_or("?");
                println!(
                    "  {}  {state:<15} {arrow:<10} {}",
                    text(tx, "id"),
                    text(tx, "name")
                );
            }
            Ok(0)
        }
        _ => abt(format!("unknown action {action}")),
    }
}

fn main() {
    let path = match std::env::var("PATH") {
        Ok(path) if !path.is_empty() => format!("{SYSTEM_PATH}:{path}"),
        _ => SYSTEM_PATH.to_string(),
    };
    std::env::set_var("PATH", path);

    let argv: Vec<String> = std::env::args().skip(1).collect();
    let Some(action) = argv.first() else {
        println!("{USAGE}");
        std::process::exit(2);
    };
    if matches!(action.as_str(), "-h" | "--help" | "help") {
        println!("{USAGE}");
        std::process::exit(0);
    }

    let status = match run(action, &argv[1..]) {
        Ok(status) => status,
        Err(Error::Abt(message)) => {
            ui::set_stdout_to_stderr(false);
            ui::error(&format!("abt: {message}"));
            2
        }
        Err(Error::Io(error)) => {
            // Usually the state directory: ABT runs as root, because the system
            // changes it wraps do.
            ui::set_stdout_to_stderr(false);
            ui::error(&format!("abt: {error}"));
            ui::dim_line(&format!(
                "ABT keeps its transactions in {}, which needs root. Nothing was changed.",
                state_dir().display()
            ));
            2
        }
    };
    std::process::exit(status);
}
