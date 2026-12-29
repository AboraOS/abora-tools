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

static STDOUT_SILENCED: AtomicBool = AtomicBool::new(false);

/// Drop what would go to stdout (errors still go to stderr), like running a
/// Shell function with `>/dev/null`.
pub fn set_stdout_silenced(on: bool) {
    STDOUT_SILENCED.store(on, Ordering::SeqCst);
}

/// Print a finished line (colours and all) the way the other functions do.
pub fn line(text: String) {
    out(text);
}

fn out(line: String) {
    if STDOUT_SILENCED.load(Ordering::SeqCst) {
        return;
    }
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

// ── Banners and cards, as drawn by abora-ui.sh ────────────────────────────────

pub const WHITE: &str = "\x1b[1;97m";
pub const ACCENT: &str = "\x1b[38;5;87m";
pub const FAINT: &str = "\x1b[38;5;237m";

/// The terminal width, found the same way abora-ui.sh does it: `tput cols`
/// (which also honours COLUMNS), else 80.
pub fn columns() -> i64 {
    let output = std::process::Command::new("tput")
        .arg("cols")
        .stdin(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::null())
        .output();
    if let Ok(output) = output {
        if output.status.success() {
            if let Ok(number) = String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<i64>()
            {
                return number;
            }
        }
    }
    80
}

fn repeat(text: &str, count: i64) -> String {
    if count <= 0 {
        return String::new();
    }
    text.repeat(count as usize)
}

/// The Abora version shown in banners: ABORA_VERSION, else /etc/abora/VERSION.
fn ui_version() -> String {
    if let Ok(version) = std::env::var("ABORA_VERSION") {
        if !version.is_empty() {
            return version;
        }
    }
    match std::fs::read_to_string("/etc/abora/VERSION") {
        Ok(text) => text.chars().filter(|c| !c.is_whitespace()).collect(),
        Err(_) => "unknown".to_string(),
    }
}

fn char_count(text: &str) -> i64 {
    text.chars().count() as i64
}

fn truncate(text: &str, max: i64) -> String {
    if char_count(text) > max {
        let keep = (max - 3).max(0) as usize;
        let mut out: String = text.chars().take(keep).collect();
        out.push_str("...");
        out
    } else {
        text.to_string()
    }
}

/// The boxed "▸ ABORA OS   <version>" header.
fn brand_header(cols: i64) -> String {
    let inner = (cols - 6).max(18);
    let mut left = "  ▸ ABORA OS".to_string();
    let right = format!("{}  ", ui_version());
    let max_left = (inner - char_count(&right) - 1).max(6);
    if char_count(&left) > max_left {
        left = truncate(&left, max_left);
    }
    let pad = (inner - char_count(&left) - char_count(&right)).max(1);
    let line = repeat("─", inner);
    format!(
        "{BLUE}╭{line}╮{NC}\n{BLUE}│{NC}{WHITE}{left}{NC}{}{DIM}{right}{NC}{BLUE}│{NC}\n{BLUE}╰{line}╯{NC}\n",
        " ".repeat(pad as usize)
    )
}

/// A command's banner: the brand header, its title and subtitle, and a rule.
pub fn banner(title: &str, subtitle: &str) {
    let cols = columns();
    let mut text = String::from("\n");
    text.push_str(&brand_header(cols));
    if !title.is_empty() {
        text.push_str(&format!("\n  {WHITE}{title}{NC}\n"));
    }
    if !subtitle.is_empty() {
        text.push_str(&format!("  {DIM}{subtitle}{NC}\n"));
    }
    text.push('\n');
    text.push_str(&format!("  {FAINT}{}{NC}\n", repeat("─", cols - 4)));
    // out() adds the final newline.
    text.pop();
    out(text);
    out(String::new());
}

fn card_inner() -> i64 {
    (columns() - 6).clamp(20, 70)
}

pub fn card_start(title: &str) {
    let inner = card_inner();
    let mut line = format!("  {BLUE}╭─");
    if title.is_empty() {
        line.push_str(&repeat("─", inner));
    } else {
        line.push_str(&format!("{ACCENT} {title} "));
        line.push_str(&repeat("─", inner - char_count(title) - 3));
    }
    line.push_str(&format!("╮{NC}"));
    out(line);
}

pub fn card_end() {
    out(format!("  {BLUE}╰{}╯{NC}", repeat("─", card_inner() + 1)));
}

/// A `key  value` row in a card (key padded to 18 characters).
pub fn kv(key: &str, value: &str) {
    let padding = " ".repeat((18 - char_count(key)).max(0) as usize);
    out(format!(
        "  {BLUE}│{NC}  {DIM}{key}{padding}{NC}  {CYAN}{value}{NC}"
    ));
}

/// A plain row in a card.
pub fn card_line(text: &str) {
    out(format!("  {BLUE}│{NC}  {CYAN}{text}{NC}"));
}

/// An empty line, on the same stream as the rest of the output.
pub fn blank() {
    out(String::new());
}
