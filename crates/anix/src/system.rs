//! Running other programs: finding them, running them as root the way
//! anix.sh's run_as_root does, and copying their errors into a log file
//! while still showing them (the Shell's `2> >(tee log >&2)`).

use std::env;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{exit, Command, ExitStatus, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use abora_core::ui;

/// ANIX_* overrides accept these spellings for "yes", like anix.sh's is_yes.
pub fn is_yes(value: Option<String>) -> bool {
    matches!(
        value.as_deref(),
        Some("1" | "yes" | "true" | "on" | "y" | "Y" | "YES" | "TRUE" | "ON")
    )
}

pub fn env_is_yes(name: &str) -> bool {
    is_yes(env::var(name).ok())
}

/// `command -v`: the program's full path, if it's on PATH (or is a path itself).
pub fn find_in_path(program: &str) -> Option<PathBuf> {
    if program.is_empty() {
        return None;
    }
    if program.contains('/') {
        let path = PathBuf::from(program);
        return if is_executable(&path) {
            Some(path)
        } else {
            None
        };
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match fs::metadata(path) {
        Ok(meta) => meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

pub fn have(program: &str) -> bool {
    find_in_path(program).is_some()
}

/// anix.sh's require_command.
pub fn require(program: &str) {
    if !have(program) {
        ui::error(&format!("Missing required command: {program}"));
        exit(1);
    }
}

/// The effective user id, read from /proc so no unsafe code is needed.
pub fn effective_uid() -> Option<u32> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("Uid:"))?;
    line.split_whitespace().nth(2)?.parse().ok()
}

pub fn no_sudo() -> bool {
    env_is_yes("ANIX_NO_SUDO")
}

/// Before this process writes a root-owned file itself: re-run the same
/// command through sudo (once), unless tests turned sudo off or this is root.
pub fn need_root() {
    if no_sudo() || effective_uid() == Some(0) {
        return;
    }
    if !have("sudo") {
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

/// A command run as root, like anix.sh's run_as_root: as this user under
/// ANIX_NO_SUDO (with ANIX_ROOT_PATH as its PATH when set), directly when
/// already root, else through sudo.
pub fn as_root<S: AsRef<OsStr>>(program: &str, args: &[S]) -> Command {
    if no_sudo() {
        let mut command = Command::new(program);
        command.args(args);
        if let Ok(root_path) = env::var("ANIX_ROOT_PATH") {
            if !root_path.is_empty() {
                command.env("PATH", root_path);
            }
        }
        return command;
    }
    if effective_uid() == Some(0) {
        let mut command = Command::new(program);
        command.args(args);
        return command;
    }
    if !have("sudo") {
        ui::error("This command needs root privileges.");
        exit(1);
    }
    let mut command = Command::new("sudo");
    command.arg(program).args(args);
    command
}

/// The exit code a shell would report for this status (128 + signal when killed).
pub fn code(status: &ExitStatus) -> i32 {
    if let Some(code) = status.code() {
        return code;
    }
    128 + status.signal().unwrap_or(0)
}

/// Run it; on failure stop anix with the same exit code (a failing command under `set -e`).
pub fn run_or_exit(command: &mut Command) {
    let status = run(command);
    if status != 0 {
        exit(status);
    }
}

/// Run it and return its exit code (127 when it can't be started, like a shell).
pub fn run(command: &mut Command) -> i32 {
    match command.status() {
        Ok(status) => code(&status),
        Err(error) => {
            let name = command.get_program().to_string_lossy().into_owned();
            eprintln!("anix: {name}: {error}");
            127
        }
    }
}

/// Whether it ran and succeeded, with its output thrown away.
pub fn quietly_succeeds(command: &mut Command) -> bool {
    command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Its standard output, or None when it couldn't run or failed.
pub fn output_if_ok(command: &mut Command) -> Option<String> {
    let output = command
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A new empty file named `<start>.XXXXXX<suffix>` (six random letters),
/// created only if no such file exists, like mktemp.
pub fn new_unique_file(start: &str, suffix: &str) -> PathBuf {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    for attempt in 0..100u64 {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mut seed =
            nanos ^ (u64::from(std::process::id()) << 20) ^ attempt.wrapping_mul(0x9E37_79B9);
        let mut tag = String::new();
        for _ in 0..6 {
            tag.push(letters[(seed % letters.len() as u64) as usize] as char);
            seed /= letters.len() as u64;
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
        }
        let path = PathBuf::from(format!("{start}.{tag}{suffix}"));
        if OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .is_ok()
        {
            return path;
        }
    }
    ui::error(&format!(
        "Could not create a file named like {start}.XXXXXX"
    ));
    exit(1);
}

/// A new empty file named like `mktemp "${TMPDIR:-/tmp}/<prefix>.XXXXXX<suffix>"`.
pub fn temp_file(prefix: &str, suffix: &str) -> PathBuf {
    let dir = env::var("TMPDIR")
        .ok()
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "/tmp".into());
    new_unique_file(&format!("{dir}/{prefix}"), suffix)
}

/// A new empty directory, like `mktemp -d`.
pub fn temp_dir() -> PathBuf {
    let file = temp_file("tmp", "");
    let _ = fs::remove_file(&file);
    if let Err(error) = fs::create_dir(&file) {
        ui::error(&format!("Could not create {}: {error}", file.display()));
        exit(1);
    }
    file
}

/// Run it with its stderr shown and also copied into `log`. Returns the exit code.
pub fn run_teeing_stderr(command: &mut Command, log: &Path) -> i32 {
    let mut log_file = File::create(log).ok();
    let mut child = match command.stderr(Stdio::piped()).spawn() {
        Ok(child) => child,
        Err(error) => {
            let name = command.get_program().to_string_lossy().into_owned();
            eprintln!("anix: {name}: {error}");
            return 127;
        }
    };
    if let Some(mut pipe) = child.stderr.take() {
        let mut buffer = [0u8; 8192];
        let mut stderr = io::stderr();
        loop {
            match pipe.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let _ = stderr.write_all(&buffer[..count]);
                    if let Some(file) = log_file.as_mut() {
                        let _ = file.write_all(&buffer[..count]);
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    }
    match child.wait() {
        Ok(status) => code(&status),
        Err(_) => 1,
    }
}

/// Order like `sort -V` for names that differ in their numbers (system-2-link
/// before system-10-link).
pub fn version_order(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.as_bytes(), b.as_bytes());
    loop {
        match (x.first(), y.first()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(cx), Some(cy)) if cx.is_ascii_digit() && cy.is_ascii_digit() => {
                let take = |s: &[u8]| s.iter().take_while(|c| c.is_ascii_digit()).count();
                let (nx, ny) = (take(x), take(y));
                let (dx, dy) = (&x[..nx], &y[..ny]);
                let strip = |d: &[u8]| {
                    let zeros = d.iter().take_while(|c| **c == b'0').count();
                    d[zeros..].to_vec()
                };
                let (sx, sy) = (strip(dx), strip(dy));
                let order = sx.len().cmp(&sy.len()).then_with(|| sx.cmp(&sy));
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
                x = &x[nx..];
                y = &y[ny..];
            }
            (Some(cx), Some(cy)) => {
                if cx != cy {
                    return cx.cmp(cy);
                }
                x = &x[1..];
                y = &y[1..];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_sorting() {
        let mut names = vec!["system-10-link", "system-2-link", "system-1-link"];
        names.sort_by(|a, b| version_order(a, b));
        assert_eq!(
            names,
            vec!["system-1-link", "system-2-link", "system-10-link"]
        );
    }

    #[test]
    fn yes_spellings() {
        assert!(is_yes(Some("on".into())));
        assert!(!is_yes(Some("nope".into())));
        assert!(!is_yes(None));
    }
}
