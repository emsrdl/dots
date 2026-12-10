//! Terminal output (I.output): one line per result, details only on change, `-v` for everything.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::util::{bold, cyan, dim, green, red, yellow};

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Changed links listed under a summary unless `-v`.
pub const MAX_ITEMS: usize = 10;

pub fn set_verbose(v: bool) {
    VERBOSE.store(v, Ordering::Relaxed);
}

pub fn verbose() -> bool {
    VERBOSE.load(Ordering::Relaxed)
}

pub fn done(msg: &str) -> String {
    format!("{} {msg}", green("✓"))
}

pub fn warn(msg: &str) -> String {
    format!("{} {msg}", yellow("!"))
}

pub fn fail(msg: &str) -> String {
    format!("{} {msg}", red("✗"))
}

pub fn ask(msg: &str) -> String {
    format!("{} {msg}", bold(&cyan("?")))
}

/// A changed link under a summary, e.g. `  + ~/.config/fish/config.fish`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    New,
    Healed,
    Relinked,
    Removed,
    Adopted,
    Restored,
    Skipped,
    Copied,
    /// Already right (only listed with `-v`).
    Ok,
}

pub fn item(mark: Mark, what: &str) -> String {
    let sym = match mark {
        Mark::New => green("+"),
        Mark::Healed => cyan("="),
        Mark::Relinked => cyan("~"),
        Mark::Removed => red("−"),
        Mark::Adopted => yellow("←"),
        Mark::Restored => yellow("→"),
        Mark::Skipped => dim("·"),
        Mark::Copied => cyan("="),
        Mark::Ok => dim("✓"),
    };
    format!("  {sym} {what}")
}

/// At most `MAX_ITEMS` lines unless verbose, then a hint.
pub fn capped(lines: &[String]) -> Vec<String> {
    if verbose() || lines.len() <= MAX_ITEMS {
        return lines.to_vec();
    }
    let mut v = lines[..MAX_ITEMS].to_vec();
    v.push(dim(&format!(
        "  … and {} more (-v for all)",
        lines.len() - MAX_ITEMS
    )));
    v
}

/// `1 file`, `2 files`.
pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Empty below one second, else `12s` / `1m 12s`.
pub fn elapsed(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0 => String::new(),
        1..=59 => format!("{s}s"),
        _ => format!("{}m {}s", s / 60, s % 60),
    }
}

/// `~/…` for paths under `home`.
pub fn tilde(p: &Path, home: &Path) -> String {
    match p.strip_prefix(home) {
        Ok(r) if r.as_os_str().is_empty() => "~".into(),
        Ok(r) => format!("~/{}", r.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Indent every line of a block (tool output, diffs) under a result line.
pub fn indent(block: &str) -> String {
    block
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_hides_fast_steps() {
        assert_eq!(elapsed(Duration::from_millis(900)), "");
        assert_eq!(elapsed(Duration::from_secs(12)), "12s");
        assert_eq!(elapsed(Duration::from_secs(72)), "1m 12s");
    }

    #[test]
    fn counts_and_paths() {
        assert_eq!(count(1, "file", "files"), "1 file");
        assert_eq!(count(3, "file", "files"), "3 files");
        let h = Path::new("/h");
        assert_eq!(tilde(Path::new("/h/.zshrc"), h), "~/.zshrc");
        assert_eq!(tilde(Path::new("/etc/x"), h), "/etc/x");
    }

    #[test]
    fn capped_lists_ten_then_hint() {
        set_verbose(false);
        let lines: Vec<String> = (0..12).map(|i| i.to_string()).collect();
        let c = capped(&lines);
        assert_eq!(c.len(), MAX_ITEMS + 1);
        assert!(c[MAX_ITEMS].contains("and 2 more"));
        assert_eq!(capped(&lines[..3]), lines[..3].to_vec());
    }
}
