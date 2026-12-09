//! Machine config (`~/.config/dots/config.toml`) and link state (`~/.local/state/dots/`).
//! All writes are atomic: temp file in the same dir + fsync + `rename` (V9).

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use toml::Value;

use crate::util;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub repo: PathBuf,
    pub profiles: Vec<String>,
    pub installs: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    repo: Option<PathBuf>,
    profiles: Vec<String>,
    installs: Option<bool>,
}

impl Config {
    /// `None` if this machine was never set up with `dots init`.
    pub fn load(home: &Path) -> Result<Option<Config>> {
        let path = util::config_path(home);
        let Some(src) = read_optional(&path)? else {
            return Ok(None);
        };
        let raw: RawConfig =
            toml::from_str(&src).with_context(|| format!("invalid {}", path.display()))?;
        let repo = match raw.repo {
            Some(r) => util::expand_path(&r, home)?,
            None => util::default_repo(home),
        };
        Ok(Some(Config {
            repo,
            profiles: raw.profiles,
            installs: raw.installs.unwrap_or(true),
        }))
    }

    /// The file `dots init` writes once; afterwards it belongs to the user.
    pub fn render(&self, home: &Path) -> String {
        let repo = match self.repo.strip_prefix(home) {
            Ok(rel) => format!("~/{}", rel.display()),
            Err(_) => self.repo.display().to_string(),
        };
        let profiles = Value::Array(
            self.profiles
                .iter()
                .map(|p| Value::String(p.clone()))
                .collect(),
        );
        format!(
            "# dots machine config. Edit freely; `dots config` lists available profiles.\n\
             repo = {}\n\
             profiles = {profiles}\n\
             # false: only link and sync, never install packages or run setup scripts\n\
             installs = {}\n",
            Value::String(repo),
            self.installs
        )
    }

    pub fn write(&self, home: &Path) -> Result<()> {
        write_atomic(&util::config_path(home), self.render(home).as_bytes())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    /// Paths relative to `$HOME` of symlinks dots created and owns.
    #[serde(default)]
    pub managed_links: BTreeSet<PathBuf>,
}

impl State {
    pub fn load(home: &Path) -> Result<State> {
        let path = util::state_path(home);
        match read_optional(&path)? {
            None => Ok(State::default()),
            Some(src) => {
                toml::from_str(&src).with_context(|| format!("parsing {}", path.display()))
            }
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        write_atomic(&util::state_path(home), toml::to_string(self)?.as_bytes())
    }
}

fn read_optional(path: &Path) -> Result<Option<String>> {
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

/// Copy `src` to `backups/<ts>/<rel>` before it is replaced (V5 `[r]estore`).
/// Returns the backup path.
pub fn backup(home: &Path, ts: &str, rel: &Path, src: &Path) -> Result<PathBuf> {
    let dest = util::backups_dir(home).join(ts).join(rel);
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p).with_context(|| format!("creating {}", p.display()))?;
    }
    fs::copy(src, &dest)
        .with_context(|| format!("backing up {} -> {}", src.display(), dest.display()))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_missing_then_roundtrip() {
        let h = tempfile::tempdir().unwrap();
        assert_eq!(Config::load(h.path()).unwrap(), None);
        let c = Config {
            repo: h.path().join(".files"),
            profiles: vec!["base".into(), "mac".into()],
            installs: false,
        };
        c.write(h.path()).unwrap();
        let src = fs::read_to_string(util::config_path(h.path())).unwrap();
        assert!(src.contains("repo = \"~/.files\""), "{src}");
        assert!(src.contains("profiles = [\"base\", \"mac\"]"), "{src}");
        assert_eq!(Config::load(h.path()).unwrap(), Some(c));
    }

    #[test]
    fn config_defaults_and_rejects_unknown_keys() {
        let h = tempfile::tempdir().unwrap();
        let p = util::config_path(h.path());
        write_atomic(&p, b"profiles = []\n").unwrap();
        let c = Config::load(h.path()).unwrap().unwrap();
        assert_eq!(c.repo, h.path().join(".files"));
        assert!(c.installs);
        write_atomic(&p, b"profiles = []\nsync_install = true\n").unwrap();
        assert!(Config::load(h.path()).is_err());
    }

    #[test]
    fn state_roundtrip() {
        let h = tempfile::tempdir().unwrap();
        assert!(State::load(h.path()).unwrap().managed_links.is_empty());
        let mut s = State::default();
        s.managed_links.insert(".config/fish/config.fish".into());
        s.managed_links.insert(".zshrc".into());
        s.save(h.path()).unwrap();
        assert_eq!(State::load(h.path()).unwrap(), s);
    }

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
    fn backup_copies_to_timestamped_rel_path() {
        let h = tempfile::tempdir().unwrap();
        let src = h.path().join(".zshrc");
        fs::write(&src, "mine").unwrap();
        let b = backup(
            h.path(),
            "20260101-000000",
            Path::new(".config/z/.zshrc"),
            &src,
        )
        .unwrap();
        assert_eq!(
            b,
            h.path()
                .join(".local/state/dots/backups/20260101-000000/.config/z/.zshrc")
        );
        assert_eq!(fs::read_to_string(b).unwrap(), "mine");
        assert!(src.exists());
    }
}
