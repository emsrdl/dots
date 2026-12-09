//! Shared helpers: paths, atomic files, OS/command detection, lexical path math, UTC time, TTY/ANSI.

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::IsTerminal;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

// ---------------------------------------------------------------- paths (I.state)

/// `$HOME` from the env var (never `dirs`/getpwuid) so tests can isolate it.
pub fn home() -> Result<PathBuf> {
    let h = env::var_os("HOME").context("HOME is not set")?;
    let h = PathBuf::from(h);
    if !h.is_absolute() {
        bail!("HOME must be an absolute path, got {}", h.display());
    }
    Ok(h)
}

/// Tool-managed, machine-local; never inside the synced repo.
pub fn state_dir(home: &Path) -> PathBuf {
    home.join(".local/state/dots")
}

/// User-edited machine config.
pub fn config_path(home: &Path) -> PathBuf {
    home.join(".config/dots/config.toml")
}

pub fn state_path(home: &Path) -> PathBuf {
    state_dir(home).join("state.toml")
}

pub fn backups_dir(home: &Path) -> PathBuf {
    state_dir(home).join("backups")
}

pub fn default_repo(home: &Path) -> PathBuf {
    home.join(".files")
}

/// Expand a leading `~` / `~/` and make relative paths absolute against cwd.
pub fn expand_path(p: &Path, home: &Path) -> Result<PathBuf> {
    let p = if let Ok(rest) = p.strip_prefix("~") {
        home.join(rest)
    } else {
        p.to_path_buf()
    };
    let p = if p.is_absolute() {
        p
    } else {
        env::current_dir()?.join(p)
    };
    Ok(normalize(&p))
}

// ---------------------------------------------------------------- files (V9)

pub fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

/// Atomically replace `path` with `data`: readers see the old or the new
/// content, never a torn write. Parent dirs are created as needed.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .with_context(|| format!("{} has no parent", path.display()))?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.dots-tmp.{}", std::process::id()));
    let res = (|| -> Result<()> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("creating {}", tmp.display()))?;
        // Keep the mode of the file being replaced (e.g. a 0600 repo file on adopt).
        if let Ok(meta) = fs::metadata(path) {
            f.set_permissions(meta.permissions())?;
        }
        f.write_all(data)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
            .with_context(|| format!("renaming {} -> {}", tmp.display(), path.display()))?;
        // Persist the rename itself.
        if let Ok(d) = File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

// ---------------------------------------------------------------- OS / commands

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

impl Os {
    pub fn current() -> Os {
        match env::consts::OS {
            "macos" => Os::Mac,
            "windows" => Os::Windows,
            _ => Os::Linux,
        }
    }

    /// Accepts the aliases allowed in `when.os` (I.manifest).
    pub fn parse(s: &str) -> Option<Os> {
        match s.trim().to_ascii_lowercase().as_str() {
            "macos" | "mac" | "darwin" | "osx" => Some(Os::Mac),
            "linux" => Some(Os::Linux),
            "windows" | "win" => Some(Os::Windows),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Os::Mac => "macos",
            Os::Linux => "linux",
            Os::Windows => "windows",
        }
    }
}

/// Locate an executable on `PATH`, plus standard install locations of brew and mise.
pub fn find_cmd(name: &str) -> Option<PathBuf> {
    if let Some(path) = env::var_os("PATH") {
        for dir in env::split_paths(&path) {
            let cand = dir.join(name);
            if is_executable(&cand) {
                return Some(cand);
            }
        }
    }
    let fallbacks: Vec<PathBuf> = match name {
        "brew" => vec![
            "/opt/homebrew/bin/brew".into(),
            "/home/linuxbrew/.linuxbrew/bin/brew".into(),
            "/usr/local/bin/brew".into(),
        ],
        "mise" => home()
            .map(|h| vec![h.join(".local/bin/mise")])
            .unwrap_or_default(),
        _ => vec![],
    };
    fallbacks.into_iter().find(|p| is_executable(p))
}

pub fn has_cmd(name: &str) -> bool {
    find_cmd(name).is_some()
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

// ---------------------------------------------------------------- lexical paths (V6)

/// Purely lexical normalization: drops `.`, resolves `..` against prior
/// components. Never touches the filesystem, so it works on dangling links.
pub fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                // `/..` is `/`; never climb above the root.
                Some(Component::RootDir | Component::Prefix(_)) => {}
                // Relative path with nothing left to cancel: keep the `..`.
                Some(Component::ParentDir | Component::CurDir) | None => out.push(".."),
            },
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

/// Canonicalize the longest existing ancestor and append the (missing) rest.
/// Handles dangling targets and macOS `/var` → `/private/var`, `/tmp` → `/private/tmp`.
pub fn canonicalize_lossy(p: &Path) -> PathBuf {
    let p = normalize(p);
    let mut tail = Vec::new();
    let mut cur = p.as_path();
    loop {
        if let Ok(c) = cur.canonicalize() {
            let mut out = c;
            for t in tail.iter().rev() {
                out.push(t);
            }
            return out;
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name.to_os_string());
                cur = parent;
            }
            _ => return p,
        }
    }
}

