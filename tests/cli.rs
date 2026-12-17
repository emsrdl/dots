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
            "[user]\n\tname = t\n\temail = t@example.invalid\n[commit]\n\tgpgsign = false\n[init]\n\tdefaultBranch = main\n[maintenance]\n\tauto = false\n",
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
            .env("DOTS_NO_UPDATE_CHECK", "1")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn last_commit(&self) -> String {
        let o = Command::new("git")
            .args([
                "-C",
                self.repo.to_str().unwrap(),
                "log",
                "-1",
                "--format=%s",
            ])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn config_path(&self) -> PathBuf {
        self.home.join(".config/dots/config.toml")
    }

    fn set_config(&self, profiles: &[&str], installs: bool) {
        let p: Vec<String> = profiles.iter().map(|p| format!("{p:?}")).collect();
        put(
            &self.config_path(),
            &format!("profiles = [{}]\ninstalls = {installs}\n", p.join(", ")),
        );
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

    /// Repo with a manifest, module folders, and a machine config from `dots init`.
    fn with_repo(manifest: &str, dirs: &[&str]) -> Env {
        let e = Env::new();
        put(&e.repo.join("dots.toml"), manifest);
        for d in dirs {
            fs::create_dir_all(e.repo.join("configs").join(d)).unwrap();
        }
        e.ok(&["init", "--profile", "full", "--no-install"]);
        e
    }

    fn standard() -> Env {
        Env::with_repo(MANIFEST, &["base", "extended", "nomatch"])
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
ignore = ["README.md"]

[profiles.min]
when = "always"
configs = ["base"]
packages = ["base"]

[profiles.full]
configs = ["base", "extended"]
packages = ["base", "extended", "tools"]

[profiles.never]
when = { has_cmd = "dots-no-such-cmd" }
configs = ["nomatch"]

[packages.base]
brew = ["git", "fish"]

[packages.extended]
brew = ["fish", "bat", "cask:zed"]

[packages.tools]
brew = ["git"]
"#;

// ------------------------------------------------------------------ V1

#[test]
fn v1_v13_dry_run_and_status_are_strictly_read_only() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(&e.repo.join("configs/base/.same"), "s");
    put(&e.home.join(".same"), "s");
    put(&e.repo.join("configs/base/.conf"), "repo");
    put(&e.home.join(".conf"), "home");
    put(&e.repo.join("configs/extended/.config/x/y"), "y");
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
    put(&e.repo.join("configs/base/.dirty"), "d");
    // make the index stat-stale so a non-read-only `git status` would rewrite it
    let f = e.repo.join("configs/base/.zshrc");
    fs::write(&f, "z").unwrap();

    let before = (snapshot(&e.root), snapshot(&bare));
    for args in [
        vec!["--dry"],
        vec!["--dry-run", "-y"],
        vec!["--dry", "--on-conflict", "adopt"],
        vec!["link", "--dry"],
        vec!["unlink", "--dry"],
        vec!["install", "--dry"],
        vec!["status"],
        vec!["status", "-v"],
        vec!["config"],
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
    let e = Env::standard();
    put(&e.repo.join("configs/base/.would-create"), "c");
    put(&e.repo.join("configs/base/.foreign"), "f");
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();
    put(&e.repo.join("configs/base/.dup"), "1");
    put(&e.repo.join("configs/extended/.dup"), "2");
    let before = snapshot(&e.root);
    let out = e.fail(&["link"]);
    assert!(
        out.contains("foreign symlink") && out.contains("provided by both"),
        "{out}"
    );
    assert!(out.contains("Nothing changed, 2 problems"), "{out}");
    assert_eq!(snapshot(&e.root), before);
}

// ------------------------------------------------------------------ V3

#[test]
fn v3_conflict_without_tty_or_with_abort_changes_nothing() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.would-create"), "c");
    put(&e.repo.join("configs/base/.conf"), "repo\n");
    put(&e.home.join(".conf"), "home\n");
    let before = snapshot(&e.root);
    e.fail(&["link"]);
    e.fail(&["link", "--on-conflict", "abort"]);
    e.fail(&["-y"]);
    assert_eq!(snapshot(&e.root), before);
}

// ------------------------------------------------------------------ V4

#[test]
fn v4_identical_files_heal_silently() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/app/settings.json"), "{}");
    put(&e.home.join(".config/app/settings.json"), "{}");
    let out = e.ok(&["link"]);
    assert!(out.contains("heal"), "{out}");
    assert!(is_link(&e.home.join(".config/app/settings.json")));
}

// ------------------------------------------------------------------ V5

#[test]
fn v5_adopt_and_restore() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.a"), "repo\n");
    put(&e.home.join(".a"), "home\n");
    e.ok(&["link", "--on-conflict", "adopt"]);
    assert_eq!(
        fs::read_to_string(e.repo.join("configs/base/.a")).unwrap(),
        "home\n"
    );
    assert!(is_link(&e.home.join(".a")));

    put(&e.repo.join("configs/base/.r"), "repo\n");
    put(&e.home.join(".r"), "home\n");
    let out = e.ok(&["link", "--on-conflict", "restore"]);
    assert!(
        out.contains("version is saved in ~/.local/state/dots/backups/"),
        "{out}"
    );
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
    let e = Env::standard();
    put(&e.repo.join("configs/base/.d"), "one\ntwo\n");
    put(&e.home.join(".d"), "one\nthree\n");
    let out = e.ok(&["link", "--dry"]);
    assert!(out.contains("-two") && out.contains("+three"), "{out}");
}

// ------------------------------------------------------------------ V6

#[test]
fn v6_relative_stow_links_normalized_foreign_untouched() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/tmux/tmux.conf"), "t");
    fs::create_dir_all(e.home.join(".config/tmux")).unwrap();
    symlink(
        "../../.files/configs/base/.config/tmux/tmux.conf",
        e.home.join(".config/tmux/tmux.conf"),
    )
    .unwrap();
    // dangling relative stow link into the repo for a file that was deleted
    symlink(".files/configs/base/.gone", e.home.join(".gone")).unwrap();
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();

    e.ok(&["link"]);
    assert_eq!(
        fs::read_link(e.home.join(".config/tmux/tmux.conf")).unwrap(),
        e.repo.join("configs/base/.config/tmux/tmux.conf")
    );
    e.ok(&["unlink"]);
    assert!(!e.home.join(".config/tmux").exists());
    assert!(is_link(&e.home.join(".foreign")));
    // never created by dots (untracked stow leftover): left alone
    assert!(is_link(&e.home.join(".gone")));
}

