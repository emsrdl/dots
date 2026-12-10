//! `dots self-update` and the update hint in `dots status`. GitHub releases via
//! the system `curl`, checksums via `sha256sum`/`shasum` (no HTTP or crypto crates).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::{ui, util};

const REPO: &str = "https://github.com/emsrdl/dots";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;

/// Release target of this build (the targets `release.yml` builds).
fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        _ => None,
    }
}

/// `v1.2.3` / `1.2.3-rc.1` → `(1, 2, 3)`.
fn parse(v: &str) -> Option<(u64, u64, u64)> {
    let core = v.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse().ok());
    Some((it.next()??, it.next()??, it.next()??))
}

fn newer(latest: &str, current: &str) -> bool {
    matches!((parse(latest), parse(current)), (Some(l), Some(c)) if l > c)
}

/// How this binary was installed; only plain binaries replace themselves.
#[derive(Debug, PartialEq, Eq)]
enum Method {
    Brew,
    Cargo,
    Binary,
}

impl Method {
    /// `cargo_bin`: `$CARGO_HOME/bin` (default `~/.cargo/bin`).
    fn of(exe: &Path, cargo_bin: Option<&Path>) -> Method {
        let s = exe.to_string_lossy();
        if s.contains("/Cellar/") || s.contains("/homebrew/") || s.contains("/linuxbrew/") {
            Method::Brew
        } else if s.contains("/.cargo/bin/") || cargo_bin.is_some_and(|b| exe.starts_with(b)) {
            Method::Cargo
        } else {
            Method::Binary
        }
    }

    fn upgrade(&self) -> &'static str {
        match self {
            Method::Brew => "brew upgrade dots",
            Method::Cargo => "cargo install --git https://github.com/emsrdl/dots --force",
            Method::Binary => "dots self-update",
        }
    }
}

fn current_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locating the dots binary")?;
    Ok(exe.canonicalize().unwrap_or(exe))
}

/// This binary and how it was installed.
fn installed() -> Result<(PathBuf, Method)> {
    let exe = current_exe()?;
    let cargo_bin = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| util::home().ok().map(|h| h.join(".cargo")))
        .map(|c| c.join("bin"))
        .map(|b| b.canonicalize().unwrap_or(b));
    let method = Method::of(&exe, cargo_bin.as_deref());
    Ok((exe, method))
}

fn curl(args: &[&str]) -> Result<String> {
    let out = Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--tlsv1.2"])
        .args(args)
        .output()
        .context("running curl (is it installed?)")?;
    if !out.status.success() {
        bail!(
            "download failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `…/releases/tag/v1.2.3` → `1.2.3`.
fn tag_from_url(url: &str) -> Option<String> {
    let tag = url.trim().rsplit_once("/tag/")?.1;
    parse(tag)?;
    Some(tag.trim_start_matches('v').to_string())
}

/// Latest release version, read from the `/releases/latest` redirect (no API
/// rate limit).
fn latest(max_secs: Option<u64>) -> Result<String> {
    let secs = max_secs.map(|s| s.to_string());
    let url = format!("{REPO}/releases/latest");
    let mut args = vec!["-I", "-o", "/dev/null", "-w", "%{url_effective}"];
    if let Some(s) = &secs {
        args.extend(["--max-time", s]);
    }
    args.push(&url);
    let effective = curl(&args)?;
    tag_from_url(&effective).with_context(|| format!("no release tag in `{}`", effective.trim()))
}

fn sha256(file: &Path) -> Result<String> {
    let tools: [(&str, &[&str]); 2] = [("sha256sum", &[]), ("shasum", &["-a", "256"])];
    for (tool, args) in tools {
        let Ok(out) = Command::new(tool).args(args).arg(file).output() else {
            continue;
        };
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            return Ok(text
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_string());
        }
    }
    bail!("need sha256sum or shasum to verify the download")
}

/// Hash for `file` in a `SHA256SUMS` listing (`<hash>  <file>` or `<hash> *<file>`).
fn expected(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (hash, name) = l.split_once(char::is_whitespace)?;
        (name.trim().trim_start_matches('*') == file).then(|| hash.to_string())
    })
}

