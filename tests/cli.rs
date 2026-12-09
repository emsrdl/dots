//! End-to-end tests: run the real `dots` binary with an isolated `$HOME`,
//! an isolated git config, and non-TTY stdin. One section per §V invariant.

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

fn put(p: &Path, s: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}

fn is_link(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

impl Env {
    fn new() -> Env {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        fs::write(
            root.join("gitconfig"),
            "[user]\n\tname = t\n\temail = t@example.invalid\n[commit]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n",
        )
        .unwrap();
        let repo = home.join(".files");
        Env {
            _tmp: tmp,
            root,
            home,
            repo,
        }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_dots"));
        c.args(args)
            .current_dir(&self.home)
            .env("HOME", &self.home)
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    #[track_caller]
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(o.status.success(), "dots {args:?} failed:\n{out}");
        out
    }

    #[track_caller]
    fn fail(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(
            !o.status.success(),
            "dots {args:?} unexpectedly succeeded:\n{out}"
        );
        out
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }

    /// Repo with a manifest and machine config (`dots init` on an existing dir).
    fn with_repo(manifest: &str) -> Env {
        let e = Env::new();
        put(&e.repo.join("dots.toml"), manifest);
        e.ok(&["init", "--profile", "full"]);
        e
    }

    fn manifest(&self) -> String {
        fs::read_to_string(self.repo.join("dots.toml")).unwrap()
    }
}

/// Full recursive listing incl. link targets and file bytes.
fn snapshot(root: &Path) -> Vec<String> {
    fn rec(p: &Path, v: &mut Vec<String>) {
        let mut es: Vec<_> = fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        es.sort();
        for e in es {
            let md = fs::symlink_metadata(&e).unwrap();
            if md.file_type().is_symlink() {
                v.push(format!(
                    "L {} {}",
                    e.display(),
                    fs::read_link(&e).unwrap().display()
                ));
            } else if md.is_dir() {
                v.push(format!("D {}", e.display()));
                rec(&e, v);
            } else {
                v.push(format!("F {} {:?}", e.display(), fs::read(&e).unwrap()));
            }
        }
    }
    let mut v = Vec::new();
    rec(root, &mut v);
    v
}

const MANIFEST: &str = r#"
ignore = [".git", ".DS_Store"]
[modules.base]
ignore = ["README.md"]
[modules.base.install]
brew = ["git", "fish"]
run = ["echo base-hook"]
[modules.extended]
when = { profile = "full" }
[modules.extended.install]
brew = ["fish", "bat"]
run = ["echo base-hook"]
[modules.never]
when = { os = "windows" }
"#;

// ------------------------------------------------------------------ V1

#[test]
fn v1_v13_dry_run_and_status_are_strictly_read_only() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.zshrc"), "z");
    put(&e.repo.join("base/.same"), "s");
    put(&e.home.join(".same"), "s");
    put(&e.repo.join("base/.conf"), "repo");
    put(&e.home.join(".conf"), "home");
    put(&e.repo.join("extended/.config/x/y"), "y");
    // git repo with an upstream and uncommitted changes
    let bare = e.root.join("remote.git");
    e.git(
        &e.root,
        &["init", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    e.git(&e.repo, &["init", "-b", "main"]);
    e.git(
        &e.repo,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    e.git(&e.repo, &["add", "-A"]);
    e.git(&e.repo, &["commit", "-qm", "init"]);
    e.git(&e.repo, &["push", "-qu", "origin", "main"]);
    put(&e.repo.join("base/.dirty"), "d");
    // make the index stat-stale so a non-read-only `git status` would rewrite it
    let f = e.repo.join("base/.zshrc");
    fs::write(&f, "z").unwrap();

    let before = (snapshot(&e.root), snapshot(&bare));
    for args in [
        vec!["--dry"],
        vec!["--dry-run", "--install", "-y"],
        vec!["sync", "--dry", "--on-conflict", "adopt"],
        vec!["link", "--dry"],
        vec!["unlink", "--dry"],
        vec!["install", "--dry"],
        vec!["status"],
    ] {
        e.run(&args);
        assert_eq!(
            (snapshot(&e.root), snapshot(&bare)),
            before,
            "{args:?} wrote to disk"
        );
    }
}

// ------------------------------------------------------------------ V2

#[test]
fn v2_hard_errors_block_all_mutations() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.would-create"), "c");
    put(&e.repo.join("base/.foreign"), "f");
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();
    put(&e.repo.join("base/.dup"), "1");
    put(&e.repo.join("extended/.dup"), "2");
    let before = snapshot(&e.root);
    let out = e.fail(&["link"]);
    assert!(
        out.contains("foreign symlink") && out.contains("provided by both"),
        "{out}"
    );
    assert!(out.contains("nothing changed"));
    assert_eq!(snapshot(&e.root), before);
}

// ------------------------------------------------------------------ V3

#[test]
fn v3_conflict_without_tty_or_with_abort_changes_nothing() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.would-create"), "c");
    put(&e.repo.join("base/.conf"), "repo\n");
    put(&e.home.join(".conf"), "home\n");
    let before = snapshot(&e.root);
    e.fail(&["link"]);
    e.fail(&["link", "--on-conflict", "abort"]);
    e.fail(&["sync", "-y"]);
    assert_eq!(snapshot(&e.root), before);
}

// ------------------------------------------------------------------ V4

#[test]
fn v4_identical_files_heal_silently() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.config/app/settings.json"), "{}");
    put(&e.home.join(".config/app/settings.json"), "{}");
    let out = e.ok(&["link"]);
    assert!(out.contains("heal"), "{out}");
    assert!(is_link(&e.home.join(".config/app/settings.json")));
}

