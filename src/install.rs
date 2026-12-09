//! Packages and setup scripts of the selected modules/installs (V10, V16). Dry = print only (V1).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::manifest::{Manifest, SETUP_DIR, Selection};
use crate::util::{self, Os};

/// Deduplicated (first occurrence wins, profile order kept) install plan.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub brew: Vec<String>,
    pub cask: Vec<String>,
    pub pacman: Vec<String>,
    pub apt: Vec<String>,
    pub mise: Vec<String>,
    /// `setup/<name>.sh` of selected units that have one.
    pub scripts: Vec<PathBuf>,
}

fn push_unique(dst: &mut Vec<String>, item: &str) {
    if !dst.iter().any(|x| x == item) {
        dst.push(item.to_string());
    }
}

impl Plan {
    pub fn collect(m: &Manifest, sel: &Selection, repo: &Path) -> Plan {
        let mut p = Plan::default();
        for unit in sel.units() {
            if let Some(pk) = m.packages(unit) {
                for b in &pk.brew {
                    match b.strip_prefix("cask:") {
                        Some(c) => push_unique(&mut p.cask, c),
                        None => push_unique(&mut p.brew, b),
                    }
                }
                pk.pacman.iter().for_each(|x| push_unique(&mut p.pacman, x));
                pk.apt.iter().for_each(|x| push_unique(&mut p.apt, x));
                pk.mise.iter().for_each(|x| push_unique(&mut p.mise, x));
            }
            let script = repo.join(SETUP_DIR).join(format!("{unit}.sh"));
            if script.is_file() {
                p.scripts.push(script);
            }
        }
        p
    }

    pub fn is_empty(&self) -> bool {
        *self == Plan::default()
    }
}

/// `setup/*.sh` files whose name is neither a module nor an install, so they
/// never run (usually a typo in the file name).
pub fn orphan_scripts(m: &Manifest, repo: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(repo.join(SETUP_DIR))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.strip_suffix(".sh").is_some_and(|u| !m.is_unit(u)))
        .map(|n| format!("{SETUP_DIR}/{n}"))
        .collect();
    v.sort();
    v
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Step {
    pub prog: PathBuf,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

impl Step {
    fn new(prog: impl Into<PathBuf>, args: &[&str]) -> Step {
        Step {
            prog: prog.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            ..Step::default()
        }
    }

    fn with(&self, extra: &[String]) -> Step {
        let mut s = self.clone();
        s.args.extend(extra.iter().cloned());
        s
    }

    pub fn display(&self) -> String {
        let prog = self.prog.file_name().unwrap_or(self.prog.as_os_str());
        let mut s = prog.to_string_lossy().into_owned();
        for a in &self.args {
            s.push(' ');
            if a.contains(char::is_whitespace) {
                s.push_str(&format!("{a:?}"));
            } else {
                s.push_str(a);
            }
        }
        s
    }
}

/// Executes steps; injectable so tests never touch real package managers.
pub trait Runner {
    /// Exit code (`-1` if killed by a signal).
    fn run(&mut self, step: &Step) -> Result<i32>;
}

pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&mut self, step: &Step) -> Result<i32> {
        let mut cmd = Command::new(&step.prog);
        cmd.args(&step.args).envs(step.env.iter().cloned());
        if let Some(cwd) = &step.cwd {
            cmd.current_dir(cwd);
        }
        if step.stdin.is_some() {
            cmd.stdin(Stdio::piped());
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}", step.prog.display()))?;
        if let Some(input) = &step.stdin {
            let mut stdin = child.stdin.take().context("no stdin")?;
            stdin.write_all(input.as_bytes())?;
        }
        Ok(child.wait()?.code().unwrap_or(-1))
    }
}

/// Machine facts for resolving steps (injectable for tests).
pub struct Env<'a> {
    pub os: Os,
    pub find: &'a dyn Fn(&str) -> Option<PathBuf>,
    pub is_root: bool,
}

impl Env<'_> {
    pub fn real() -> Env<'static> {
        Env {
            os: Os::current(),
            find: &util::find_cmd,
            is_root: is_root(),
        }
    }

    fn privileged(&self, prog: PathBuf, args: &[&str]) -> Step {
        match (self.is_root, (self.find)("sudo")) {
            (false, Some(sudo)) => {
                let mut s = Step::new(sudo, args);
                s.args.insert(0, prog.display().to_string());
                s
            }
            _ => Step::new(prog, args),
        }
    }
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false)
}