/// Verifies `archive` against `sums`, unpacks it into `work` (same filesystem
/// as `exe`), checks the new binary reports `version`, then atomically
/// replaces `exe`. Any failure leaves `exe` untouched.
fn install_archive(
    archive: &Path,
    sums: &str,
    name: &str,
    version: &str,
    exe: &Path,
    work: &Path,
) -> Result<()> {
    let file = format!("{name}.tar.gz");
    let want = expected(sums, &file).with_context(|| format!("{file} is not in SHA256SUMS"))?;
    if sha256(archive)? != want {
        bail!("checksum mismatch for {file}; nothing changed");
    }
    let st = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(work)
        .status()
        .context("running tar")?;
    if !st.success() {
        bail!("unpacking {file} failed; nothing changed");
    }
    let new = work.join(name).join("dots");
    let out = Command::new(&new)
        .arg("--version")
        .output()
        .context("running the downloaded binary")?;
    let reported = String::from_utf8_lossy(&out.stdout);
    let reported_version = reported.split_whitespace().nth(1).unwrap_or_default();
    if !out.status.success() || reported_version.trim_start_matches('v') != version {
        bail!(
            "the downloaded binary reports `{}`, expected dots {version}; nothing changed",
            reported.trim()
        );
    }
    fs::rename(&new, exe).with_context(|| format!("replacing {}", exe.display()))
}

/// `dots self-update`.
pub fn self_update() -> Result<()> {
    let (exe, method) = installed()?;
    if method != Method::Binary {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "dots is installed with {}; update it with `{}`",
                if method == Method::Brew {
                    "Homebrew"
                } else {
                    "cargo"
                },
                method.upgrade()
            ))
        );
        return Ok(());
    }
    let target = target().context("no prebuilt dots for this platform; build it with cargo")?;
    let version = latest(None)?;
    if !newer(&version, VERSION) {
        println!(
            "{}",
            ui::done(&format!("dots {VERSION} is the latest version"))
        );
        return Ok(());
    }
    let dir = exe
        .parent()
        .context("the dots binary has no parent directory")?;
    let work = dir.join(format!(".dots-update.{}", std::process::id()));
    fs::create_dir(&work).with_context(|| format!("no write access to {}", dir.display()))?;
    let res = (|| {
        let name = format!("dots-v{version}-{target}");
        let base = format!("{REPO}/releases/download/v{version}");
        let archive = work.join(format!("{name}.tar.gz"));
        curl(&[
            "-o",
            &archive.to_string_lossy(),
            &format!("{base}/{name}.tar.gz"),
        ])?;
        let sums = curl(&[&format!("{base}/SHA256SUMS")])?;
        install_archive(&archive, &sums, &name, &version, &exe, &work)
    })();
    let _ = fs::remove_dir_all(&work);
    res?;
    println!(
        "{}",
        ui::done(&format!("Updated dots {VERSION} → {version}"))
    );
    Ok(())
}

fn field<'a>(cache: &'a str, key: &str) -> Option<&'a str> {
    cache
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
}

/// Cached `latest` if the cache (`checked=<unix secs>`, `latest=<version>`)
/// is younger than a day.
fn fresh(cache: &str, now: u64) -> Option<String> {
    let checked: u64 = field(cache, "checked")?.parse().ok()?;
    (now.saturating_sub(checked) < CHECK_EVERY_SECS)
        .then(|| field(cache, "latest").unwrap_or("").to_string())
}