// ------------------------------------------------------------------ V5

#[test]
fn v5_adopt_and_restore() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.a"), "repo\n");
    put(&e.home.join(".a"), "home\n");
    e.ok(&["link", "--on-conflict", "adopt"]);
    assert_eq!(
        fs::read_to_string(e.repo.join("base/.a")).unwrap(),
        "home\n"
    );
    assert!(is_link(&e.home.join(".a")));

    put(&e.repo.join("base/.r"), "repo\n");
    put(&e.home.join(".r"), "home\n");
    e.ok(&["link", "--on-conflict", "restore"]);
    assert_eq!(fs::read_to_string(e.home.join(".r")).unwrap(), "repo\n");
    let backups = e.home.join(".local/state/dots/backups");
    let ts = fs::read_dir(&backups)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(fs::read_to_string(ts.join(".r")).unwrap(), "home\n");
}

#[test]
fn v5_dry_run_shows_diff() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.d"), "one\ntwo\n");
    put(&e.home.join(".d"), "one\nthree\n");
    let out = e.ok(&["link", "--dry"]);
    assert!(out.contains("-two") && out.contains("+three"), "{out}");
}

// ------------------------------------------------------------------ V6

#[test]
fn v6_relative_stow_links_normalized_foreign_untouched() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.config/tmux/tmux.conf"), "t");
    fs::create_dir_all(e.home.join(".config/tmux")).unwrap();
    symlink(
        "../../.files/base/.config/tmux/tmux.conf",
        e.home.join(".config/tmux/tmux.conf"),
    )
    .unwrap();
    // dangling relative stow link into the repo for a file that was deleted
    symlink(".files/base/.gone", e.home.join(".gone")).unwrap();
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();

    e.ok(&["link"]);
    assert_eq!(
        fs::read_link(e.home.join(".config/tmux/tmux.conf")).unwrap(),
        e.repo.join("base/.config/tmux/tmux.conf")
    );
    e.ok(&["unlink"]);
    assert!(!e.home.join(".config/tmux").exists());
    assert!(is_link(&e.home.join(".foreign")));
}

// ------------------------------------------------------------------ V7