/// Where a symlink points, as an absolute, canonical-prefix path (no deref of
/// the final target, so dangling links still resolve). `None` if not a symlink.
pub fn resolve_link(link: &Path) -> Option<PathBuf> {
    let raw = std::fs::read_link(link).ok()?;
    let abs = if raw.is_absolute() {
        raw
    } else {
        link.parent().unwrap_or(Path::new("/")).join(raw)
    };
    Some(canonicalize_parent(&abs))
}

/// Canonicalize only the parent dir; keep the final component as-is so a
/// path whose last element is itself a symlink is not followed.
pub fn canonicalize_parent(p: &Path) -> PathBuf {
    let p = normalize(p);
    match (p.parent(), p.file_name()) {
        (Some(parent), Some(name)) => canonicalize_lossy(parent).join(name),
        _ => canonicalize_lossy(&p),
    }
}

// ---------------------------------------------------------------- UTC time

/// (year, month, day, hour, minute, second) in UTC for a Unix timestamp.
/// Days→civil via Howard Hinnant's algorithm (avoids a chrono dependency).
pub fn civil_utc(secs: u64) -> (i64, u32, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, mi, s) = (
        (rem / 3600) as u32,
        (rem % 3600 / 60) as u32,
        (rem % 60) as u32,
    );

    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, h, mi, s)
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// `YYYYMMDD-HHMMSS` — backup directory names.
pub fn timestamp_compact_at(secs: u64) -> String {
    let (y, m, d, h, mi, s) = civil_utc(secs);
    format!("{y:04}{m:02}{d:02}-{h:02}{mi:02}{s:02}")
}

/// `YYYY-MM-DD HH:MM UTC` — default commit messages.
pub fn timestamp_human_at(secs: u64) -> String {
    let (y, m, d, h, mi, _) = civil_utc(secs);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02} UTC")
}

pub fn timestamp_compact() -> String {
    timestamp_compact_at(now_secs())
}

pub fn timestamp_human() -> String {
    timestamp_human_at(now_secs())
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

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_atomic_replaces_and_leaves_no_temp() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/f.toml");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
        let names: Vec<_> = fs::read_dir(d.path().join("sub"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec!["f.toml"]);
    }

    #[test]
    fn write_atomic_preserves_mode() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("secret");
        fs::write(&p, "a").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&p, b"b").unwrap();
        assert_eq!(
            fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn normalize_drops_curdir_and_resolves_parent() {
        assert_eq!(normalize(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
        assert_eq!(
            normalize(Path::new("/home/u/.config/../.files/zsh/.zshrc")),
            PathBuf::from("/home/u/.files/zsh/.zshrc")
        );
    }

    #[test]
    fn normalize_never_climbs_above_root() {
        assert_eq!(normalize(Path::new("/../../etc")), PathBuf::from("/etc"));
    }

    #[test]
    fn normalize_keeps_leading_parent_on_relative_paths() {
        // Stow-style relative link text must not silently lose its `..`s.
        assert_eq!(
            normalize(Path::new("../../.files/x")),
            PathBuf::from("../../.files/x")
        );
        assert_eq!(normalize(Path::new("a/../../b")), PathBuf::from("../b"));
    }

    #[test]
    fn canonicalize_lossy_handles_missing_tail() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().canonicalize().unwrap();
        let missing = tmp.path().join("nope/deeper/file");
        assert_eq!(canonicalize_lossy(&missing), real.join("nope/deeper/file"));
    }

    #[test]
    fn resolve_link_relative_and_dangling() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        std::fs::create_dir_all(root.join("home/.config")).unwrap();
        let link = root.join("home/.config/x");
        std::os::unix::fs::symlink("../../repo/mod/x", &link).unwrap();
        assert_eq!(resolve_link(&link), Some(root.join("repo/mod/x")));
        assert!(resolve_link(&link).unwrap().starts_with(root.join("repo")));
        assert_eq!(resolve_link(&root.join("home")), None);
    }

    #[test]
    fn timestamp_known_epoch() {
        assert_eq!(timestamp_compact_at(0), "19700101-000000");
        // 2024-02-29 12:34:56 UTC (leap day)
        assert_eq!(timestamp_compact_at(1_709_210_096), "20240229-123456");
        assert_eq!(timestamp_human_at(1_709_210_096), "2024-02-29 12:34 UTC");
    }

    #[test]
    fn state_paths_from_home() {
        let h = Path::new("/h");
        assert_eq!(config_path(h), PathBuf::from("/h/.config/dots/config.toml"));
        assert_eq!(
            state_path(h),
            PathBuf::from("/h/.local/state/dots/state.toml")
        );
        assert_eq!(
            backups_dir(h),
            PathBuf::from("/h/.local/state/dots/backups")
        );
        assert_eq!(default_repo(h), PathBuf::from("/h/.files"));
    }

    #[test]
    fn os_aliases() {
        for a in ["macos", "mac", "Darwin"] {
            assert_eq!(Os::parse(a), Some(Os::Mac));
        }
        assert_eq!(Os::parse("linux"), Some(Os::Linux));
        assert_eq!(Os::parse("bsd"), None);
    }
}
