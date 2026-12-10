//! Machine config `~/.config/dots/config.toml`: written once by `dots init`, then the user's.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;
use toml::Value;

use crate::ui;
use crate::util::{self, read_optional, write_atomic};

/// User-edited machine config.
pub fn path(home: &Path) -> PathBuf {
    home.join(".config/dots/config.toml")
}

pub fn default_repo(home: &Path) -> PathBuf {
    home.join(".files")
}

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
        let path = path(home);
        let Some(src) = read_optional(&path)? else {
            return Ok(None);
        };
        let raw: RawConfig =
            toml::from_str(&src).with_context(|| format!("invalid {}", path.display()))?;
        let repo = match raw.repo {
            Some(r) => util::expand_path(&r, home)?,
            None => default_repo(home),
        };
        Ok(Some(Config {
            repo,
            profiles: raw.profiles,
            installs: raw.installs.unwrap_or(true),
        }))
    }

    /// The file `dots init` writes once; afterwards it belongs to the user.
    pub fn render(&self, home: &Path) -> String {
        let repo = ui::tilde(&self.repo, home);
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
        write_atomic(&path(home), self.render(home).as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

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
        let src = fs::read_to_string(path(h.path())).unwrap();
        assert!(src.contains("repo = \"~/.files\""), "{src}");
        assert!(src.contains("profiles = [\"base\", \"mac\"]"), "{src}");
        assert_eq!(Config::load(h.path()).unwrap(), Some(c));
    }

    #[test]
    fn config_defaults_and_rejects_unknown_keys() {
        let h = tempfile::tempdir().unwrap();
        let p = path(h.path());
        write_atomic(&p, b"profiles = []\n").unwrap();
        let c = Config::load(h.path()).unwrap().unwrap();
        assert_eq!(c.repo, h.path().join(".files"));
        assert!(c.installs);
        write_atomic(&p, b"profiles = []\nsync_install = true\n").unwrap();
        assert!(Config::load(h.path()).is_err());
    }
}
