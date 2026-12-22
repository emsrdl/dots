//! Terminal output (I.output): one line per result, details only on change, `-v` for everything.

use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use anyhow::{Result, bail};

static VERBOSE: AtomicBool = AtomicBool::new(false);

/// Changed links listed under a summary unless `-v`.
const MAX_ITEMS: usize = 10;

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

/// Transient spinner + `msg...` on stderr while a slow step runs; erased on drop.
/// Ticks redraw only column 0 (cursor saved/restored), so a sudo/ssh prompt
/// after the text stays readable. Off with `-v` and when stderr is no TTY.
pub struct Progress(Option<(mpsc::Sender<()>, thread::JoinHandle<()>)>);

fn write_err(s: &str) {
    let _ = io::stderr().write_all(s.as_bytes());
}

pub fn progress(msg: &str) -> Progress {
    if verbose() || !io::stderr().is_terminal() || env::var_os("TERM").is_some_and(|t| t == "dumb")
    {
        return Progress(None);
    }
    const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    const TICK: Duration = Duration::from_millis(80);
    let msg = msg.to_string();
    let (tx, rx) = mpsc::channel::<()>();
    let h = thread::spawn(move || {
        // Fast steps never flash a spinner.
        if !matches!(rx.recv_timeout(TICK), Err(mpsc::RecvTimeoutError::Timeout)) {
            return;
        }
        // One row only: a wrapped line could not be erased. Room for "⠋ " and "...".
        let cols = term_cols().unwrap_or(80);
        let msg: String = msg.chars().take(cols.saturating_sub(6)).collect();
        write_err(&format!(
            "{} {}",
            cyan(FRAMES[0]),
            dim(&format!("{msg}..."))
        ));
        let mut i = 0;
        while let Err(mpsc::RecvTimeoutError::Timeout) = rx.recv_timeout(TICK) {
            i = (i + 1) % FRAMES.len();
            // Single write + DEC synchronized output (?2026) so the cursor never visibly jumps.
            write_err(&format!(
                "\x1b[?2026h\x1b7\r{}\x1b8\x1b[?2026l",
                cyan(FRAMES[i])
            ));
        }
        write_err("\r\x1b[2K");
    });
    Progress(Some((tx, h)))
}

impl Drop for Progress {
    fn drop(&mut self) {
        if let Some((tx, h)) = self.0.take() {
            drop(tx);
            let _ = h.join();
        }
    }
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
        "  ... and {} more (-v for all)",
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

/// The terminal, injectable for tests: `interactive` = stdin is a TTY,
/// `raw` = answer single-key questions without Enter (real terminal only).
/// Results go to `out`; warnings, questions and everything else to `err`.
pub struct Io<'a> {
    pub interactive: bool,
    pub raw: bool,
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

    /// Erases the answered question above the cursor (real terminal only), so
    /// asking it again does not stack it up.
    pub fn forget_question(&mut self) -> Result<()> {
        if self.raw && io::stderr().is_terminal() {
            write!(self.err, "\x1b[1A\r\x1b[2K")?;
        }
        Ok(())
    }

    /// One of `keys`; Enter picks `default` (ignored without one), end of
    /// piped input `None`. On a TTY a single keypress, no Enter, echoed;
    /// other keys are ignored, Ctrl-C / Ctrl-D abort. Piped: the first
    /// character of a line, asking again until it is one of `keys`.
    pub fn choose(
        &mut self,
        question: &str,
        keys: &str,
        default: Option<char>,
    ) -> Result<Option<char>> {
        let pick = |k: char| match k {
            '\n' => default,
            k => keys.contains(k).then_some(k),
        };
        if self.raw
            && let Some(saved) = stty(&["-g"], Stdio::inherit())
            && stty(&["raw", "-echo"], Stdio::inherit()).is_some()
        {
            let key = write!(self.err, "{} ", ask(question))
                .and_then(|()| self.err.flush())
                .map_err(Into::into)
                .and_then(|()| self.raw_key(pick));
            stty(&[saved.trim()], Stdio::inherit());
            match key {
                Ok(k) => writeln!(self.err, "{k}")?,
                Err(_) => writeln!(self.err)?,
            }
            return key.map(Some);
        }
        loop {
            let Some(line) = self.ask(question)? else {
                return Ok(None);
            };
            if let Some(k) = pick(line.chars().next().unwrap_or('\n')) {
                return Ok(Some(k));
            }
        }
    }

    fn raw_key(&mut self, pick: impl Fn(char) -> Option<char>) -> Result<char> {
        loop {
            let buf = self.input.fill_buf()?;
            let Some(&b) = buf.first() else {
                bail!("aborted");
            };
            // An escape sequence (arrow keys: ESC [ A) arrives in one read; drop
            // all of it so its trailing letter is never taken as an answer.
            let n = if b == 0x1b { buf.len() } else { 1 };
            self.input.consume(n);
            let k = match b {
                0x1b => continue,
                3 | 4 => bail!("aborted"),
                b'\r' | b'\n' => '\n',
                c => c as char,
            };
            if let Some(k) = pick(k) {
                return Ok(k);
            }
        }
    }