#[test]
fn v6_owned_links_elsewhere_in_the_repo_are_repointed() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/tmux/tmux.conf"), "t");
    put(&e.repo.join("configs/base/.zshrc"), "z");
    fs::create_dir_all(e.home.join(".config/tmux")).unwrap();
    // dangling links to other places inside the repo are still ours
    symlink(
        "../../.files/base/.config/tmux/tmux.conf",
        e.home.join(".config/tmux/tmux.conf"),
    )
    .unwrap();
    symlink(e.repo.join("base/.zshrc"), e.home.join(".zshrc")).unwrap();
    let out = e.ok(&["link"]);
    assert!(out.contains("Linked 2 files (2 relinked)"), "{out}");
    assert_eq!(
        fs::read_link(e.home.join(".config/tmux/tmux.conf")).unwrap(),
        e.repo.join("configs/base/.config/tmux/tmux.conf")
    );
    assert_eq!(fs::read_to_string(e.home.join(".zshrc")).unwrap(), "z");
}

// ------------------------------------------------------------------ V7

#[test]
fn v24_missing_folder_never_removes_links() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(&e.repo.join("configs/extended/.ext"), "x");
    e.ok(&["link"]);
    // folder renamed (or a typo in dots.toml): its links must stay
    fs::rename(e.repo.join("configs/base"), e.repo.join("configs/renamed")).unwrap();
    let before = snapshot(&e.root);
    for args in [&["link"][..], &[][..]] {
        let out = e.fail(args);
        assert!(
            out.contains("1 link would be removed, but `base` has no folder in configs/"),
            "{out}"
        );
    }
    assert_eq!(snapshot(&e.root), before);
    assert!(is_link(&e.home.join(".zshrc")));
    // the folder is back; a file deleted from an existing folder still unlinks (V7)
    fs::rename(e.repo.join("configs/renamed"), e.repo.join("configs/base")).unwrap();
    fs::remove_dir_all(e.repo.join("configs/extended")).unwrap();
    fs::create_dir_all(e.repo.join("configs/extended")).unwrap();
    assert!(e.ok(&["link"]).contains("1 removed"));
    assert!(is_link(&e.home.join(".zshrc")) && !e.home.join(".ext").exists());
}

#[test]
fn v7_profile_switch_unlinks_and_prunes() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(&e.repo.join("configs/extended/.config/deep/er/f"), "f");
    put(&e.home.join(".config/keep/mine"), "m");
    e.ok(&["link"]);
    assert!(is_link(&e.home.join(".config/deep/er/f")));

    e.set_config(&["min"], false);
    let out = e.ok(&["link"]);
    assert!(
        out.contains("1 removed") && out.contains("− ~/.config/deep/er/f"),
        "{out}"
    );
    assert!(!e.home.join(".config/deep").exists());
    assert!(e.home.join(".config/keep/mine").exists());
    assert!(is_link(&e.home.join(".zshrc")));

    // deleting a repo file removes its link too
    fs::remove_file(e.repo.join("configs/base/.zshrc")).unwrap();
    e.ok(&["link"]);
    assert!(!e.home.join(".zshrc").exists() && !is_link(&e.home.join(".zshrc")));
    assert!(e.home.is_dir() && e.home.join(".config").is_dir());
}

// ------------------------------------------------------------------ V8

#[test]
fn v8_ignored_paths_are_never_linked() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/README.md"), "r");
    put(&e.repo.join("configs/base/.DS_Store"), "d");
    put(&e.repo.join("configs/base/.config/nvim/.git/HEAD"), "h");
    put(&e.repo.join("configs/base/.config/nvim/init.lua"), "i");
    e.ok(&["link"]);
    assert!(is_link(&e.home.join(".config/nvim/init.lua")));
    assert!(!e.home.join("README.md").exists());
    assert!(!e.home.join(".DS_Store").exists());
    assert!(!e.home.join(".config/nvim/.git").exists());
}

// ------------------------------------------------------------------ V9

#[test]
fn v9_state_files_written_atomically() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    e.ok(&["link"]);
    let names = |d: &Path| -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(d)
            .unwrap()
            .map(|x| x.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let dir = e.home.join(".local/state/dots");
    assert_eq!(names(&dir), vec!["state.toml"]);
    assert_eq!(names(&e.home.join(".config/dots")), vec!["config.toml"]);
    let st = fs::read_to_string(dir.join("state.toml")).unwrap();
    assert!(st.contains(".zshrc"), "{st}");
    let cfg = fs::read_to_string(e.config_path()).unwrap();
    assert!(
        cfg.contains("profiles = [\"full\"]") && cfg.contains("installs = false"),
        "{cfg}"
    );
}

// ------------------------------------------------------------------ V10

#[test]
fn v10_install_dry_dedups_packages() {
    let e = Env::standard();
    let out = e.ok(&["install", "--dry", "-v"]);
    assert!(out.contains("running because you asked"), "{out}");
    let mac = cfg!(target_os = "macos");
    let casks = if mac { "1 cask" } else { "0 casks" };
    assert!(
        out.contains(&format!("brew    3 packages, {casks}")),
        "{out}"
    );
    let names = out
        .lines()
        .find(|l| l.contains("git") && l.contains("bat"))
        .unwrap_or_else(|| panic!("{out}"));
    assert_eq!(names.matches("fish").count(), 1, "{out}");
    assert_eq!(names.contains("cask:zed"), mac, "{out}");
}

// ------------------------------------------------------------------ V14

#[test]
fn v14_invalid_manifest_is_rejected_before_any_action() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(
        &e.repo.join("dots.toml"),
        "[profiles.full]\nconfigs = [\"base\"]\npackages = [\"nope\"]\n",
    );
    let before = snapshot(&e.root);
    let out = e.fail(&["link"]);
    assert!(
        out.contains("lists packages `nope`, but there is no [packages.nope]"),
        "{out}"
    );
    assert_eq!(snapshot(&e.root), before);

    // a module folder missing after a fresh clone (git drops empty dirs) only warns
    put(
        &e.repo.join("dots.toml"),
        "[profiles.full]\nconfigs = [\"base\", \"missing\"]\n",
    );
    let out = e.ok(&["link"]);
    assert!(
        out.contains("configs `missing` has no folder: create `configs/missing/` or run `dots new configs missing`"),
        "{out}"
    );
    assert!(is_link(&e.home.join(".zshrc")));
}

