//! Link state and backups under `~/.local/state/dots/` (tool-managed).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::util::{read_optional, write_atomic};

/// Tool-managed, machine-local; never inside the synced repo.
pub fn dir(home: &Path) -> PathBuf {
    home.join(".local/state/dots")
}

pub fn path(home: &Path) -> PathBuf {
    dir(home).join("state.toml")
}

pub fn backups_dir(home: &Path) -> PathBuf {
    dir(home).join("backups")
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
        let path = path(home);
        match read_optional(&path)? {
            None => Ok(State::default()),
            Some(src) => {
                toml::from_str(&src).with_context(|| format!("parsing {}", path.display()))
            }
        }
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        write_atomic(&path(home), toml::to_string(self)?.as_bytes())
    }
}

/// Copy `src` to `backups/<ts>/<rel>` before it is replaced (V5 `[r]estore`).
/// Returns the backup path.
pub fn backup(home: &Path, ts: &str, rel: &Path, src: &Path) -> Result<PathBuf> {
    let dest = backups_dir(home).join(ts).join(rel);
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