pub fn brewfile(brew: &[String], cask: &[String]) -> String {
    let mut s = String::new();
    for b in brew {
        s.push_str(&format!("brew {b:?}\n"));
    }
    for c in cask {
        s.push_str(&format!("cask {c:?}\n"));
    }
    s
}

/// Sources a setup script and applies the V16 protocol. Exit codes:
/// 0 applied, 10 already ok, 11 apply failed, 12 check fails after apply,
/// 13 script failed to load, 14 no `apply` function.
const SETUP_DRIVER: &str = r#". "$1" || exit 13
set +e
declare -F apply >/dev/null || exit 14
has_check=0
declare -F check >/dev/null && has_check=1
if [ "$has_check" = 1 ]; then
  (set -eo pipefail; check)
  [ $? = 0 ] && exit 10
fi
(set -eo pipefail; apply)
[ $? = 0 ] || exit 11
if [ "$has_check" = 1 ]; then
  (set -eo pipefail; check)
  [ $? = 0 ] || exit 12
fi
exit 0"#;

/// Starting point for `dots add setup <name>`; follows the same protocol.
pub const SETUP_TEMPLATE: &str = r#"#!/usr/bin/env bash
# Run by `dots install`. Optional check(): exit 0 when already set up (apply is
# then skipped); after apply, check must pass.

apply() {
  :
}

# check() {
#   true
# }
"#;

fn setup_step(script: &Path, repo: &Path, os: Os) -> Step {
    let mut s = Step::new(
        "bash",
        &[
            "-c",
            SETUP_DRIVER,
            "dots-setup",
            &script.display().to_string(),
        ],
    );
    s.cwd = Some(repo.to_path_buf());
    s.env = vec![
        ("DOTS_REPO".into(), repo.display().to_string()),
        ("DOTS_OS".into(), os.name().into()),
    ];
    s
}

fn setup_outcome(code: i32) -> std::result::Result<&'static str, String> {
    match code {
        0 => Ok("applied"),
        10 => Ok("ok (already set up)"),
        11 => Err("apply failed".into()),
        12 => Err("check still fails after apply".into()),
        13 => Err("script failed to load".into()),
        14 => Err("no apply() function".into()),
        c => Err(format!("exited with {c}")),
    }
}

struct Exec<'a> {
    runner: &'a mut dyn Runner,
    out: &'a mut dyn Write,
    dry: bool,
    failed: Vec<String>,
}

impl Exec<'_> {
    fn heading(&mut self, s: &str) -> Result<()> {
        writeln!(self.out, "{} {s}", util::cyan("==>"))?;
        Ok(self.out.flush()?)
    }

    fn note(&mut self, s: &str) -> Result<()> {
        Ok(writeln!(self.out, "{} {s}", util::yellow("note:"))?)
    }

    /// Run one step; in dry mode only print it. Returns success.
    fn step(&mut self, s: &Step) -> Result<bool> {
        if self.dry {
            writeln!(self.out, "  {} {}", util::dim("would run:"), s.display())?;
            if let Some(input) = &s.stdin {
                for l in input.lines() {
                    writeln!(self.out, "      {l}")?;
                }
            }
            return Ok(true);
        }
        match self.runner.run(s) {
            Ok(0) => Ok(true),
            Ok(c) => {
                writeln!(
                    self.out,
                    "{} {} (exit {c})",
                    util::red("failed:"),
                    s.display()
                )?;
                Ok(false)
            }
            Err(e) => {
                writeln!(self.out, "{} {}: {e:#}", util::red("failed:"), s.display())?;
                Ok(false)
            }
        }
    }

    /// All packages in one call; on failure retry one by one (V10).
    fn batch(&mut self, label: &str, base: Step, pkgs: &[String]) -> Result<()> {
        if pkgs.is_empty() {
            return Ok(());
        }
        self.heading(&format!("{label} ({})", pkgs.len()))?;
        if self.step(&base.with(pkgs))? {
            return Ok(());
        }
        if pkgs.len() > 1 {
            self.note(&format!("{label} batch failed; retrying one by one"))?;
            for p in pkgs {
                if !self.step(&base.with(std::slice::from_ref(p)))? {
                    self.failed.push(format!("{label} {p}"));
                }
            }
        } else {
            self.failed.push(format!("{label} {}", pkgs[0]));
        }
        Ok(())
    }
}

