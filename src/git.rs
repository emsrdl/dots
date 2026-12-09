//! Thin wrapper over the system `git` binary (never libgit2): keeps the user's
//! SSH agent, credential helpers and config (`pull.rebase`, signing, …).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};

pub struct Git {
    dir: PathBuf,
}

fn check(out: Output, what: &str) -> Result<String> {
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        bail!("git {what} failed: {}", err.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `git clone <url> <dir>` with progress on the terminal.
pub fn clone(url: &str, dir: &Path) -> Result<()> {
    let st = Command::new("git")
        .arg("clone")
        .arg(url)
        .arg(dir)
        .status()
        .context("running git (is it installed?)")?;
    if !st.success() {
        bail!("git clone {url} failed ({st})");
    }
    Ok(())
}

/// Short host name for default commit messages.
pub fn hostname() -> String {
    Command::new("hostname")
        .arg("-s")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown-host".into())
}

pub fn default_message() -> String {
    format!(
        "update: {} from {}",
        crate::util::timestamp_human(),
        hostname()
    )
}

impl Git {
    pub fn new(dir: &Path) -> Git {
        Git {
            dir: dir.to_path_buf(),
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new("git");
        c.arg("-C").arg(&self.dir);
        // Read-only commands (status) must never refresh/rewrite .git/index (V1).
        c.env("GIT_OPTIONAL_LOCKS", "0");
        c
    }

    /// Captured output; error on non-zero exit.
    fn read(&self, args: &[&str]) -> Result<String> {
        let out = self
            .cmd()
            .args(args)
            .output()
            .context("running git (is it installed?)")?;
        check(out, &args.join(" "))
    }

    /// Inherit stdio (progress, prompts, hooks visible); error on failure.
    fn run(&self, args: &[&str]) -> Result<()> {
        let st = self
            .cmd()
            .args(args)
            .status()
            .context("running git (is it installed?)")?;
        if !st.success() {
            bail!("git {} failed ({st})", args.join(" "));
        }
        Ok(())
    }

    fn ok(&self, args: &[&str]) -> bool {
        self.cmd()
            .args(args)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn is_repo(&self) -> bool {
        self.dir.join(".git").exists() && self.ok(&["rev-parse", "--git-dir"])
    }

    /// `git mv <from> <to>` (paths relative to the repo).
    pub fn mv(&self, from: &str, to: &str) -> Result<()> {
        self.read(&["mv", from, to]).map(|_| ())
    }

    pub fn init(&self) -> Result<()> {
        self.read(&["init", "-b", "main"]).map(|_| ())
    }

    pub fn remotes(&self) -> Result<Vec<String>> {
        Ok(self
            .read(&["remote"])?
            .lines()
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .collect())
    }

    pub fn has_remote(&self) -> bool {
        self.remotes().map(|r| !r.is_empty()).unwrap_or(false)
    }

    /// Upstream of the current branch, e.g. `origin/main`.
    pub fn upstream(&self) -> Option<String> {
        self.read(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub fn has_commits(&self) -> bool {
        self.ok(&["rev-parse", "--verify", "-q", "HEAD"])
    }

    pub fn branch(&self) -> Option<String> {
        self.read(&["symbolic-ref", "--short", "-q", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
    }

    /// `git pull --autostash`. Returns false (skipped) without an upstream.
    pub fn pull(&self) -> Result<bool> {
        if self.upstream().is_none() {
            return Ok(false);
        }
        self.run(&["pull", "--autostash"])?;
        Ok(true)
    }

    /// `git status --short` output (empty = clean).
    pub fn status_short(&self) -> Result<String> {
        self.read(&["status", "--short"])
    }

    /// `git add -A && git commit -m <msg>`; false if there was nothing to commit.
    pub fn commit_all(&self, msg: &str) -> Result<bool> {
        self.read(&["add", "-A"])?;
        if self.ok(&["diff", "--cached", "--quiet"]) && self.has_commits() {
            return Ok(false);
        }
        self.run(&["commit", "-q", "-m", msg])?;
        Ok(true)
    }

    /// Commits not yet on the upstream (all commits if no upstream yet).
    pub fn ahead(&self) -> Result<usize> {
        if !self.has_commits() {
            return Ok(0);
        }
        let range = match self.upstream() {
            Some(u) => format!("{u}..HEAD"),
            None => "HEAD".into(),
        };
        Ok(self
            .read(&["rev-list", "--count", &range])?
            .trim()
            .parse()?)
    }

    /// `--stat` of what a push would send.
    pub fn outgoing_stat(&self) -> Result<String> {
        match self.upstream() {
            Some(u) => self.read(&["diff", "--stat", &format!("{u}..HEAD")]),
            None => self.read(&["show", "--stat", "--format=", "HEAD"]),
        }
    }

    /// Push; sets upstream on first push. Returns false if no remote.
    pub fn push(&self) -> Result<bool> {
        if self.upstream().is_some() {
            self.run(&["push"])?;
            return Ok(true);
        }
        let remotes = self.remotes()?;
        let Some(remote) = remotes.iter().find(|r| *r == "origin").or(remotes.first()) else {
            return Ok(false);
        };
        self.run(&["push", "-u", remote, "HEAD"])?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configure(g: &Git) {
        for (k, v) in [
            ("user.name", "t"),
            ("user.email", "t@example.invalid"),
            ("commit.gpgsign", "false"),
        ] {
            g.read(&["config", k, v]).unwrap();
        }
    }

    #[test]
    fn local_repo_without_remote() {
        let tmp = tempfile::tempdir().unwrap();
        let g = Git::new(tmp.path());
        assert!(!g.is_repo());
        g.init().unwrap();
        configure(&g);
        assert!(g.is_repo());
        assert_eq!(g.branch().as_deref(), Some("main"));
        assert!(!g.has_remote());
        assert!(!g.pull().unwrap(), "pull skipped without upstream");
        std::fs::write(tmp.path().join("f"), "1").unwrap();
        assert!(!g.status_short().unwrap().is_empty());
        assert!(g.commit_all("first").unwrap());
        assert!(g.status_short().unwrap().is_empty());
        assert!(!g.commit_all("noop").unwrap());
        assert!(!g.push().unwrap(), "push skipped without remote");
    }

    #[test]
    fn remote_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let bare = tmp.path().join("remote.git");
        Git::new(tmp.path())
            .read(&["init", "--bare", "-b", "main", bare.to_str().unwrap()])
            .unwrap();
        let work = tmp.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let g = Git::new(&work);
        g.init().unwrap();
        configure(&g);
        g.read(&["remote", "add", "origin", bare.to_str().unwrap()])
            .unwrap();
        std::fs::write(work.join("a"), "1").unwrap();
        g.commit_all("a").unwrap();
        assert_eq!(g.ahead().unwrap(), 1);
        assert!(g.outgoing_stat().unwrap().contains('a'));
        assert!(g.push().unwrap());
        assert_eq!(g.upstream().as_deref(), Some("origin/main"));
        assert_eq!(g.ahead().unwrap(), 0);

        // second clone pulls the change with --autostash over a dirty tree
        let other = tmp.path().join("other");
        clone(bare.to_str().unwrap(), &other).unwrap();
        let o = Git::new(&other);
        configure(&o);
        std::fs::write(work.join("b"), "2").unwrap();
        g.commit_all("b").unwrap();
        g.push().unwrap();
        std::fs::write(other.join("a"), "local edit").unwrap();
        assert!(o.pull().unwrap());
        assert!(other.join("b").exists());
        assert_eq!(
            std::fs::read_to_string(other.join("a")).unwrap(),
            "local edit"
        );
    }

    #[test]
    fn default_message_shape() {
        let m = default_message();
        assert!(m.starts_with("update: ") && m.contains(" UTC from "), "{m}");
    }
}