// ------------------------------------------------------------------ V15

#[test]
fn v15_profiles_come_from_config_only() {
    let e = Env::new();
    assert!(e.fail(&["status"]).contains("dots init"));
    put(&e.repo.join("dots.toml"), MANIFEST);
    for d in ["base", "extended", "nomatch"] {
        fs::create_dir_all(e.repo.join("configs").join(d)).unwrap();
    }
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(&e.repo.join("configs/extended/.ext"), "x");

    // no --profile: `when` suggests (min is "always"; never needs a missing command)
    let out = e.ok(&["init", "--no-install"]);
    assert!(
        out.contains("Linked 1 file") && out.contains("Next:"),
        "{out}"
    );
    let cfg = fs::read_to_string(e.config_path()).unwrap();
    assert!(cfg.contains("profiles = [\"min\"]"), "{cfg}");
    assert!(is_link(&e.home.join(".zshrc")) && !e.home.join(".ext").exists());

    let out = e.fail(&["init"]);
    assert!(out.contains("already set up"), "{out}");

    e.set_config(&["ful"], false);
    let out = e.fail(&["status"]);
    assert!(
        out.contains("unknown profile `ful`") && out.contains("available: full, min, never"),
        "{out}"
    );
    e.set_config(&["full"], false);
    e.ok(&["link"]);
    assert!(is_link(&e.home.join(".ext")));
}

// ------------------------------------------------------------------ V16 + V17

const SCRIPTED: &str = "[profiles.full]\nconfigs = [\"base\"]\nsetup = [\"base\"]\n";
const UNSCRIPTED: &str = "[profiles.full]\nconfigs = [\"base\"]\n";

/// `SCRIPTED` set up with its `setup/base.sh` (a listed script must exist).
fn scripted() -> Env {
    let e = Env::new();
    put(&e.repo.join("dots.toml"), SCRIPTED);
    marker_script(&e);
    fs::create_dir_all(e.repo.join("configs/base")).unwrap();
    e.ok(&["init", "--profile", "full", "--no-install"]);
    e
}

fn marker_script(e: &Env) {
    put(
        &e.repo.join("setup/base.sh"),
        "check() { test -e \"$DOTS_REPO/ran\"; }\napply() { pwd > ran; }\n",
    );
}

#[test]
fn v16_setup_script_runs_in_repo_and_is_idempotent() {
    let e = scripted();
    marker_script(&e);
    e.set_config(&["full"], true);
    let out = e.ok(&["install"]);
    assert!(out.contains("base.sh applied"), "{out}");
    let pwd = fs::read_to_string(e.repo.join("ran")).unwrap();
    assert_eq!(Path::new(pwd.trim()).canonicalize().unwrap(), e.repo);
    let out = e.ok(&["install"]);
    assert!(out.contains("base.sh already set up"), "{out}");

    put(
        &e.repo.join("setup/base.sh"),
        "check() { false; }\napply() { :; }\n",
    );
    let out = e.fail(&["install"]);
    assert!(out.contains("check still fails after apply"), "{out}");
}

#[test]
fn v17_installs_false_init_and_sync_never_install() {
    let e = Env::new();
    put(&e.repo.join("dots.toml"), SCRIPTED);
    marker_script(&e);
    e.ok(&["init", "--profile", "full", "--no-install"]);
    assert!(!e.repo.join("ran").exists());
    e.ok(&[]);
    assert!(!e.repo.join("ran").exists());
    let out = e.ok(&["install"]);
    assert!(out.contains("running because you asked"), "{out}");
    assert!(e.repo.join("ran").exists());
}

#[test]
fn check_validates_and_tries_linking() {
    // before `dots init`: the repo alone, no machine part
    let e = Env::new();
    put(&e.repo.join("dots.toml"), MANIFEST);
    for d in ["base", "extended", "nomatch", "parked"] {
        put(&e.repo.join("configs").join(d).join(format!(".{d}")), d);
    }
    let out = e.ok(&["check"]);
    assert!(out.contains("dots.toml is valid\n"), "{out}");
    assert!(out.contains("nomatch") && out.contains("by hand"), "{out}");
    assert!(out.contains("not set up yet"), "{out}");
    assert!(out.contains("configs/parked/ is in no profile"), "{out}");
    assert!(out.contains("profile") && !out.contains("active"), "{out}");

    // set up: active profiles marked, linking verdict
    e.ok(&["init", "--profile", "full", "--no-install"]);
    let out = e.ok(&["check"]);
    let row = |name: &str| out.lines().find(|l| l.contains(name)).unwrap_or("");
    assert!(out.contains("active  profile"), "{out}");
    assert!(
        row("full").contains('●') && !row("nomatch").contains('●'),
        "{out}"
    );
    // lists stack one entry per line, under their column heads
    let lines: Vec<&str> = out.lines().collect();
    let head = row("active  profile");
    let full = lines.iter().position(|l| l.contains("full")).unwrap();
    let (second, third) = (lines[full + 1], lines[full + 2]);
    assert_eq!(second.find("extended"), head.find("configs"), "{out}");
    assert_eq!(second.rfind("extended"), head.find("packages"), "{out}");
    assert_eq!(third.trim(), "tools", "{out}");
    assert_eq!(third.find("tools"), head.find("packages"), "{out}");
    assert!(
        !second.contains("by hand") && !row("full").contains(','),
        "{out}"
    );
    assert!(
        out.contains("Linking on this machine works · 2 ok"),
        "{out}"
    );

    // a foreign symlink in the way is a hard error
    fs::remove_file(e.home.join(".base")).unwrap();
    std::os::unix::fs::symlink("/elsewhere", e.home.join(".base")).unwrap();
    let before = snapshot(&e.root);
    let out = e.fail(&["check"]);
    assert!(
        out.contains("Linking on this machine would fail: 1 problem"),
        "{out}"
    );
    assert_eq!(snapshot(&e.root), before, "check must not change anything");

    // invalid manifest: error, exit ≠ 0
    put(
        &e.repo.join("dots.toml"),
        "[profiles.x]
modulez = []
",
    );
    let out = e.fail(&["check"]);
    assert!(out.contains("unknown field"), "{out}");
}