#[test]
fn v7_profile_switch_unlinks_and_prunes() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.zshrc"), "z");
    put(&e.repo.join("extended/.config/deep/er/f"), "f");
    put(&e.home.join(".config/keep/mine"), "m");
    e.ok(&["link"]);
    assert!(is_link(&e.home.join(".config/deep/er/f")));

    e.ok(&["config", "set-profiles", "minimal"]);
    let out = e.ok(&["link"]);
    assert!(out.contains("unlink"), "{out}");
    assert!(!e.home.join(".config/deep").exists());
    assert!(e.home.join(".config/keep/mine").exists());
    assert!(is_link(&e.home.join(".zshrc")));

    // deleting a repo file removes its link too
    fs::remove_file(e.repo.join("base/.zshrc")).unwrap();
    e.ok(&["link"]);
    assert!(!e.home.join(".zshrc").exists() && !is_link(&e.home.join(".zshrc")));
    assert!(e.home.is_dir() && e.home.join(".config").is_dir());
}

// ------------------------------------------------------------------ V8

#[test]
fn v8_ignored_paths_are_never_linked() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/README.md"), "r");
    put(&e.repo.join("base/.DS_Store"), "d");
    put(&e.repo.join("base/.config/nvim/.git/HEAD"), "h");
    put(&e.repo.join("base/.config/nvim/init.lua"), "i");
    e.ok(&["link"]);
    assert!(is_link(&e.home.join(".config/nvim/init.lua")));
    assert!(!e.home.join("README.md").exists());
    assert!(!e.home.join(".DS_Store").exists());
    assert!(!e.home.join(".config/nvim/.git").exists());
}

// ------------------------------------------------------------------ V9

#[test]
fn v9_state_files_written_atomically() {
    let e = Env::with_repo(MANIFEST);
    put(&e.repo.join("base/.zshrc"), "z");
    e.ok(&["link"]);
    e.ok(&["config", "set-sync-install", "true"]);
    let dir = e.home.join(".local/state/dots");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["config.toml", "state.toml"]);
    let st = fs::read_to_string(dir.join("state.toml")).unwrap();
    assert!(st.contains(".zshrc"), "{st}");
    assert!(
        fs::read_to_string(dir.join("config.toml"))
            .unwrap()
            .contains("sync_install = true")
    );
}

// ------------------------------------------------------------------ V10

#[test]
fn v10_install_dedups_and_runs_hooks_in_repo() {
    let e = Env::with_repo(MANIFEST);
    let out = e.ok(&["install", "--dry"]);
    assert_eq!(out.matches("echo base-hook").count(), 1, "{out}");
    if out.contains("brew bundle") {
        assert!(
            out.contains("brew \"git\"\n") || out.contains("brew \"git\""),
            "{out}"
        );
        assert_eq!(out.matches("brew \"fish\"").count(), 1, "{out}");
    } else {
        assert!(out.contains("`brew` not found"), "{out}");
    }

    // only `run` (never touch real package managers in tests)
    let e =
        Env::with_repo("[modules.base.install]\nrun = [\"pwd > ran.txt\", \"pwd > ran.txt\"]\n");
    e.ok(&["install"]);
    let pwd = fs::read_to_string(e.repo.join("ran.txt")).unwrap();
    assert_eq!(Path::new(pwd.trim()).canonicalize().unwrap(), e.repo);
}

// ------------------------------------------------------------------ V11

