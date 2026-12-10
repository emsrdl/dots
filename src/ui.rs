//! Terminal output (I.output): one line per result, details only on change, `-v` for everything.

use std::env;
use std::io::{BufRead, IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Result;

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

/// `~/<rel>` for a path relative to `$HOME`.
pub fn tilde_rel(rel: &Path) -> String {
    format!("~/{}", rel.display())
}

/// The terminal, injectable for tests: `interactive` = stdin is a TTY.
/// Results go to `out`; warnings, questions and everything else to `err`.
pub struct Io<'a> {
    pub interactive: bool,
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

impl Io<'_> {
    /// `? question` on stderr; the trimmed answer, `None` at end of input.
    pub fn ask(&mut self, question: &str) -> Result<Option<String>> {
        write!(self.err, "{} ", ask(question))?;
        self.err.flush()?;
        let mut line = String::new();
        if self.input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        Ok(Some(line.trim().to_string()))
    }

    /// `question [Y/n]` / `[y/N]`; Enter or end of input = the default.
    pub fn confirm(&mut self, question: &str, default_yes: bool) -> Result<bool> {
        let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
        Ok(match self.ask(&format!("{question} {hint}"))?.as_deref() {
            None | Some("") => default_yes,
            Some(a) => matches!(a, "y" | "Y" | "yes"),
        })
    }
}

/// Indent every line of a block (tool output, diffs) under a result line.
pub fn indent(block: &str) -> String {
    block
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>()
}

// ---------------------------------------------------------------- TTY / ANSI

pub fn stdin_is_tty() -> bool {
    std::io::stdin().is_terminal()
}

pub fn stdout_is_tty() -> bool {
    std::io::stdout().is_terminal()
}

/// Color only on a TTY and when `NO_COLOR` is unset (https://no-color.org).
pub fn color_enabled() -> bool {
    stdout_is_tty() && env::var_os("NO_COLOR").is_none()
}

fn paint(code: &str, s: &str) -> String {
    if color_enabled() {
        format!("\x1b[{code}m{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn red(s: &str) -> String {
    paint("31", s)
}
pub fn green(s: &str) -> String {
    paint("32", s)
}
pub fn yellow(s: &str) -> String {
    paint("33", s)
}
pub fn cyan(s: &str) -> String {
    paint("36", s)
}
pub fn bold(s: &str) -> String {
    paint("1", s)
}
pub fn dim(s: &str) -> String {
    paint("2", s)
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
    fn questions_go_to_stderr_with_defaults() {
        let answer = |input: &str, default_yes: bool| {
            let (mut inp, mut out, mut err) = (input.as_bytes(), Vec::new(), Vec::new());
            let mut io = Io {
                interactive: true,
                input: &mut inp,
                out: &mut out,
                err: &mut err,
            };
            let yes = io.confirm("Push?", default_yes).unwrap();
            assert!(out.is_empty() && String::from_utf8(err).unwrap().contains("Push? "));
            yes
        };
        assert!(answer("y\n", false));
        assert!(!answer("\n", false));
        assert!(answer("\n", true));
        assert!(answer("", true), "end of input = default");
        assert!(!answer("nope\n", true));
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