#[test]
fn new_configs_creates_the_missing_folder_of_a_listed_one() {
    let e = Env::with_repo(
        "[profiles.full]\nconfigs = [\"base\", \"tools\"]\n",
        &["base"],
    );
    let out = e.ok(&["status"]);
    assert!(out.contains("configs `tools` has no folder"), "{out}");
    let out = e.ok(&["new", "configs", "tools"]);
    assert!(
        out.contains("Created configs/tools/ (in profile full)") && !out.contains("next:"),
        "{out}"
    );
    assert!(e.repo.join("configs/tools/.gitkeep").exists());
    assert!(!e.ok(&["status"]).contains("has no folder"));
    assert!(
        e.manifest().matches("tools").count() == 1,
        "dots.toml unchanged"
    );
    e.fail(&["new", "configs", "tools"]);
}

#[test]
fn v21_status_update_hint_uses_daily_cache() {
    let e = Env::with_repo(UNSCRIPTED, &["base"]);
    let cache = e.home.join(".local/state/dots/update-check");
    e.ok(&["status"]);
    assert!(!cache.exists(), "DOTS_NO_UPDATE_CHECK must skip the check");

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    put(&cache, &format!("checked={now}\nlatest=99.0.0\n"));
    let o = e
        .cmd(&["status"])
        .env_remove("DOTS_NO_UPDATE_CHECK")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("update") && out.contains("99.0.0 available"),
        "{out}"
    );
}

#[test]
fn completions_cover_commands_flags_and_values() {
    let e = Env::new();
    let fish = e.ok(&["completions", "fish"]);
    for needle in [
        "complete -c dots",
        "-a \"self-update\"",
        "-a \"remove\"",
        "-a \"rm\"",
        "__fish_dots_using_subcommand rm\" -l from",
        "-l on-conflict",
        "adopt\\t'Keep your version and move it into the repo'",
        "(__fish_complete_directories)",
        "function __fish_dots_using_subcommand",
        "__fish_dots_using_subcommand completions\" -f -a \"bash elvish fish powershell zsh\"",
    ] {
        assert!(fish.contains(needle), "fish: {needle}\n{fish}");
    }
    for shell in ["zsh", "bash"] {
        let out = e.ok(&["completions", shell]);
        assert!(
            out.contains("self-update") && out.contains("restore"),
            "{shell}"
        );
    }
    e.fail(&["completions", "tcsh"]);
    // Value docs stay out of --help, which keeps it the compact one-line layout.
    let help = e.ok(&["--help"]);
    assert!(
        !help.contains("Possible values:") && help.contains("prompt, abort, adopt, restore"),
        "{help}"
    );
}

#[test]
fn warnings_go_to_stderr() {
    let e = Env::with_repo(UNSCRIPTED, &["base"]);
    put(&e.repo.join("setup/bsae.sh"), "apply() { :; }\n");
    let o = e.run(&["status"]);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(
        err.contains("bsae.sh is in no profile") && !out.contains("never runs"),
        "{out}{err}"
    );
    assert!(out.contains("profiles"), "{out}");
}

#[test]
fn orphan_setup_scripts_are_reported() {
    let e = scripted();
    put(&e.repo.join("setup/base.sh"), "apply() { :; }\n");
    put(&e.repo.join("setup/bsae.sh"), "apply() { :; }\n");
    for args in [&["status"][..], &["install", "--dry"][..]] {
        let out = e.ok(args);
        assert!(
            out.contains("setup/bsae.sh is in no profile")
                && !out.contains("setup/base.sh is in no profile"),
            "{args:?}: {out}"
        );
    }
    // listed but missing: a warning, and only that script fails on install
    fs::remove_file(e.repo.join("setup/base.sh")).unwrap();
    let out = e.ok(&["status"]);
    assert!(out.contains("setup script `base` has no file"), "{out}");
    let out = e.fail(&["install"]);
    assert!(
        out.contains("base.sh: missing (create it with `dots new setup base`)"),
        "{out}"
    );
}

#[test]
fn add_setup_creates_working_template() {
    let e = Env::with_repo(UNSCRIPTED, &["base"]);
    // unknown profile: nothing is created
    e.fail(&["new", "setup", "base", "--profile", "nope"]);
    assert!(!e.repo.join("setup/base.sh").exists());

    let out = e.ok(&["new", "setup", "base", "--profile", "full"]);
    assert!(out.contains("added it to profile full"), "{out}");
    assert!(e.repo.join("setup/base.sh").is_file());
    e.fail(&["new", "setup", "base"]);
    let out = e.ok(&["install"]);
    assert!(out.contains("applied"), "{out}");

    // without --profile: created, with a hint, and it would never run
    let out = e.ok(&["new", "setup", "loose"]);
    assert!(out.contains("dots new setup loose --profile"), "{out}");
    assert!(
        e.ok(&["status"])
            .contains("setup/loose.sh is in no profile")
    );
}

#[test]
fn config_shows_and_validates() {
    let e = Env::standard();
    let out = e.ok(&["config"]);
    assert!(
        out.contains("profiles = [\"full\"]")
            && out.contains("available profiles: full, min, never")
            && out.contains("Config is valid"),
        "{out}"
    );
    e.set_config(&["bogus"], false);
    let out = e.fail(&["config"]);
    assert!(out.contains("unknown profile `bogus`"), "{out}");
}

#[test]
fn status_counts_by_default_lists_with_verbose() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    put(&e.repo.join("configs/base/.vimrc"), "v");
    e.git(&e.repo, &["init", "-q", "-b", "main"]);
    let out = e.ok(&["status"]);
    assert!(
        out.contains("2 to link") && out.contains("status -v") && !out.contains("~/.zshrc"),
        "{out}"
    );
    e.ok(&["link"]);
    put(&e.repo.join("configs/base/.newrc"), "n");
    let out = e.ok(&["status", "-v"]);
    assert!(
        out.contains("+ ~/.newrc") && out.contains("✓ ~/.zshrc"),
        "{out}"
    );
    assert!(
        out.contains("uncommitted") && out.contains("dots.toml"),
        "{out}"
    );
}

// ------------------------------------------------------------------ V11