    /// `question [Y/n]` / `[y/N]`; Enter or end of piped input = the default.
    pub fn confirm(&mut self, question: &str, default_yes: bool) -> Result<bool> {
        let (hint, default) = if default_yes {
            ("[Y/n]", 'y')
        } else {
            ("[y/N]", 'n')
        };
        let key = self.choose(&format!("{question} {hint}"), "yYnN", Some(default))?;
        Ok(key.unwrap_or(default).eq_ignore_ascii_case(&'y'))
    }
}

/// `stty <args>` on `tty` (its stdin); its output, `None` on failure.
fn stty(args: &[&str], tty: Stdio) -> Option<String> {
    let out = Command::new("stty").args(args).stdin(tty).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Width of the controlling terminal, even with stdin redirected; `None` if
/// it can't be read.
fn term_cols() -> Option<usize> {
    let tty = std::fs::File::open("/dev/tty").ok()?;
    stty(&["size"], tty.into())
        .and_then(|s| s.split_whitespace().nth(1)?.parse().ok())
        .filter(|&c| c > 0)
}

/// Columns for stdout's lines; `None` when stdout is not a terminal.
pub fn cols() -> Option<usize> {
    stdout_is_tty().then(term_cols).flatten()
}

/// `items` joined with `, `, broken after a comma so no line is wider than
/// `width`. An item wider than `width` gets a line of its own.
pub fn wrap_list(items: &[String], width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for (i, item) in items.iter().enumerate() {
        let comma = if i + 1 < items.len() { "," } else { "" };
        let piece = format!("{item}{comma}");
        if !cur.is_empty() && cur.chars().count() + 1 + piece.chars().count() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(&piece);
    }
    lines.push(cur);
    lines
}

/// Indent every line of a block (tool output, diffs) under a result line.
pub fn indent(block: &str) -> String {
    block
        .lines()
        .map(|l| format!("  {l}\n"))
        .collect::<String>()
}

// ---------------------------------------------------------------- stdout

/// Stdout whose reader may be gone (`dots status | head`): writes to a closed
/// pipe are dropped, so a command never stops halfway because nobody reads.
pub struct Out;

impl Write for Out {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        unless_closed(io::stdout().write(buf), buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        unless_closed(io::stdout().flush(), ())
    }
}

fn unless_closed<T>(r: io::Result<T>, dropped: T) -> io::Result<T> {
    match r {
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(dropped),
        r => r,
    }
}

/// Backs `out!`/`outln!`: `print!`, except that a closed pipe is not an error.
pub fn out(args: std::fmt::Arguments) {
    if let Err(e) = Out.write_fmt(args) {
        panic!("failed printing to stdout: {e}");
    }
}

// ---------------------------------------------------------------- TTY / ANSI

pub fn stdin_is_tty() -> bool {
    std::io::stdin().is_terminal()
}

pub fn stdout_is_tty() -> bool {
    std::io::stdout().is_terminal()
}

/// Color only on a TTY and when `NO_COLOR` is unset (https://no-color.org).
fn color_enabled() -> bool {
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
fn yellow(s: &str) -> String {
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
                raw: false,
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
    fn choose_takes_first_char_and_reasks() {
        let pick = |input: &str| {
            let (mut inp, mut out, mut err) = (input.as_bytes(), Vec::new(), Vec::new());
            let mut io = Io {
                interactive: true,
                raw: false,
                input: &mut inp,
                out: &mut out,
                err: &mut err,
            };
            io.choose("Push?", "ynd", Some('n')).unwrap()
        };
        assert_eq!(pick("d\n"), Some('d'));
        assert_eq!(pick("x\nyes\n"), Some('y'), "unknown key asks again");
        assert_eq!(pick("\n"), Some('n'), "Enter = default");
        assert_eq!(pick("x\n"), None, "end of input");
    }

    #[test]
    fn raw_keys_skip_escape_sequences() {
        let key = |chunks: &[&'static [u8]]| {
            let mut inp: Box<dyn BufRead> = Box::new(&b""[..]);
            for c in chunks.iter().rev() {
                inp = Box::new(std::io::Read::chain(*c, inp));
            }
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut io = Io {
                interactive: true,
                raw: true,
                input: &mut inp,
                out: &mut out,
                err: &mut err,
            };
            io.raw_key(|k| "arsARS".contains(k).then_some(k)).ok()
        };
        assert_eq!(
            key(&[b"\x1b[A", b"s"]),
            Some('s'),
            "Up arrow is not adopt-all"
        );
        assert_eq!(key(&[b"\x1bOA", b"\x1b", b"r"]), Some('r'));
        assert_eq!(key(&[b"x", b"\x03", b"a"]), None, "Ctrl-C aborts");
    }

    #[test]
    fn wrap_list_breaks_after_commas() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let items = v(&["base", "extended", "mac", "linux-arch"]);
        assert_eq!(wrap_list(&items, 80), ["base, extended, mac, linux-arch"]);
        assert_eq!(
            wrap_list(&items, 19),
            ["base, extended,", "mac, linux-arch"]
        );
        assert_eq!(
            wrap_list(&items, 3),
            ["base,", "extended,", "mac,", "linux-arch"]
        );
        assert_eq!(wrap_list(&[], 10), [""]);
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