/// Asks GitHub, at most one process at a time: `<cache>.lock` serialises
/// refreshes, freshness is re-checked under it, and the check is stamped
/// before the request. `None` if another process holds the lock.
fn refresh(cache: &Path, now: u64, fetch: impl FnOnce() -> Option<String>) -> Option<String> {
    let lock = cache.with_extension("lock");
    fs::create_dir_all(cache.parent()?).ok()?;
    // A lock older than a minute was left by a killed process.
    let stale = fs::metadata(&lock)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|e| e.as_secs() > 60));
    if stale {
        let _ = fs::remove_file(&lock);
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&lock)
        .ok()?;
    let old = fs::read_to_string(cache).unwrap_or_default();
    let latest = fresh(&old, now).unwrap_or_else(|| {
        let stamp = |v: &str| {
            let _ = util::write_atomic(cache, format!("checked={now}\nlatest={v}\n").as_bytes());
        };
        let prev = field(&old, "latest").unwrap_or_default().to_string();
        stamp(&prev);
        let v = fetch().unwrap_or(prev);
        stamp(&v);
        v
    });
    let _ = fs::remove_file(&lock);
    Some(latest)
}

/// Update hint for `dots status`, e.g. `0.3.0 available · dots self-update`.
/// Asks GitHub at most once a day (3 s timeout, silent on failure, also when
/// offline); the answer is cached in `<state>/update-check`.
/// `DOTS_NO_UPDATE_CHECK` turns it off.
pub fn hint(home: &Path) -> Option<String> {
    if std::env::var_os("DOTS_NO_UPDATE_CHECK").is_some() {
        return None;
    }
    let cache = util::state_dir(home).join("update-check");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let read = || fs::read_to_string(&cache).unwrap_or_default();
    let latest = fresh(&read(), now)
        .or_else(|| refresh(&cache, now, || latest(Some(3)).ok()))
        .unwrap_or_else(|| field(&read(), "latest").unwrap_or_default().to_string());
    let (_, method) = installed().ok()?;
    newer(&latest, VERSION).then(|| format!("{latest} available · {}", method.upgrade()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse("0.10.0-rc.1"), Some((0, 10, 0)));
        assert_eq!(parse("1.2"), None);
        assert!(newer("0.10.0", "0.9.9"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("", "0.2.0"));
        assert_eq!(
            tag_from_url("https://github.com/emsrdl/dots/releases/tag/v0.3.0\n").as_deref(),
            Some("0.3.0")
        );
        assert_eq!(
            tag_from_url("https://github.com/emsrdl/dots/releases"),
            None
        );
    }

    #[test]
    fn install_method_from_path() {
        let m = |p: &str| {
            Method::of(
                Path::new(p),
                Some(Path::new("/home/u/.local/share/cargo/bin")),
            )
        };
        assert_eq!(m("/opt/homebrew/Cellar/dots/0.2.0/bin/dots"), Method::Brew);
        assert_eq!(m("/usr/local/Cellar/dots/0.2.0/bin/dots"), Method::Brew);
        assert_eq!(
            m("/home/linuxbrew/.linuxbrew/Cellar/dots/0.2.0/bin/dots"),
            Method::Brew
        );
        assert_eq!(m("/home/u/.cargo/bin/dots"), Method::Cargo);
        assert_eq!(m("/home/u/.local/share/cargo/bin/dots"), Method::Cargo);
        assert_eq!(m("/home/u/.local/bin/dots"), Method::Binary);
    }

    #[test]
    fn cache_is_fresh_for_a_day() {
        let c = "checked=1000\nlatest=0.3.0\n";
        assert_eq!(fresh(c, 1000 + 60).as_deref(), Some("0.3.0"));
        assert_eq!(fresh(c, 1000 + CHECK_EVERY_SECS), None);
        assert_eq!(fresh("checked=1000\nlatest=\n", 1001).as_deref(), Some(""));
        assert_eq!(fresh("garbage", 1001), None);
    }

    #[test]
    fn v21_one_refresh_at_a_time() {
        let tmp = tempfile::tempdir().unwrap();
        let cache = tmp.path().join("update-check");
        fs::write(&cache, "checked=1\nlatest=0.1.0\n").unwrap();

        // another process holds the lock: no request, cache untouched
        fs::write(cache.with_extension("lock"), "").unwrap();
        assert_eq!(refresh(&cache, 1_000_000, || panic!("fetched")), None);
        assert_eq!(
            fs::read_to_string(&cache).unwrap(),
            "checked=1\nlatest=0.1.0\n"
        );
        fs::remove_file(cache.with_extension("lock")).unwrap();

        // stamped before the request, result stored, lock released
        let v = refresh(&cache, 1_000_000, || {
            assert!(
                fs::read_to_string(&cache)
                    .unwrap()
                    .starts_with("checked=1000000")
            );
            Some("0.3.0".into())
        });
        assert_eq!(v.as_deref(), Some("0.3.0"));
        assert!(!cache.with_extension("lock").exists());
        // fresh now: a second refresh does not ask again
        assert_eq!(
            refresh(&cache, 1_000_001, || panic!("fetched twice")).as_deref(),
            Some("0.3.0")
        );
        // offline keeps the previous answer
        assert_eq!(
            refresh(&cache, 9_000_000, || None).as_deref(),
            Some("0.3.0")
        );
    }

    #[test]
    fn checksum_listing() {
        let sums = "abc  dots-v1.0.0-x.tar.gz\ndef *dots-v1.0.0-y.tar.gz\n";
        assert_eq!(
            expected(sums, "dots-v1.0.0-x.tar.gz").as_deref(),
            Some("abc")
        );
        assert_eq!(
            expected(sums, "dots-v1.0.0-y.tar.gz").as_deref(),
            Some("def")
        );
        assert_eq!(expected(sums, "dots-v1.0.0-z.tar.gz"), None);
    }

    /// A release archive whose `dots` is a script printing `dots <reports>`.
    fn release(tmp: &Path, name: &str, reports: &str) -> (PathBuf, PathBuf) {
        let src = tmp.join("src");
        fs::create_dir_all(src.join(name)).unwrap();
        let bin = src.join(name).join("dots");
        fs::write(&bin, format!("#!/bin/sh\necho dots {reports}\n")).unwrap();
        Command::new("chmod").arg("755").arg(&bin).status().unwrap();
        let archive = tmp.join(format!("{name}.tar.gz"));
        let st = Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&src)
            .arg(name)
            .status()
            .unwrap();
        assert!(st.success());
        let work = tmp.join("work");
        fs::create_dir_all(&work).unwrap();
        (archive, work)
    }

    #[test]
    fn v20_self_update_verifies_before_replacing() {
        let tmp = tempfile::tempdir().unwrap();
        let name = "dots-v9.9.9-test";
        let exe = tmp.path().join("dots");
        let (archive, work) = release(tmp.path(), name, "9.9.9");
        let good = format!("{}  {name}.tar.gz\n", sha256(&archive).unwrap());

        // wrong checksum, missing entry, wrong reported version: old binary stays
        fs::write(&exe, "old").unwrap();
        let bad = format!("{}  {name}.tar.gz\n", "0".repeat(64));
        let e = install_archive(&archive, &bad, name, "9.9.9", &exe, &work).unwrap_err();
        assert!(e.to_string().contains("checksum mismatch"), "{e}");
        let e = install_archive(&archive, "", name, "9.9.9", &exe, &work).unwrap_err();
        assert!(e.to_string().contains("not in SHA256SUMS"), "{e}");
        let e = install_archive(&archive, &good, name, "9.9.8", &exe, &work).unwrap_err();
        assert!(e.to_string().contains("expected dots 9.9.8"), "{e}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");

        install_archive(&archive, &good, name, "9.9.9", &exe, &work).unwrap();
        let out = Command::new(&exe).arg("--version").output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "dots 9.9.9");
    }
}