#[test]
fn v11_add_refusals_and_happy_path() {
    let e = Env::with_repo(
        "[profiles.full]\nconfigs = [\"base\", \"shell\"]\n[profiles.off]\nconfigs = [\"work\"]\n",
        &["base", "shell", "work"],
    );
    put(&e.root.join("outside"), "o");
    let outside = e.root.join("outside");
    e.fail(&["add", outside.to_str().unwrap(), "--to", "base"]);

    symlink("/etc/hosts", e.home.join(".ext")).unwrap();
    e.fail(&["add", "~/.ext", "--to", "base"]);

    put(&e.home.join(".ssh/id_ed25519"), "KEY");
    let before = snapshot(&e.root);
    let out = e.fail(&["add", ".ssh/id_ed25519", "--to", "base"]);
    assert!(out.contains("--force"), "{out}");
    assert_eq!(snapshot(&e.root), before);

    put(&e.home.join(".config/fish/config.fish"), "fish");
    let out = e.fail(&["add", ".config/fish", "--to", "work"]);
    assert!(out.contains("not active"), "{out}");
    e.ok(&["add", ".config/fish", "--to", "shell"]);
    assert!(is_link(&e.home.join(".config/fish/config.fish")));
    assert_eq!(
        fs::read_to_string(e.repo.join("configs/shell/.config/fish/config.fish")).unwrap(),
        "fish"
    );
    let out = e.fail(&["add", ".config/fish/config.fish", "--to", "shell"]);
    assert!(out.contains("already managed"), "{out}");

    put(&e.home.join(".gitconfig"), "home");
    put(&e.repo.join("configs/base/.gitconfig"), "repo");
    let out = e.fail(&["add", ".gitconfig", "--to", "base"]);
    assert!(out.contains("Already present"), "{out}");
}

// ------------------------------------------------------------------ V18

#[test]
fn v18_unlink_copy_materializes_files() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/app/conf"), "c");
    put(&e.repo.join("configs/base/.bin/tool"), "#!/bin/sh");
    fs::set_permissions(
        e.repo.join("configs/base/.bin/tool"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();
    e.ok(&["link"]);
    let repo_before = snapshot(&e.repo);

    let before = snapshot(&e.root);
    let out = e.ok(&["unlink", "--copy", "--dry"]);
    assert!(
        out.contains("would replace 2") && out.contains("= ~/.config/app/conf"),
        "{out}"
    );
    assert_eq!(snapshot(&e.root), before);

    e.ok(&["unlink", "--copy"]);
    let conf = e.home.join(".config/app/conf");
    assert!(!is_link(&conf) && fs::read_to_string(&conf).unwrap() == "c");
    let tool = fs::metadata(e.home.join(".bin/tool")).unwrap();
    assert!(tool.is_file() && tool.permissions().mode() & 0o777 == 0o755);
    assert!(is_link(&e.home.join(".foreign")));
    assert_eq!(snapshot(&e.repo), repo_before);
    let st = fs::read_to_string(e.home.join(".local/state/dots/state.toml")).unwrap();
    assert!(!st.contains("conf"), "{st}");

    // switching back is seamless: identical copies heal into links again
    let out = e.ok(&["link"]);
    assert!(out.contains("Linked 2 files (2 healed)"), "{out}");
    assert!(is_link(&conf));
}

// ------------------------------------------------------------------ V25

#[test]
fn v25_remove_is_the_inverse_of_add() {
    use std::os::unix::fs::PermissionsExt;
    let e = Env::standard();
    let tool = e.home.join(".config/app/bin/tool");
    put(&tool, "#!/bin/sh");
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o755)).unwrap();
    put(&e.home.join(".config/app/conf"), "c");
    e.ok(&["link"]);
    let before = snapshot(&e.home.join(".config/app"));
    e.ok(&["add", ".config/app", "--to", "base"]);

    let linked = snapshot(&e.root);
    let out = e.ok(&["remove", ".config/app", "--dry-run"]);
    assert!(out.contains("would move 2 files"), "{out}");
    assert_eq!(snapshot(&e.root), linked);

    let out = e.ok(&["remove", ".config/app"]);
    assert!(
        out.contains("Moved ~/.config/app out of configs/base (2 files)"),
        "{out}"
    );
    assert_eq!(snapshot(&e.home.join(".config/app")), before);
    assert_eq!(
        fs::metadata(&tool).unwrap().permissions().mode() & 0o777,
        0o755
    );
    // emptied folders go, the configs folder stays (and survives in git)
    assert!(!e.repo.join("configs/base/.config").exists());
    assert!(e.repo.join("configs/base/.gitkeep").is_file());
    let st = fs::read_to_string(e.home.join(".local/state/dots/state.toml")).unwrap();
    assert!(!st.contains("app"), "{st}");
    e.ok(&["link"]);
    assert_eq!(snapshot(&e.home.join(".config/app")), before);
}

#[test]
fn v25_remove_delete_needs_committed_files() {
    let e = Env::standard();
    let conf = e.repo.join("configs/base/.config/app/conf");
    put(&conf, "c");
    put(&e.repo.join("configs/base/.zshrc"), "z");
    e.ok(&["link"]);
    let rm = ["rm", "~/.config/app", "--delete"];
    assert!(e.fail(&rm).contains("uncommitted changes"), "no git");
    e.git(&e.repo, &["init", "-b", "main"]);
    e.ok(&["-y"]);
    put(&conf, "edited");
    let before = snapshot(&e.home.join(".config"));
    let out = e.fail(&rm);
    assert!(out.contains("uncommitted changes"), "{out}");
    assert_eq!(snapshot(&e.home.join(".config")), before);
    assert_eq!(fs::read_to_string(&conf).unwrap(), "edited");
    e.ok(&["-y"]);

    let before = snapshot(&e.root);
    let out = e.ok(&["rm", "~/.config/app", "--delete", "--dry"]);
    assert!(out.contains("would delete 1 file"), "{out}");
    assert_eq!(snapshot(&e.root), before);
    let out = e.ok(&rm);
    assert!(out.contains("Deleted"), "{out}");
    assert!(!e.home.join(".config/app").exists());
    assert!(!e.repo.join("configs/base/.config").exists());
    assert!(is_link(&e.home.join(".zshrc")));
    assert!(!e.home.join(".local/state/dots/backups").exists());

    // the documented way back
    e.git(&e.repo, &["restore", "configs/base/.config/app"]);
    e.ok(&["link"]);
    assert_eq!(
        fs::read_to_string(e.home.join(".config/app/conf")).unwrap(),
        "edited"
    );
}

#[test]
fn v25_remove_handles_repo_files_that_link_to_each_other() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/app/a"), "a");
    symlink("a", e.repo.join("configs/base/.config/app/b")).unwrap();
    e.ok(&["link"]);
    e.ok(&["remove", ".config/app"]);
    for f in ["a", "b"] {
        let p = e.home.join(".config/app").join(f);
        assert!(!is_link(&p) && fs::read_to_string(&p).unwrap() == "a");
    }
}