#[test]
fn v11_add_refusals_and_happy_path() {
    let e = Env::with_repo("[modules.base]\n");
    put(&e.root.join("outside"), "o");
    let outside = e.root.join("outside");
    e.fail(&["add", outside.to_str().unwrap(), "-m", "base"]);

    symlink("/etc/hosts", e.home.join(".ext")).unwrap();
    e.fail(&["add", "~/.ext", "-m", "base"]);

    put(&e.home.join(".ssh/id_ed25519"), "KEY");
    let before = snapshot(&e.root);
    let out = e.fail(&["add", ".ssh/id_ed25519", "-m", "base"]);
    assert!(out.contains("--force"), "{out}");
    assert_eq!(snapshot(&e.root), before);

    put(&e.home.join(".config/fish/config.fish"), "fish");
    let out = e.ok(&["add", ".config/fish", "--module", "shell"]);
    assert!(out.contains("declared [modules.shell]"), "{out}");
    assert!(e.manifest().contains("[modules.shell]"));
    assert!(is_link(&e.home.join(".config/fish/config.fish")));
    assert_eq!(
        fs::read_to_string(e.repo.join("shell/.config/fish/config.fish")).unwrap(),
        "fish"
    );
    let out = e.fail(&["add", ".config/fish/config.fish", "-m", "shell"]);
    assert!(out.contains("already managed"), "{out}");

    put(&e.home.join(".gitconfig"), "home");
    put(&e.repo.join("base/.gitconfig"), "repo");
    let out = e.fail(&["add", ".gitconfig", "-m", "base"]);
    assert!(out.contains("already present"), "{out}");
}

// ------------------------------------------------------------------ init + sync

#[test]
fn greenfield_init_then_sync_commits() {
    let e = Env::new();
    e.ok(&["init"]);
    assert!(e.repo.join(".git").is_dir() && e.repo.join("base").is_dir());
    assert!(e.repo.join("README.md").exists());
    let out = e.ok(&["sync", "-m", "first"]);
    assert!(out.contains("committed: first"), "{out}");
    assert!(!e.home.join(".gitkeep").exists());
}

#[test]
fn sync_pushes_and_second_machine_clones() {
    let a = Env::with_repo(MANIFEST);
    put(&a.repo.join("base/.zshrc"), "z");
    let bare = a.root.join("remote.git");
    a.git(
        &a.root,
        &["init", "--bare", "-b", "main", bare.to_str().unwrap()],
    );
    a.git(&a.repo, &["init", "-b", "main"]);
    a.git(
        &a.repo,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    );
    let out = a.ok(&["-y"]);
    assert!(out.contains("committed: update: "), "{out}");
    assert!(is_link(&a.home.join(".zshrc")));

    // non-interactive without -y: commits but does not push
    put(&a.repo.join("base/.vimrc"), "v");
    let out = a.ok(&[]);
    assert!(out.contains("not pushing"), "{out}");
    a.ok(&["-y"]);

    let b = Env::new();
    b.ok(&["init", bare.to_str().unwrap(), "--profile", "full"]);
    assert_eq!(fs::read_to_string(b.home.join(".vimrc")).unwrap(), "v");
    assert!(is_link(&b.home.join(".zshrc")));
}

#[test]
fn init_infers_manifest_for_existing_dir() {
    let e = Env::new();
    for d in ["base", "mac", "linux-arch", "scripts"] {
        fs::create_dir_all(e.repo.join(d)).unwrap();
    }
    let out = e.ok(&["init"]);
    assert!(out.contains("base, linux-arch, mac"), "{out}");
    let m = e.manifest();
    assert!(
        m.contains("[modules.linux-arch]") && m.contains("has_cmd = \"pacman\""),
        "{m}"
    );
    assert!(!m.contains("[modules.scripts]"));
}

// ------------------------------------------------------------------ I.cli

#[test]
fn global_dir_flag_works_with_subcommands() {
    let e = Env::with_repo(MANIFEST);
    let other = e.root.join("elsewhere");
    fs::rename(&e.repo, &other).unwrap();
    let d = other.to_str().unwrap();
    e.fail(&["status"]);
    e.ok(&["--dir", d, "status"]);
    e.ok(&["status", "--dir", d]);
    e.ok(&["--dir", d, "link", "--dry"]);
    e.ok(&["--dir", d, "--dry"]);
    // sync-only flags make no sense with another subcommand
    let out = e.fail(&["-y", "link"]);
    assert!(out.contains("only apply to sync"), "{out}");
}
