//! Thin wrapper over the system `git` binary (never libgit2): keeps the user's
//! SSH agent, credential helpers and config (`pull.rebase`, signing, …).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, bail};

pub struct Git {
    dir: PathBuf,
}

fn check(out: Output, what: &str) -> Result<String> {
    if !out.status.success() {
        // Both streams: hooks and merge conflicts report on stdout.
        let text = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stderr).trim(),
            String::from_utf8_lossy(&out.stdout).trim()
        );
        bail!("git {what} failed: {}", text.trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Lines of quiet git output worth showing even on success (e.g. autostash conflicts).
fn notable(output: &str) -> Vec<String> {
    output
        .lines()
        .map(str::trim)
        .filter(|l| {
            let lower = l.to_lowercase();
            lower.contains("conflict")
                || lower.starts_with("warning:")
                || lower.starts_with("error:")
        })
        .map(str::to_string)
        .collect()
}

/// Result of `pull`: commits that came from the upstream, notable git messages.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pulled {
    pub commits: usize,
    pub notes: Vec<String>,
}

/// Runs a git command quietly unless `-v` (then with the terminal). Returns
/// the captured stdout + stderr on success; on failure the error carries both.
fn exec(mut c: Command, what: &str) -> Result<String> {
    if crate::ui::verbose() {
        let st = c.status().context("running git (is it installed?)")?;
        if !st.success() {
            bail!("git {what} failed ({st})");
        }
        return Ok(String::new());
    }
    let out = c.output().context("running git (is it installed?)")?;
    let both = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    check(out, what)?;
    Ok(both)
}

/// `git clone <url> <dir>` (prompts still reach the terminal).
pub fn clone(url: &str, dir: &Path) -> Result<()> {
    let mut c = Command::new("git");
    c.arg("clone").arg(url).arg(dir);
    exec(c, &format!("clone {url}")).map(drop)
}

/// Files changed, insertions, deletions of a commit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Stat {
    pub files: usize,
    pub insertions: usize,
    pub deletions: usize,
}

/// Parse ` 3 files changed, 10 insertions(+), 2 deletions(-)`.
fn parse_shortstat(s: &str) -> Stat {
    let mut st = Stat::default();
    for part in s.split(',') {
        let mut it = part.split_whitespace();
        let n: usize = it.next().and_then(|n| n.parse().ok()).unwrap_or(0);
        match it.next().unwrap_or("") {
            w if w.starts_with("file") => st.files = n,
            w if w.starts_with("insertion") => st.insertions = n,
            w if w.starts_with("deletion") => st.deletions = n,
            _ => {}
        }
    }
    st
}