#[test]
fn v25_remove_never_leaves_a_repo_link_to_a_removed_file() {
    let e = Env::standard();
    let app = e.repo.join("configs/base/.config/app");
    put(&app.join("a"), "a");
    symlink("a", app.join("b")).unwrap();
    symlink("b", app.join("c")).unwrap();
    symlink("loop", app.join("loop")).unwrap();
    // in configs this machine does not use
    symlink(
        "../base/.config/app/a",
        e.repo.join("configs/nomatch/.other"),
    )
    .unwrap();
    e.ok(&["link"]);
    let before = snapshot(&e.root);
    for args in [
        &["remove", ".config/app/b"][..],
        &["rm", ".config/app/b", "--dry"],
    ] {
        let out = e.fail(args);
        assert!(
            out.contains("app/c links to repo/configs/base/.config/app/b"),
            "{out}"
        );
        assert!(!out.contains("loop") && !out.contains(".other"), "{out}");
    }
    let out = e.fail(&["remove", ".config/app/a"]);
    assert!(
        out.contains("repo/configs/nomatch/.other links to"),
        "{out}"
    );
    assert_eq!(snapshot(&e.root), before);

    fs::remove_file(e.repo.join("configs/nomatch/.other")).unwrap();
    for f in ["c", "b", "a"] {
        let p = format!(".config/app/{f}");
        e.ok(&["remove", &p]);
        assert_eq!(fs::read_to_string(e.home.join(p)).unwrap(), "a");
    }
}

#[test]
fn v25_remove_folder_shared_by_several_configs() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/fish/a.fish"), "a");
    put(&e.repo.join("configs/extended/.config/fish/b.fish"), "b");
    e.ok(&["link"]);
    let before = snapshot(&e.root);
    let out = e.fail(&["remove", ".config/fish"]);
    assert!(
        out.contains("base (1 file), extended (1 file)") && out.contains("--from"),
        "{out}"
    );
    let out = e.ok(&["remove", ".config/fish", "--dry"]);
    assert!(out.contains("b.fish (extended)"), "{out}");
    e.fail(&["remove", ".config/fish", "--from", "nope"]);
    assert_eq!(snapshot(&e.root), before);

    e.ok(&["remove", ".config/fish", "--from", "extended"]);
    assert!(!is_link(&e.home.join(".config/fish/b.fish")));
    assert!(is_link(&e.home.join(".config/fish/a.fish")));
    let out = e.fail(&["remove", ".config/fish", "--from", "extended"]);
    assert!(out.contains("no files from configs extended"), "{out}");
}

#[test]
fn v25_remove_refusals_change_nothing() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.config/app/a"), "a");
    put(&e.repo.join("configs/base/.config/app/b"), "b");
    e.ok(&["link"]);
    // an app replaced one link with its own version
    fs::remove_file(e.home.join(".config/app/b")).unwrap();
    put(&e.home.join(".config/app/b"), "mine");
    symlink("/etc/hosts", e.home.join(".foreign")).unwrap();
    put(&e.home.join(".plain"), "p");
    let before = snapshot(&e.root);
    for args in [
        &["remove", ".config/app"][..],
        &["remove", ".config/app", "--delete"],
    ] {
        let out = e.fail(args);
        assert!(
            out.contains("~/.config/app/b is not linked") && out.contains("dots link"),
            "{out}"
        );
    }
    for p in [".foreign", ".plain", ".missing"] {
        let out = e.fail(&["remove", p, "--delete"]);
        assert!(out.contains("not managed by dots"), "{out}");
    }
    e.fail(&["remove", "/etc/hosts"]);
    e.fail(&["remove", "~"]);
    let out = e.fail(&["remove", ".files/configs/base/.config/app/a"]);
    assert!(out.contains("inside the repo"), "{out}");
    assert_eq!(snapshot(&e.root), before);
}

#[test]
fn v25_other_machines_drop_the_links_of_removed_files() {
    let a = Env::standard();
    put(&a.repo.join("configs/base/.zshrc"), "z");
    put(&a.repo.join("configs/extended/.config/app/conf"), "c");
    let bare = a.root.join("remote.git");
    let url = bare.to_str().unwrap();
    a.git(&a.root, &["init", "--bare", "-b", "main", url]);
    a.git(&a.repo, &["init", "-b", "main"]);
    a.git(&a.repo, &["remote", "add", "origin", url]);
    a.ok(&["-y"]);
    let b = Env::new();
    b.ok(&["init", url, "--profile", "full", "--no-install"]);
    assert!(is_link(&b.home.join(".config/app/conf")));

    // the last committed file of `extended`: its folder must survive the pull (V24)
    put(&a.repo.join(".git/info/exclude"), ".secret\n");
    put(&a.repo.join("configs/extended/.secret"), "s");
    a.ok(&["remove", ".config/app"]);
    a.ok(&["-y"]);
    let out = b.ok(&[]);
    assert!(out.contains("1 removed"), "{out}");
    assert!(fs::symlink_metadata(b.home.join(".config/app")).is_err());
    assert!(is_link(&b.home.join(".zshrc")));
    assert!(b.ok(&[]).contains("Up to date"));
    assert_eq!(
        fs::read_to_string(a.home.join(".config/app/conf")).unwrap(),
        "c"
    );
}

#[test]
fn add_config_keeps_machine_local_files_out_of_the_repo() {
    let e = Env::with_repo("[profiles.full]\nconfigs = [\"base\"]\n", &["base"]);
    put(&e.home.join(".config/fish/config.fish"), "source local");
    put(&e.home.join(".config/fish/local.fish"), "set -gx WORK 1");
    put(&e.home.join(".local/bin/tool"), "#!/bin/sh");
    let out = e.ok(&["add", ".config/fish", "--to", "base"]);
    assert!(out.contains("kept out: ~/.config/fish/local.fish"), "{out}");
    assert!(is_link(&e.home.join(".config/fish/config.fish")));
    let local = e.home.join(".config/fish/local.fish");
    assert!(!is_link(&local) && fs::read_to_string(&local).unwrap() == "set -gx WORK 1");
    assert!(!e.repo.join("configs/base/.config/fish/local.fish").exists());

    put(&e.home.join(".gitconfig.local"), "[user]");
    let out = e.fail(&["add", ".gitconfig.local", "--to", "base"]);
    assert!(
        out.contains("machine-local") && out.contains("--force"),
        "{out}"
    );
    e.ok(&["add", ".gitconfig.local", "--to", "base", "--force"]);

    // `.local` as a folder name is not machine-local
    e.ok(&["add", ".local/bin/tool", "--to", "base"]);
    assert!(is_link(&e.home.join(".local/bin/tool")));
}

