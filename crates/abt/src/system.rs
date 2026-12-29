//! Reading the system's state (generation, running system, failed services) and
//! running commands.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use abora_core::ui;
use serde_json::{json, Value};

use crate::state::{current_system, system_profile};

/// The system profile's current generation: its link name (system-42-link), its
/// number and its store path. An empty object when there's no profile.
pub fn generation() -> Value {
    let profile = system_profile();
    let link = match fs::read_link(&profile) {
        Ok(link) => link,
        Err(_) => return json!({}),
    };
    let name = link
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();

    // "system-42-link" -> 42
    let mut number = None;
    if name.len() > "system--link".len() && name.starts_with("system-") && name.ends_with("-link") {
        number = name["system-".len()..name.len() - "-link".len()]
            .parse::<i64>()
            .ok();
    }

    let target = if link.is_absolute() {
        link
    } else {
        profile.parent().unwrap_or(Path::new("/")).join(link)
    };
    json!({"link": name, "number": number, "path": real_path(&target)})
}

/// The store path of the system that's running now, or "" if there isn't one.
pub fn running_system() -> String {
    let current = current_system();
    if current.exists() {
        real_path(&current)
    } else {
        String::new()
    }
}

/// A path with every symlink followed, or the path itself if it can't be.
fn real_path(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

/// The systemd units that have failed, sorted. Empty without systemd.
pub fn failed_units() -> Vec<String> {
    let systemctl = match std::env::var("ABT_SYSTEMCTL") {
        Ok(path) if !path.is_empty() => PathBuf::from(path),
        _ => match find_on_path("systemctl") {
            Some(path) => path,
            None => return Vec::new(),
        },
    };
    let child = Command::new(systemctl)
        .args(["--failed", "--plain", "--no-legend", "--no-pager"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let output = match child {
        Ok(child) => match wait_with_timeout(child, Duration::from_secs(15)) {
            Some(output) => output,
            None => return Vec::new(),
        },
        Err(_) => return Vec::new(),
    };
    let mut units: Vec<String> = output
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect();
    units.sort();
    units
}

/// Wait for a child to finish and return what it printed, or None if it takes
/// longer than `limit` (it's killed then).
fn wait_with_timeout(mut child: std::process::Child, limit: Duration) -> Option<String> {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        use std::io::Read;
        let _ = stdout.read_to_string(&mut output);
    }
    Some(output)
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| {
            fs::metadata(candidate)
                .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
                .unwrap_or(false)
        })
}

/// Run a command with the terminal attached and return its exit status. 127 if it
/// couldn't be started; minus the signal number if a signal stopped it.
pub fn run_command(argv: &[String], what: &str) -> i32 {
    let Some((program, args)) = argv.split_first() else {
        ui::error(&format!("{what}: no command given"));
        return 127;
    };
    match Command::new(program).args(args).status() {
        Ok(status) => match status.code() {
            Some(code) => code,
            None => {
                use std::os::unix::process::ExitStatusExt;
                -status.signal().unwrap_or(1)
            }
        },
        Err(error) => {
            ui::error(&format!("{what}: {error}"));
            127
        }
    }
}