/// Run (or with `dry`, print) packages, then setup scripts. Failures never
/// stop later steps; an error summarising them is returned at the end.
pub fn run(
    plan: &Plan,
    env: &Env,
    repo: &Path,
    dry: bool,
    runner: &mut dyn Runner,
    out: &mut dyn Write,
) -> Result<()> {
    if plan.is_empty() {
        writeln!(out, "nothing to install")?;
        return Ok(());
    }
    let mut x = Exec {
        runner,
        out,
        dry,
        failed: Vec::new(),
    };

    let casks: &[String] = if env.os == Os::Mac {
        &plan.cask
    } else {
        if !plan.cask.is_empty() {
            x.note(&format!(
                "skipping {} cask(s): casks are macOS-only",
                plan.cask.len()
            ))?;
        }
        &[]
    };
    if !plan.brew.is_empty() || !casks.is_empty() {
        match (env.find)("brew") {
            Some(brew) => {
                x.heading(&format!(
                    "brew ({} formulae, {} casks)",
                    plan.brew.len(),
                    casks.len()
                ))?;
                let mut s = Step::new(brew, &["bundle", "--file=-"]);
                s.stdin = Some(brewfile(&plan.brew, casks));
                if !x.step(&s)? {
                    x.failed.push("brew bundle".into());
                }
            }
            None => x.note("skipping brew packages: `brew` not found")?,
        }
    }

    if !plan.pacman.is_empty() {
        match (env.find)("pacman") {
            Some(p) => {
                let base = env.privileged(p, &["-S", "--noconfirm", "--needed"]);
                x.batch("pacman", base, &plan.pacman)?;
            }
            None => x.note("skipping pacman packages: `pacman` not found")?,
        }
    }

    if !plan.apt.is_empty() {
        match (env.find)("apt-get") {
            Some(p) => {
                let noninteractive = ("DEBIAN_FRONTEND".to_string(), "noninteractive".to_string());
                let mut update = env.privileged(p.clone(), &["update"]);
                update.env.push(noninteractive.clone());
                x.heading("apt-get update")?;
                if !x.step(&update)? {
                    x.note("apt-get update failed; installing from possibly stale lists")?;
                }
                let mut base = env.privileged(p, &["install", "-y"]);
                base.env.push(noninteractive);
                x.batch("apt", base, &plan.apt)?;
            }
            None => x.note("skipping apt packages: `apt-get` not found")?,
        }
    }

    if !plan.mise.is_empty() {
        match (env.find)("mise") {
            Some(m) => {
                let base = Step::new(m, &["use", "--global", "--yes"]);
                x.batch("mise", base, &plan.mise)?;
            }
            None => x.note(
                "skipping mise tools: `mise` not found (install: curl https://mise.run | sh)",
            )?,
        }
    }

    for script in &plan.scripts {
        let name = script
            .strip_prefix(repo)
            .unwrap_or(script)
            .display()
            .to_string();
        x.heading(&name)?;
        if dry {
            writeln!(x.out, "  {} check → apply → check", util::dim("would run:"))?;
            continue;
        }
        let code = match x.runner.run(&setup_step(script, repo, env.os)) {
            Ok(c) => c,
            Err(e) => {
                writeln!(x.out, "{} {name}: {e:#}", util::red("failed:"))?;
                x.failed.push(name);
                continue;
            }
        };
        match setup_outcome(code) {
            Ok(msg) => writeln!(x.out, "  {}", util::green(msg))?,
            Err(msg) => {
                writeln!(x.out, "  {} {msg}", util::red("failed:"))?;
                x.failed.push(name);
            }
        }
    }

    if !x.failed.is_empty() {
        bail!(
            "{} install step(s) failed: {}",
            x.failed.len(),
            x.failed.join(", ")
        );
    }
    Ok(())
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    const M: &str = r#"
[profiles.p]
modules = ["a", "b"]
installs = ["i"]
[modules.a]
brew = ["git", "fish", "cask:ghostty"]
pacman = ["git"]
apt = ["fish"]
mise = ["fzf"]
[modules.b]
brew = ["fish", "bat", "cask:ghostty", "cask:zed"]
pacman = ["git", "bat"]
[installs.i]
pacman = ["ghostty"]
"#;

    fn plan_in(repo: &Path) -> Plan {
        let m = Manifest::parse(M).unwrap();
        let sel = m.select(&["p".into()]).unwrap();
        Plan::collect(&m, &sel, repo)
    }

    /// Records steps; exit code per step by matching a substring of `display()`.
    #[derive(Default)]
    struct Fake {
        ran: Vec<Step>,
        codes: HashMap<String, i32>,
    }

    impl Runner for Fake {
        fn run(&mut self, step: &Step) -> Result<i32> {
            self.ran.push(step.clone());
            let d = step.display();
            let script = step.args.last().cloned().unwrap_or_default();
            Ok(self
                .codes
                .iter()
                .find(|(k, _)| *k == &d || script.ends_with(k.as_str()))
                .map(|(_, c)| *c)
                .unwrap_or(0))
        }
    }

    fn find_all(c: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/usr/bin/{c}")))
    }

    fn run_with(env: &Env, plan: &Plan, fake: &mut Fake, dry: bool) -> (Result<()>, String) {
        let mut out = Vec::new();
        let r = run(plan, env, Path::new("/r"), dry, fake, &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn v10_dedup_keeps_profile_order_and_splits_casks() {
        let p = plan_in(Path::new("/nonexistent"));
        assert_eq!(p.brew, vec!["git", "fish", "bat"]);
        assert_eq!(p.cask, vec!["ghostty", "zed"]);
        assert_eq!(p.pacman, vec!["git", "bat", "ghostty"]);
        assert_eq!(p.mise, vec!["fzf"]);
        assert!(p.scripts.is_empty());
    }

    #[test]
    fn v10_brewfile_on_mac_and_missing_managers_are_notes() {
        let p = plan_in(Path::new("/r"));
        let env = Env {
            os: Os::Mac,
            find: &|c: &str| (c == "brew").then(|| PathBuf::from("/opt/homebrew/bin/brew")),
            is_root: false,
        };
        let mut f = Fake::default();
        let (r, out) = run_with(&env, &p, &mut f, false);
        r.unwrap();
        assert_eq!(f.ran.len(), 1);
        assert_eq!(f.ran[0].args, vec!["bundle", "--file=-"]);
        assert_eq!(
            f.ran[0].stdin.as_deref(),
            Some("brew \"git\"\nbrew \"fish\"\nbrew \"bat\"\ncask \"ghostty\"\ncask \"zed\"\n")
        );
        for m in ["pacman", "apt", "mise"] {
            assert!(out.contains(&format!("skipping {m}")), "{out}");
        }
    }

    #[test]
    fn v10_linux_sudo_apt_update_and_per_package_retry() {
        let p = plan_in(Path::new("/r"));
        let env = Env {
            os: Os::Linux,
            find: &find_all,
            is_root: false,
        };
        let mut f = Fake::default();
        f.codes.insert(
            "sudo /usr/bin/pacman -S --noconfirm --needed git bat ghostty".into(),
            1,
        );
        f.codes
            .insert("sudo /usr/bin/pacman -S --noconfirm --needed bat".into(), 1);
        let (r, out) = run_with(&env, &p, &mut f, false);
        let e = r.unwrap_err().to_string();
        assert!(e.contains("1 install step(s) failed: pacman bat"), "{e}");
        assert!(out.contains("skipping 2 cask(s)"), "{out}");
        let shown: Vec<String> = f.ran.iter().map(Step::display).collect();
        assert_eq!(
            shown,
            vec![
                "brew bundle --file=-",
                "sudo /usr/bin/pacman -S --noconfirm --needed git bat ghostty",
                "sudo /usr/bin/pacman -S --noconfirm --needed git",
                "sudo /usr/bin/pacman -S --noconfirm --needed bat",
                "sudo /usr/bin/pacman -S --noconfirm --needed ghostty",
                "sudo /usr/bin/apt-get update",
                "sudo /usr/bin/apt-get install -y fish",
                "mise use --global --yes fzf",
            ]
        );
        assert!(f.ran[6].env.iter().any(|(k, _)| k == "DEBIAN_FRONTEND"));
    }

    #[test]
    fn v1_dry_run_executes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("setup")).unwrap();
        std::fs::write(tmp.path().join("setup/a.sh"), "apply() { :; }").unwrap();
        let p = plan_in(tmp.path());
        assert_eq!(p.scripts.len(), 1);
        let env = Env {
            os: Os::Linux,
            find: &find_all,
            is_root: true,
        };
        let mut f = Fake::default();
        let (r, out) = run_with(&env, &p, &mut f, true);
        r.unwrap();
        assert!(f.ran.is_empty());
        assert!(
            out.contains("would run: pacman -S") && out.contains("check → apply"),
            "{out}"
        );
    }

    fn script_result(body: &str) -> (Result<()>, String, tempfile::TempDir) {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(repo.join("setup")).unwrap();
        let s = repo.join("setup/x.sh");
        std::fs::write(&s, body).unwrap();
        let plan = Plan {
            scripts: vec![s],
            ..Plan::default()
        };
        let env = Env {
            os: Os::current(),
            find: &|_: &str| None,
            is_root: false,
        };
        let mut out = Vec::new();
        let r = run(&plan, &env, &repo, false, &mut RealRunner, &mut out);
        let applied = if repo.join("applied").exists() {
            "[A]"
        } else {
            ""
        };
        (
            r,
            format!("{}{applied}", String::from_utf8(out).unwrap()),
            tmp,
        )
    }

    #[test]
    fn v16_setup_protocol() {
        // no check: apply runs, exit status decides
        let (r, out, tmp) =
            script_result("apply() { pwd > applied; test \"$DOTS_REPO\" = \"$PWD\"; }");
        r.unwrap();
        assert!(out.contains("applied") && out.contains("[A]"), "{out}");
        let repo = tmp.path().canonicalize().unwrap();
        let pwd = std::fs::read_to_string(repo.join("applied")).unwrap();
        assert_eq!(Path::new(pwd.trim()).canonicalize().unwrap(), repo);

        // check passes: apply skipped
        let (r, out, _) = script_result("check() { true; }\napply() { touch applied; }");
        r.unwrap();
        assert!(
            out.contains("ok (already set up)") && !out.contains("[A]"),
            "{out}"
        );

        // check fails, apply makes it pass
        let (r, out, _) = script_result("check() { test -e applied; }\napply() { touch applied; }");
        r.unwrap();
        assert!(out.contains("applied") && out.contains("[A]"), "{out}");

        // check still fails after apply
        let (r, out, _) = script_result("check() { false; }\napply() { touch applied; }");
        assert!(r.is_err());
        assert!(out.contains("check still fails after apply"), "{out}");

        // apply stops at the first failing command (set -e inside apply)
        let (r, out, _) = script_result("apply() {\n  false\n  touch applied\n}");
        assert!(r.is_err());
        assert!(
            out.contains("apply failed") && !out.contains("[A]"),
            "{out}"
        );

        // no apply function
        let (r, out, _) = script_result("check() { false; }");
        assert!(r.is_err());
        assert!(out.contains("no apply() function"), "{out}");
    }

    #[test]
    fn v16_failed_script_does_not_stop_others() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().canonicalize().unwrap();
        std::fs::create_dir(repo.join("setup")).unwrap();
        std::fs::write(repo.join("setup/a.sh"), "apply() { false; }").unwrap();
        std::fs::write(repo.join("setup/b.sh"), "apply() { touch b-ran; }").unwrap();
        let plan = Plan {
            scripts: vec![repo.join("setup/a.sh"), repo.join("setup/b.sh")],
            ..Plan::default()
        };
        let env = Env {
            os: Os::current(),
            find: &|_: &str| None,
            is_root: false,
        };
        let r = run(&plan, &env, &repo, false, &mut RealRunner, &mut Vec::new());
        assert!(r.unwrap_err().to_string().contains("setup/a.sh"));
        assert!(repo.join("b-ran").exists());
    }
}