#[test]
fn new_creates_and_lists_in_profile() {
    let e = Env::with_repo(
        "# keep me\n[profiles.full]\nconfigs = [\"base\"]\n",
        &["base"],
    );
    let out = e.ok(&["new", "configs", "work", "--profile", "full"]);
    assert!(out.contains("next: dots add <path> --to work"), "{out}");
    assert!(e.repo.join("configs/work/.gitkeep").is_file());
    let m = e.manifest();
    assert!(
        m.starts_with("# keep me\n") && m.contains("configs = [\"base\", \"work\"]"),
        "{m}"
    );
    put(&e.home.join(".workrc"), "w");
    e.ok(&["add", ".workrc", "--to", "work"]);
    assert!(is_link(&e.home.join(".workrc")));

    // without --profile: only created, dots.toml untouched, a hint
    let m = e.manifest();
    let out = e.ok(&["new", "configs", "extra"]);
    assert!(out.contains("--profile <profile>"), "{out}");
    assert!(e.repo.join("configs/extra").is_dir() && e.manifest() == m);

    // an install: table plus profile entry; works for the same name as configs
    e.ok(&["new", "packages", "work", "--profile", "full"]);
    let m = e.manifest();
    assert!(
        m.contains("[packages.work]") && m.contains("packages = [\"work\"]"),
        "{m}"
    );

    let before = snapshot(&e.root);
    let out = e.fail(&["new", "configs", "work", "--profile", "full"]);
    assert!(
        out.contains("Nothing to do: configs/work/ exists and profile full lists it"),
        "{out}"
    );
    let out = e.fail(&["new", "configs", "work"]);
    assert!(
        out.contains("Nothing to do: configs/work/ already exists"),
        "{out}"
    );
    let out = e.fail(&["new", "configs", "x", "--profile", "nope"]);
    assert!(out.contains("Unknown profile `nope`"), "{out}");
    assert_eq!(snapshot(&e.root), before);
}

#[test]
fn new_creates_what_a_profile_already_lists() {
    let e = Env::with_repo("[profiles.full]\nconfigs = [\"base\"]\n", &["base"]);
    put(
        &e.repo.join("dots.toml"),
        "[profiles.full]\nconfigs = [\"base\", \"work\"]\npackages = [\"fonts\", \"tools\"]\nsetup = [\"shell\"]\n",
    );
    let out = e.fail(&["status"]);
    assert!(
        out.contains("create it with `dots new packages fonts`"),
        "{out}"
    );
    // two tables missing: each can be created, and profiles edited, meanwhile
    for (args, want) in [
        (
            &["new", "packages", "fonts"][..],
            "Created [packages.fonts] (in profile full)",
        ),
        (
            &["new", "configs", "work", "--profile", "full"][..],
            "Created configs/work/ (in profile full)",
        ),
        (
            &["new", "setup", "shell", "--profile", "full"][..],
            "Created setup/shell.sh (in profile full)",
        ),
        (
            &["new", "packages", "tools"][..],
            "Created [packages.tools] (in profile full)",
        ),
    ] {
        let out = e.ok(args);
        assert!(out.contains(want), "{args:?}: {out}");
    }
    assert!(e.manifest().matches("\"work\"").count() == 1, "listed once");
    let out = e.ok(&["status"]);
    assert!(!out.contains("has no"), "{out}");

    // a folder where a script belongs is refused, nothing edited
    fs::create_dir_all(e.repo.join("setup/dir.sh")).unwrap();
    let m = e.manifest();
    let out = e.fail(&["new", "setup", "dir", "--profile", "full"]);
    assert!(out.contains("exists and is not a file"), "{out}");
    assert_eq!(e.manifest(), m);

    // an otherwise invalid dots.toml is still rejected before any write
    put(&e.repo.join("dots.toml"), &format!("ignore = [\"[\"]\n{m}"));
    let before = snapshot(&e.root);
    e.fail(&["new", "setup", "loose"]);
    assert_eq!(snapshot(&e.root), before);
}

#[test]
fn init_explains_flat_repos() {
    let e = Env::new();
    put(&e.repo.join(".zshrc"), "z");
    put(&e.repo.join(".config/fish/config.fish"), "f");
    let out = e.fail(&["init"]);
    assert!(
        out.contains("No config folders") && out.contains("git -C"),
        "{out}"
    );
    assert!(!e.repo.join("dots.toml").exists() && !e.config_path().exists());
}

// ------------------------------------------------------------------ init + sync

#[test]
fn greenfield_init_then_sync_commits() {
    let e = Env::new();
    e.ok(&["init"]);
    assert!(e.repo.join(".git").is_dir() && e.repo.join("configs/base").is_dir());
    assert!(
        fs::read_to_string(e.config_path())
            .unwrap()
            .contains("profiles = [\"base\"]")
    );
    assert!(e.repo.join("README.md").exists());
    let out = e.ok(&["-m", "first"]);
    assert!(out.contains("Not committing 3 files"), "{out}");
    assert_eq!(e.last_commit(), "");
    let out = e.ok(&["-y", "-m", "first"]);
    assert!(out.contains("Committed 3 files"), "{out}");
    assert_eq!(e.last_commit(), "first");
    assert!(!e.home.join(".gitkeep").exists());
}

#[test]
fn sync_pushes_and_second_machine_clones() {
    let a = Env::standard();
    put(&a.repo.join("configs/base/.zshrc"), "z");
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
    assert!(
        out.contains("Committed") && out.contains("Pushed to origin/main"),
        "{out}"
    );
    assert!(
        a.last_commit().starts_with("update: "),
        "{}",
        a.last_commit()
    );
    assert!(is_link(&a.home.join(".zshrc")));

    // non-interactive without -y: links, but neither commits nor pushes
    put(&a.repo.join("configs/base/.vimrc"), "v");
    let head = a.last_commit();
    let out = a.ok(&["-m", "vimrc"]);
    assert!(out.contains("Not committing 1 file"), "{out}");
    assert!(is_link(&a.home.join(".vimrc")));
    assert_eq!(a.last_commit(), head);

    // clean tree with a local commit: only the push is left
    a.git(&a.repo, &["add", "-A"]);
    a.git(&a.repo, &["commit", "-qm", "by hand"]);
    let out = a.ok(&[]);
    assert!(out.contains("Not pushing 1 commit"), "{out}");
    let out = a.ok(&["-y"]);
    assert!(
        out.contains("Pushed") && !out.contains("Committed"),
        "{out}"
    );

    // a pushes again; after a fetch, b's status says it is behind
    let b = Env::new();
    b.ok(&[
        "init",
        bare.to_str().unwrap(),
        "--profile",
        "full",
        "--no-install",
    ]);
    assert_eq!(fs::read_to_string(b.home.join(".vimrc")).unwrap(), "v");
    assert!(is_link(&b.home.join(".zshrc")));
    put(&a.repo.join("configs/base/.extra"), "x");
    a.ok(&["-y"]);
    b.git(&b.repo, &["fetch", "-q"]);
    let out = b.ok(&["status"]);
    assert!(out.contains("main, 1 behind"), "{out}");
    let out = b.ok(&[]);
    assert!(out.contains("Pulled 1 commit"), "{out}");
}

