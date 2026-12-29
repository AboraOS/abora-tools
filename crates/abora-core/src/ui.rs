//! The terminal UI: the same symbols, colours and streams as `abora_core.py`.
//!
//! In C# terms these are static helper methods. Everything goes to stdout except
//! [`error`], which goes to stderr, like the Python version.

use std::sync::atomic::{AtomicBool, Ordering};

pub const BLUE: &str = "\x1b[38;5;33m";
pub const CYAN: &str = "\x1b[38;5;44m";
pub const YELLOW: &str = "\x1b[38;5;222m";
pub const DIM: &str = "\x1b[38;5;242m";
pub const GREEN: &str = "\x1b[38;5;77m";
pub const RED: &str = "\x1b[38;5;203m";
pub const NC: &str = "\x1b[0m";

/// When set, lines that normally go to stdout go to stderr instead. A command
/// whose stdout is a value for scripts (`abora-abt begin` prints a transaction
/// id) turns this on while it works, like Python's `redirect_stdout(sys.stderr)`.
static STDOUT_TO_STDERR: AtomicBool = AtomicBool::new(false);

pub fn set_stdout_to_stderr(on: bool) {
    STDOUT_TO_STDERR.store(on, Ordering::SeqCst);
}

fn out(line: String) {
    if STDOUT_TO_STDERR.load(Ordering::SeqCst) {
        eprintln!("{line}");
    } else {
        println!("{line}");
    }
}

pub fn info(message: &str) {
    out(format!("  {BLUE}·{NC}  {message}"));
}

pub fn success(message: &str) {
    out(format!("  {GREEN}✓{NC}  {GREEN}{message}{NC}"));
}

pub fn warning(message: &str) {
    out(format!("  {YELLOW}!{NC}  {YELLOW}{message}{NC}"));
}

pub fn error(message: &str) {
    eprintln!("  {RED}✗{NC}  {RED}{message}{NC}");
}

pub fn step(message: &str) {
    out(format!("  {CYAN}▸{NC}  {message}"));
}

pub fn dim_line(message: &str) {
    out(format!("  {DIM}{message}{NC}"));
}