/// Unified diff of two files via `git diff --no-index`, independent of the
/// user's git config (plain Myers, 3 lines of context, no function names in
/// hunk headers): the hunks, or `None` for binary or non-UTF-8 files.
pub fn diff_files(a: &Path, b: &Path) -> Result<Option<String>> {
    let out = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "diff",
            "--no-index",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-indent-heuristic",
            "--",
        ])
        .arg(a)
        .arg(b)
        .output()
        .context("running git (is it installed?)")?;
    // Exit 1 = the files differ.
    if !matches!(out.status.code(), Some(0 | 1)) {
        bail!(
            "git diff failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let Ok(text) = String::from_utf8(out.stdout) else {
        return Ok(None);
    };
    if text.lines().any(|l| l.starts_with("Binary files")) {
        return Ok(None);
    }
    Ok(Some(
        text.lines()
            .skip_while(|l| !l.starts_with("@@"))
            .map(|l| match l.strip_prefix("@@").and_then(|r| r.find("@@")) {
                // `@@ -1,2 +1,2 @@ fn main() {` → `@@ -1,2 +1,2 @@`
                Some(end) => format!("{}\n", &l[..end + 4]),
                None => format!("{l}\n"),
            })
            .collect(),
    ))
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

    /// Quiet unless `-v`; see `exec`.
    fn run(&self, args: &[&str]) -> Result<String> {
        let mut c = self.cmd();
        c.args(args);
        exec(c, &args.join(" "))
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

    fn remotes(&self) -> Result<Vec<String>> {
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

    fn has_commits(&self) -> bool {
        self.ok(&["rev-parse", "--verify", "-q", "HEAD"])
    }

    pub fn branch(&self) -> Option<String> {
        self.read(&["symbolic-ref", "--short", "-q", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
    }

    fn head(&self) -> Option<String> {
        self.read(&["rev-parse", "-q", "--verify", "HEAD"])
            .ok()
            .map(|s| s.trim().to_string())
    }

    /// `git pull --autostash`; `None` without an upstream. Counts only commits
    /// that came from the upstream (not rebased local commits or a merge commit).
    /// Fails if the pull left conflicts, e.g. re-applying the autostash, so they
    /// are never committed.
    pub fn pull(&self) -> Result<Option<Pulled>> {
        if self.upstream().is_none() {
            return Ok(None);
        }
        let before = self.head();
        let output = self.run(&["pull", "--autostash"])?;
        let conflicted = self.read(&["diff", "--name-only", "--diff-filter=U"])?;
        if !conflicted.trim().is_empty() {
            bail!(
                "the pull left conflicts in {}; resolve them (git -C {} status), then run dots again",
                conflicted.split_whitespace().collect::<Vec<_>>().join(", "),
                self.dir.display()
            );
        }
        let commits = match before {
            Some(b) => self
                .read(&["rev-list", "--count", &format!("{b}..@{{u}}")])?
                .trim()
                .parse()
                .unwrap_or(0),
            None => 0,
        };
        Ok(Some(Pulled {
            commits,
            notes: notable(&output),
        }))
    }

    /// `git status --short` output (empty = clean).
    pub fn status_short(&self) -> Result<String> {
        // Porcelain: the same lines, whatever `status.*` the user configured.
        self.read(&["status", "--porcelain"])
    }

    /// Number of files `commit_all` would commit (edits inside submodules are not).
    pub fn uncommitted(&self) -> Result<usize> {
        Ok(self
            .read(&[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=dirty",
            ])?
            .lines()
            .count())
    }

    /// Those of `paths` (relative to the repo) that HEAD does not hold exactly
    /// as they are on disk: new, ignored, changed, or all without a commit.
    pub fn not_in_head(&self, paths: &[String]) -> Result<Vec<String>> {
        if !self.is_repo() || !self.has_commits() {
            return Ok(paths.to_vec());
        }
        let names = |args: &[&str]| -> Result<BTreeSet<String>> {
            Ok(self.read(args)?.split('\0').map(str::to_string).collect())
        };
        let held = names(&["ls-tree", "-r", "-z", "--name-only", "HEAD"])?;
        // `status`, not `diff`: diff rewrites the index despite GIT_OPTIONAL_LOCKS (V13).
        let changed = names(&[
            "status",
            "-z",
            "--porcelain",
            "--no-renames",
            "--untracked-files=no",
        ])?;
        // Edits of skip-worktree / assume-unchanged files are invisible to `status`.
        let flagged = names(&["ls-files", "-v", "-z"])?;
        let unsafe_paths: BTreeSet<&str> = changed
            .iter()
            .filter_map(|l| l.get(3..))
            .chain(
                flagged
                    .iter()
                    .filter(|l| !l.starts_with("H "))
                    .filter_map(|l| l.get(2..)),
            )
            .collect();
        Ok(paths
            .iter()
            .filter(|p| !held.contains(*p) || unsafe_paths.contains(p.as_str()))
            .cloned()
            .collect())
    }

    /// Whether the next `commit_all` leaves any file in `dir`, so that the
    /// folder exists in other clones.
    pub fn keeps(&self, dir: &str) -> Result<bool> {
        let files = self.read(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            dir,
        ])?;
        Ok(files
            .split_terminator('\0')
            .any(|f| self.dir.join(f).symlink_metadata().is_ok()))
    }

    /// Shows what `commit_all` would commit (stat + patch, new files included)
    /// in git's pager.
    pub fn show_uncommitted(&self) -> Result<()> {
        use std::os::unix::process::ExitStatusExt;
        let (from, to) = self.uncommitted_trees()?;
        let st = self
            .cmd()
            .args(["diff", "--stat", "--patch", &from, &to])
            .status()
            .context("running git (is it installed?)")?;
        // SIGPIPE: the pager was closed before the end of the diff.
        if !st.success() && st.signal() != Some(13) && st.code() != Some(128 + 13) {
            bail!("git diff failed");
        }
        Ok(())
    }

    /// The trees before and after the next `commit_all`. Stages into a
    /// temporary copy of the index; the real one stays as it is.
    fn uncommitted_trees(&self) -> Result<(String, String)> {
        let index = self
            .dir
            .join(self.read(&["rev-parse", "--git-path", "index"])?.trim());
        let tmp = index.with_file_name(format!("index.dots-tmp.{}", std::process::id()));
        let staged = || {
            if index.exists() {
                std::fs::copy(&index, &tmp)
                    .with_context(|| format!("copying {}", index.display()))?;
            }
            let git = |args: &[&str]| {
                let out = self
                    .cmd()
                    .env("GIT_INDEX_FILE", &tmp)
                    .args(args)
                    .output()
                    .context("running git (is it installed?)")?;
                check(out, &args.join(" "))
            };
            git(&["add", "-A"])?;
            git(&["write-tree"])
        };
        let to = staged();
        let _ = std::fs::remove_file(&tmp);
        let from = if self.has_commits() {
            "HEAD".into()
        } else {
            self.read(&["hash-object", "-t", "tree", "/dev/null"])?
        };
        Ok((from.trim().into(), to?.trim().into()))
    }

    /// `git add -A && git commit -m <msg>`; `None` if there was nothing to commit.
    pub fn commit_all(&self, msg: &str) -> Result<Option<Stat>> {
        self.read(&["add", "-A"])?;
        if self.ok(&["diff", "--cached", "--quiet"]) && self.has_commits() {
            return Ok(None);
        }
        let stat = parse_shortstat(&self.read(&["diff", "--cached", "--shortstat"])?);
        self.run(&["commit", "-q", "-m", msg])?;
        Ok(Some(stat))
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

    /// Upstream commits not yet in HEAD (as of the last fetch).
    pub fn behind(&self) -> Result<usize> {
        if self.upstream().is_none() || !self.has_commits() {
            return Ok(0);
        }
        Ok(self
            .read(&["rev-list", "--count", "HEAD..@{u}"])?
            .trim()
            .parse()?)
    }

    /// Commits `push` would send: `<push target>..HEAD`, all of HEAD when the
    /// target branch does not exist yet.
    fn outgoing_range(&self) -> String {
        match self.push_target() {
            Some(t) if self.ok(&["rev-parse", "--verify", "-q", &format!("refs/remotes/{t}")]) => {
                format!("{t}..HEAD")
            }
            _ => "HEAD".into(),
        }
    }

    /// Number of commits `push` would send.
    pub fn outgoing(&self) -> Result<usize> {
        if !self.has_commits() {
            return Ok(0);
        }
        Ok(self
            .read(&["rev-list", "--count", &self.outgoing_range()])?
            .trim()
            .parse()?)
    }

    /// `--stat` of the last commit (for `-v`).
    pub fn last_commit_stat(&self) -> Result<String> {
        self.read(&["show", "--stat", "--format=", "HEAD"])
    }

    fn config(&self, key: &str) -> Option<String> {
        self.read(&["config", "--get", key])
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    /// Where `push` sends commits, e.g. `origin/main`, honouring
    /// `branch.<name>.pushRemote` and `remote.pushDefault` like git does
    /// (`None` without a remote).
    pub fn push_target(&self) -> Option<String> {
        let branch = self.branch()?;
        let upstream = self.upstream();
        let up_remote = upstream
            .as_deref()
            .and_then(|u| u.split_once('/'))
            .map(|(r, _)| r.to_string());
        let remote = self
            .config(&format!("branch.{branch}.pushRemote"))
            .or_else(|| self.config("remote.pushDefault"))
            .or(up_remote.clone())
            .or_else(|| {
                let remotes = self.remotes().ok()?;
                remotes
                    .iter()
                    .find(|r| *r == "origin")
                    .or(remotes.first())
                    .cloned()
            })?;
        match upstream {
            Some(u) if Some(&remote) == up_remote.as_ref() => Some(u),
            _ => Some(format!("{remote}/{branch}")),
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
        assert_eq!(g.pull().unwrap(), None, "pull skipped without upstream");
        std::fs::write(tmp.path().join("f"), "1").unwrap();
        assert!(!g.status_short().unwrap().is_empty());
        let st = g.commit_all("first").unwrap().unwrap();
        assert_eq!((st.files, st.insertions), (1, 1));
        assert!(g.status_short().unwrap().is_empty());
        assert!(g.commit_all("noop").unwrap().is_none());
        assert!(!g.push().unwrap(), "push skipped without remote");
    }

    #[test]
    fn uncommitted_diff_includes_new_files_and_keeps_the_index() {
        let tmp = tempfile::tempdir().unwrap();
        let g = Git::new(tmp.path());
        g.init().unwrap();
        configure(&g);
        let diff = || {
            let (from, to) = g.uncommitted_trees().unwrap();
            g.read(&["diff", &from, &to]).unwrap()
        };
        let put = |f: &str, s: &str| std::fs::write(tmp.path().join(f), s).unwrap();
        put("a", "one\n");
        assert!(diff().contains("+one"), "before the first commit");
        g.commit_all("a").unwrap();
        g.read(&["config", "status.branch", "true"]).unwrap();
        assert_eq!(g.uncommitted().unwrap(), 0);
        assert!(g.status_short().unwrap().is_empty());

        put("a", "two\n");
        std::fs::create_dir(tmp.path().join("d")).unwrap();
        put("d/x", "new\n");
        put("d/y", "new\n");
        assert_eq!(g.uncommitted().unwrap(), 3, "files, not folders");
        let index = || std::fs::read(tmp.path().join(".git/index")).unwrap();
        let before = index();
        let d = diff();
        assert!(d.contains("-one") && d.contains("+two"), "{d}");
        assert!(d.contains("b/d/x") && d.contains("b/d/y"), "{d}");
        assert_eq!(index(), before);
        let left = std::fs::read_dir(tmp.path().join(".git")).unwrap();
        assert!(!left.flatten().any(|e| {
            let n = e.file_name();
            n.to_string_lossy().contains("dots-tmp")
        }));
    }

    #[test]
    fn not_in_head_finds_everything_git_could_not_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let g = Git::new(tmp.path());
        let put = |f: &str, s: &str| std::fs::write(tmp.path().join(f), s).unwrap();
        let all = ["clean file", "changed", "staged", "new", "ignored", "[x]"].map(String::from);
        assert_eq!(g.not_in_head(&all).unwrap(), all, "no repo");
        g.init().unwrap();
        configure(&g);
        assert_eq!(g.not_in_head(&all).unwrap(), all, "no commit");
        for f in ["clean file", "changed", "staged", "x", "[x]"] {
            put(f, "1");
        }
        put(".gitignore", "ignored");
        g.commit_all("a").unwrap();
        put("changed", "2");
        put("staged", "2");
        g.read(&["add", "staged"]).unwrap();
        put("new", "1");
        put("ignored", "1");
        put("x", "2");
        assert_eq!(
            g.not_in_head(&all).unwrap(),
            ["changed", "staged", "new", "ignored"]
        );

        // edits hidden from `git status`
        for flag in ["--skip-worktree", "--assume-unchanged"] {
            g.read(&["update-index", flag, "clean file"]).unwrap();
            assert!(g.not_in_head(&all).unwrap().contains(&all[0]), "{flag}");
            let no = flag.replace("--", "--no-");
            g.read(&["update-index", &no, "clean file"]).unwrap();
        }

        // same content, new mtime: clean, and the index is not refreshed (V13)
        let index = || std::fs::read(tmp.path().join(".git/index")).unwrap();
        let before = index();
        let f = std::fs::File::options()
            .write(true)
            .open(tmp.path().join("clean file"))
            .unwrap();
        f.set_modified(std::time::UNIX_EPOCH).unwrap();
        assert!(!g.not_in_head(&all).unwrap().contains(&all[0]));
        assert_eq!(index(), before);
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
        assert!(g.last_commit_stat().unwrap().contains('a'));
        assert!(g.push().unwrap());
        assert_eq!(g.upstream().as_deref(), Some("origin/main"));
        assert_eq!(g.push_target().as_deref(), Some("origin/main"));
        // pushRemote redirects pushes: the target must follow it
        let fork = tmp.path().join("fork.git");
        g.read(&["init", "--bare", "-b", "main", fork.to_str().unwrap()])
            .unwrap();
        g.read(&["remote", "add", "fork", fork.to_str().unwrap()])
            .unwrap();
        g.read(&["config", "branch.main.pushRemote", "fork"])
            .unwrap();
        assert_eq!(g.push_target().as_deref(), Some("fork/main"));
        assert_eq!(g.ahead().unwrap(), 0, "in sync with origin");
        assert_eq!(
            g.outgoing().unwrap(),
            1,
            "fork/main does not exist: all of HEAD"
        );
        g.read(&["config", "--unset", "branch.main.pushRemote"])
            .unwrap();
        assert_eq!(g.outgoing().unwrap(), 0);

        // second clone pulls the change with --autostash over a dirty tree
        let other = tmp.path().join("other");
        clone(bare.to_str().unwrap(), &other).unwrap();
        let o = Git::new(&other);
        configure(&o);
        std::fs::write(work.join("b"), "2").unwrap();
        g.commit_all("b").unwrap();
        g.push().unwrap();
        std::fs::write(other.join("a"), "local edit").unwrap();
        assert_eq!(o.pull().unwrap().map(|p| p.commits), Some(1));
        assert!(other.join("b").exists());
        assert_eq!(
            std::fs::read_to_string(other.join("a")).unwrap(),
            "local edit"
        );
    }

    #[test]
    fn pull_counts_upstream_commits_and_stops_on_autostash_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let bare = tmp.path().join("r.git");
        Git::new(tmp.path())
            .read(&["init", "--bare", "-b", "main", bare.to_str().unwrap()])
            .unwrap();
        let a = Git::new(&tmp.path().join("a"));
        std::fs::create_dir(tmp.path().join("a")).unwrap();
        a.init().unwrap();
        configure(&a);
        a.read(&["remote", "add", "origin", bare.to_str().unwrap()])
            .unwrap();
        std::fs::write(tmp.path().join("a/f"), "1\n").unwrap();
        a.commit_all("one").unwrap();
        a.push().unwrap();
        let bdir = tmp.path().join("b");
        clone(bare.to_str().unwrap(), &bdir).unwrap();
        let b = Git::new(&bdir);
        configure(&b);
        b.read(&["config", "pull.rebase", "true"]).unwrap();

        // b has a local commit; a pushes one: rebase pull counts 1, not 2
        std::fs::write(bdir.join("g"), "local\n").unwrap();
        b.commit_all("local").unwrap();
        std::fs::write(tmp.path().join("a/f"), "2\n").unwrap();
        a.commit_all("two").unwrap();
        a.push().unwrap();
        assert_eq!(b.pull().unwrap().unwrap().commits, 1);
        assert_eq!(b.behind().unwrap(), 0);

        // uncommitted edit that conflicts with the incoming change → error, no commit
        std::fs::write(tmp.path().join("a/f"), "3\n").unwrap();
        a.commit_all("three").unwrap();
        a.push().unwrap();
        std::fs::write(bdir.join("f"), "mine\n").unwrap();
        let e = b.pull().unwrap_err().to_string();
        assert!(e.contains("conflicts in f"), "{e}");
    }

    #[test]
    fn diff_files_text_and_binary() {
        let tmp = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            tmp.path().join("a"),
            tmp.path().join("b"),
            tmp.path().join("c"),
        );
        std::fs::write(&a, "one\ntwo\n").unwrap();
        std::fs::write(&b, "one\nthree\n").unwrap();
        std::fs::write(&c, b"a\0b").unwrap();
        let (x, y) = (tmp.path().join("x"), tmp.path().join("y"));
        std::fs::write(&x, b"\xff\n").unwrap();
        std::fs::write(&y, b"\xfe\n").unwrap();
        assert_eq!(
            diff_files(&x, &y).unwrap(),
            None,
            "non-UTF-8 counts as binary"
        );
        let d = diff_files(&a, &b).unwrap().unwrap();
        assert!(
            d.starts_with("@@") && d.contains("-two\n") && d.contains("+three\n"),
            "{d}"
        );
        // no function name after the hunk range
        let body: String = (1..=12).map(|i| format!("  line{i}\n")).collect();
        std::fs::write(&a, format!("fn f() {{\n{body}}}\n")).unwrap();
        std::fs::write(
            &b,
            format!("fn f() {{\n{}}}\n", body.replace("line9", "LINE9")),
        )
        .unwrap();
        let d = diff_files(&a, &b).unwrap().unwrap();
        assert!(d.lines().next().unwrap().ends_with(" @@"), "{d}");
        assert_eq!(diff_files(&a, &c).unwrap(), None);
    }

    #[test]
    fn shortstat_parsing() {
        let s = parse_shortstat(" 37 files changed, 72 insertions(+), 111 deletions(-)\n");
        assert_eq!((s.files, s.insertions, s.deletions), (37, 72, 111));
        let s = parse_shortstat(" 1 file changed, 1 deletion(-)");
        assert_eq!((s.files, s.insertions, s.deletions), (1, 0, 1));
    }

    #[test]
    fn default_message_shape() {
        let m = default_message();
        assert!(m.starts_with("update: ") && m.contains(" UTC from "), "{m}");
    }
}