#[test]
fn v23_init_only_moves_folders_that_mirror_home() {
    // a code repo (e.g. the wrong URL): refused, nothing moved or written
    let e = Env::new();
    put(&e.repo.join("src/main.rs"), "fn main() {}");
    put(&e.repo.join("tests/cli.rs"), "");
    put(&e.repo.join("Cargo.toml"), "");
    let before = snapshot(&e.root);
    let out = e.fail(&["init"]);
    assert!(out.contains("src, tests have no dotfiles inside"), "{out}");
    assert_eq!(snapshot(&e.root), before, "nothing changed");

    // the same repo cloned by `dots init <url>`: the clone is removed again
    let code = e.root.join("code");
    fs::rename(&e.repo, &code).unwrap();
    e.git(&code, &["init", "-q", "-b", "main"]);
    e.git(&code, &["add", "-A"]);
    e.git(&code, &["commit", "-qm", "code"]);
    let out = e.fail(&["init", code.to_str().unwrap()]);
    assert!(
        out.contains("doesn't look like a dotfiles repo: src, tests have no dotfiles inside")
            && out.contains("Removed the clone again"),
        "{out}"
    );
    assert!(!e.repo.exists() && !e.config_path().exists());

    // an empty ~/.files that was there before stays, empty, with its permissions
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir(&e.repo).unwrap();
    fs::set_permissions(&e.repo, fs::Permissions::from_mode(0o700)).unwrap();
    e.fail(&["init", code.to_str().unwrap()]);
    assert!(e.repo.is_dir() && fs::read_dir(&e.repo).unwrap().next().is_none());
    let mode = fs::metadata(&e.repo).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn init_infers_manifest_for_existing_dir() {
    let e = Env::new();
    for d in ["base", "mac", "linux-arch", "scripts"] {
        put(&e.repo.join(d).join(format!(".{d}rc")), d);
    }
    put(&e.repo.join("bin/tool"), "#!/bin/sh");
    e.git(&e.repo, &["init", "-q", "-b", "main"]);
    e.git(&e.repo, &["add", "-A"]);
    e.git(&e.repo, &["commit", "-qm", "stow layout"]);
    let out = e.ok(&["init"]);
    assert!(
        out.contains("Moved base, linux-arch, mac into configs/"),
        "{out}"
    );
    assert!(!e.config_path().exists());
    assert!(e.repo.join("configs/mac/.macrc").is_file() && !e.repo.join("mac").exists());
    assert!(e.repo.join("scripts").is_dir(), "tooling folders stay");
    assert!(
        e.repo.join("bin/tool").is_file()
            && out.contains("left in place, not config folders: bin has no dotfiles inside"),
        "{out}"
    );
    let st = Command::new("git")
        .args(["-C", e.repo.to_str().unwrap(), "status", "--porcelain"])
        .output()
        .unwrap();
    let st = String::from_utf8_lossy(&st.stdout);
    assert!(
        st.contains("R  base/.baserc -> configs/base/.baserc"),
        "{st}"
    );
    let m = e.manifest();
    assert!(
        m.contains("[profiles.linux-arch]") && m.contains("has_cmd = \"pacman\""),
        "{m}"
    );
    assert!(!m.contains("scripts"));
    e.ok(&["init", "--no-install"]);
    assert!(e.config_path().exists());
}

#[test]
fn init_conflict_hint_is_actionable() {
    let e = Env::new();
    put(&e.repo.join("dots.toml"), UNSCRIPTED);
    put(&e.repo.join("configs/base/.gitconfig"), "repo\n");
    put(&e.home.join(".gitconfig"), "from gh auth login\n");
    let out = e.fail(&["init", "--no-install"]);
    assert!(
        out.contains("No profiles selected") && out.contains("available: full"),
        "{out}"
    );
    assert!(!e.config_path().exists());
    let out = e.fail(&["init", "--no-install", "--profile", "full"]);
    assert!(
        out.contains("--on-conflict") && out.contains("dots link"),
        "{out}"
    );
    assert!(e.config_path().exists());

    let e = Env::new();
    put(&e.repo.join("dots.toml"), UNSCRIPTED);
    put(&e.repo.join("configs/base/.gitconfig"), "repo\n");
    put(&e.home.join(".gitconfig"), "from gh auth login\n");
    e.ok(&[
        "init",
        "--no-install",
        "--profile",
        "full",
        "--on-conflict",
        "restore",
    ]);
    assert!(is_link(&e.home.join(".gitconfig")));
    let b = fs::read_dir(e.home.join(".local/state/dots/backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert_eq!(
        fs::read_to_string(b.join(".gitconfig")).unwrap(),
        "from gh auth login\n"
    );
}

// ------------------------------------------------------------------ I.cli

#[test]
fn global_dir_flag_works_with_subcommands() {
    let e = Env::standard();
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
    assert!(out.contains("belong to `dots`"), "{out}");
    e.fail(&["sync"]);
    e.fail(&["--install"]);
}

#[test]
fn closed_stdout_drops_output_but_finishes_the_work() {
    let e = Env::standard();
    put(&e.repo.join("configs/base/.zshrc"), "z");
    for args in [&["link"][..], &["status"][..], &["check"][..]] {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let o = e.cmd(args).stdout(writer).output().unwrap();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            o.status.success() && !err.contains("panicked"),
            "{args:?}: {err}"
        );
    }
    assert!(e.home.join(".zshrc").is_symlink());
    assert!(e.ok(&["status"]).contains("1 ok"));
}
