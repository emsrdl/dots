//! The selected packages, then the selected setup scripts (V10, V16). Dry = print only (V1).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::{Context, Result, bail};

use crate::manifest::{Manifest, SETUP_DIR, Selection, setup_path};
use crate::ui;
use crate::util::{self, Os};

/// Deduplicated (first occurrence wins, profile order kept) install plan.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub brew: Vec<String>,
    pub cask: Vec<String>,
    pub pacman: Vec<String>,
    pub apt: Vec<String>,
    pub mise: Vec<String>,
    /// `setup/<name>.sh` of the selected setup scripts.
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
        for pk in sel.packages.iter().filter_map(|i| m.packages.get(i)) {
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
        p.scripts = sel.setup.iter().map(|s| setup_path(repo, s)).collect();
        p
    }

    pub fn is_empty(&self) -> bool {
        *self == Plan::default()
    }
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
    /// Exit code (`-1` if killed by a signal) and, when `quiet`, the captured
    /// stdout + stderr (shown only on failure).
    fn run(&mut self, step: &Step, quiet: bool) -> Result<(i32, String)>;
}

pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&mut self, step: &Step, quiet: bool) -> Result<(i32, String)> {
        let mut cmd = Command::new(&step.prog);
        cmd.args(&step.args).envs(step.env.iter().cloned());
        if let Some(cwd) = &step.cwd {
            cmd.current_dir(cwd);
        }
        if step.stdin.is_some() {
            cmd.stdin(Stdio::piped());
        }
        if quiet {
            // sudo still prompts on the terminal (/dev/tty), not on stdout.
            cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}", step.prog.display()))?;
        if let Some(input) = &step.stdin {
            let mut stdin = child.stdin.take().context("no stdin")?;
            stdin.write_all(input.as_bytes())?;
        }
        let out = child.wait_with_output()?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Ok((out.status.code().unwrap_or(-1), text))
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

    /// `sudo` if privileged steps need it (not root, sudo installed).
    fn sudo(&self) -> Option<PathBuf> {
        if self.is_root {
            None
        } else {
            (self.find)("sudo")
        }
    }

    fn privileged(&self, prog: PathBuf, args: &[&str]) -> Step {
        match self.sudo() {
            Some(sudo) => {
                let mut s = Step::new(sudo, args);
                s.args.insert(0, prog.display().to_string());
                s
            }
            None => Step::new(prog, args),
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

fn brewfile(brew: &[String], cask: &[String]) -> String {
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

/// Starting point for `dots new setup <name>`; follows the same protocol.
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

/// Result word for a setup script exit code (see `SETUP_DRIVER`).
fn setup_outcome(code: i32) -> std::result::Result<&'static str, String> {
    match code {
        0 => Ok("applied"),
        10 => Ok("already set up"),
        11 => Err("apply failed".into()),
        12 => Err("check still fails after apply".into()),
        13 => Err("script failed to load".into()),
        14 => Err("no apply() function".into()),
        c => Err(format!("exited with {c}")),
    }
}

/// Last lines of a failed tool's output, indented under its result line.
fn tail(output: &str) -> String {
    let lines: Vec<&str> = output.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(15);
    ui::indent(&lines[start..].join("\n"))
}

/// Casks install on macOS only.
fn casks<'p>(plan: &'p Plan, env: &Env) -> &'p [String] {
    if env.os == Os::Mac { &plan.cask } else { &[] }
}

/// `26 packages, 19 casks`.
fn brew_summary(brew: &[String], casks: &[String]) -> String {
    format!(
        "{}, {}",
        ui::count(brew.len(), "package", "packages"),
        ui::count(casks.len(), "cask", "casks")
    )
}

/// `brew      ` — tool names line up in a column.
fn label(tool: &str) -> String {
    format!("{tool:<8}")
}

struct Exec<'a> {
    runner: &'a mut dyn Runner,
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    failed: Vec<String>,
}

impl Exec<'_> {
    /// A result line on stdout.
    fn line(&mut self, s: &str) -> Result<()> {
        writeln!(self.out, "{s}")?;
        Ok(self.out.flush()?)
    }

    /// A warning or failure, with optional tool output under it, on stderr.
    fn diag(&mut self, s: &str, detail: &str) -> Result<()> {
        self.out.flush()?;
        writeln!(self.err, "{s}")?;
        write!(self.err, "{detail}")?;
        Ok(self.err.flush()?)
    }

    /// Run quietly unless `-v`; on failure show the tool's output.
    fn step(&mut self, msg: &str, s: &Step) -> Result<std::result::Result<(), String>> {
        let quiet = !ui::verbose();
        let p = ui::progress(msg);
        let res = self.runner.run(s, quiet);
        drop(p);
        match res {
            Ok((0, _)) => Ok(Ok(())),
            Ok((c, output)) => Ok(Err(format!(
                "{}{}",
                ui::dim(&format!("  {} (exit {c})\n", s.display())),
                tail(&output)
            ))),
            Err(e) => Ok(Err(format!("  {e:#}\n"))),
        }
    }

    /// All packages in one call; on failure retry one by one (V10).
    fn batch(&mut self, tool: &str, base: Step, pkgs: &[String]) -> Result<()> {
        if pkgs.is_empty() {
            return Ok(());
        }
        let t = Instant::now();
        let what = ui::count(pkgs.len(), "package", "packages");
        if self
            .step(&format!("{tool}: installing {what}"), &base.with(pkgs))?
            .is_ok()
        {
            return self.line(&ui::done(&format!("{}{what}{}", label(tool), timing(t))));
        }
        let mut bad = Vec::new();
        let mut detail = String::new();
        for p in pkgs {
            let one = base.with(std::slice::from_ref(p));
            if let Err(d) = self.step(&format!("{tool}: installing {p}"), &one)? {
                bad.push(p.clone());
                detail.push_str(&d);
            }
        }
        if bad.is_empty() {
            return self.line(&ui::done(&format!("{}{what}{}", label(tool), timing(t))));
        }
        self.diag(
            &ui::warn(&format!(
                "{}{} of {} installed, failed: {}{}",
                label(tool),
                pkgs.len() - bad.len(),
                pkgs.len(),
                bad.join(", "),
                timing(t)
            )),
            &detail,
        )?;
        self.failed
            .extend(bad.iter().map(|p| format!("{tool} {p}")));
        Ok(())
    }
}

/// `"  12s"` for slow steps, nothing otherwise.
fn timing(t: Instant) -> String {
    match ui::elapsed(t.elapsed()) {
        e if e.is_empty() => e,
        e => format!("  {}", ui::dim(&e)),
    }
}

/// `mac.sh` for `<repo>/setup/mac.sh`.
pub fn script_name(script: &Path, repo: &Path) -> String {
    script
        .strip_prefix(repo.join(SETUP_DIR))
        .unwrap_or(script)
        .display()
        .to_string()
}

/// What `run` would do, one line per tool (`-v`: package names too).
fn preview(plan: &Plan, env: &Env, repo: &Path, out: &mut dyn Write) -> Result<()> {
    let casks = casks(plan, env);
    let mut rows: Vec<(String, String, Vec<String>)> = Vec::new();
    if !plan.brew.is_empty() || !casks.is_empty() {
        let mut names = plan.brew.clone();
        names.extend(casks.iter().map(|c| format!("cask:{c}")));
        rows.push(("brew".into(), brew_summary(&plan.brew, casks), names));
    }
    for (tool, pkgs) in [
        ("pacman", &plan.pacman),
        ("apt", &plan.apt),
        ("mise", &plan.mise),
    ] {
        if !pkgs.is_empty() {
            rows.push((
                tool.into(),
                ui::count(pkgs.len(), "package", "packages"),
                pkgs.clone(),
            ));
        }
    }
    for (tool, what, names) in rows {
        writeln!(out, "  {}{what}", label(&tool))?;
        if ui::verbose() {
            writeln!(
                out,
                "  {}",
                ui::dim(&format!("        {}", names.join(" ")))
            )?;
        }
    }
    for s in &plan.scripts {
        writeln!(
            out,
            "  {}{} {}",
            label("setup"),
            script_name(s, repo),
            ui::dim("(check → apply → check)")
        )?;
    }
    Ok(())
}

/// Run (or with `dry`, preview) packages, then setup scripts. Failures never
/// stop later steps; an error summarising them is returned at the end.
pub fn run(
    plan: &Plan,
    env: &Env,
    repo: &Path,
    dry: bool,
    runner: &mut dyn Runner,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<()> {
    if plan.is_empty() {
        writeln!(out, "{}", ui::done("Nothing to install"))?;
        return Ok(());
    }
    if dry {
        writeln!(out, "Dry run · nothing installed")?;
        return preview(plan, env, repo, out);
    }
    let mut x = Exec {
        runner,
        out,
        err,
        failed: Vec::new(),
    };

    let casks = casks(plan, env);
    if casks.len() < plan.cask.len() {
        x.line(&ui::dim(&format!(
            "  skipped {} (macOS only)",
            ui::count(plan.cask.len(), "cask", "casks")
        )))?;
    }
    if !plan.brew.is_empty() || !casks.is_empty() {
        match (env.find)("brew") {
            Some(brew) => {
                let t = Instant::now();
                let mut s = Step::new(brew, &["bundle", "--file=-"]);
                s.stdin = Some(brewfile(&plan.brew, casks));
                let what = brew_summary(&plan.brew, casks);
                match x.step(&format!("brew: installing {what}"), &s)? {
                    Ok(()) => {
                        x.line(&ui::done(&format!("{}{what}{}", label("brew"), timing(t))))?
                    }
                    Err(d) => {
                        x.diag(
                            &ui::fail(&format!("{}{what} failed{}", label("brew"), timing(t))),
                            &d,
                        )?;
                        x.failed.push("brew bundle".into());
                    }
                }
            }
            None => x.diag(&ui::warn("skipped brew packages: `brew` not found"), "")?,
        }
    }

    let wants = |pkgs: &[String], tool: &str| !pkgs.is_empty() && (env.find)(tool).is_some();
    if let Some(sudo) = env.sudo()
        && (wants(&plan.pacman, "pacman") || wants(&plan.apt, "apt-get"))
    {
        // Password now, on a clean line; the spinner below would draw over it.
        if !matches!(x.runner.run(&Step::new(sudo, &["-v"]), false), Ok((0, _))) {
            x.diag(&ui::warn("sudo failed; package steps may ask again"), "")?;
        }
    }

    if !plan.pacman.is_empty() {
        match (env.find)("pacman") {
            Some(p) => {
                let base = env.privileged(p, &["-S", "--noconfirm", "--needed"]);
                x.batch("pacman", base, &plan.pacman)?;
            }
            None => x.diag(&ui::warn("skipped pacman packages: `pacman` not found"), "")?,
        }
    }

    if !plan.apt.is_empty() {
        match (env.find)("apt-get") {
            Some(p) => {
                let noninteractive = ("DEBIAN_FRONTEND".to_string(), "noninteractive".to_string());
                let mut update = env.privileged(p.clone(), &["update"]);
                update.env.push(noninteractive.clone());
                if let Err(d) = x.step("apt: updating package lists", &update)? {
                    x.diag(
                        &ui::warn("apt-get update failed; installing from cached package lists"),
                        &d,
                    )?;
                }
                let mut base = env.privileged(p, &["install", "-y"]);
                base.env.push(noninteractive);
                x.batch("apt", base, &plan.apt)?;
            }
            None => x.diag(&ui::warn("skipped apt packages: `apt-get` not found"), "")?,
        }
    }

    if !plan.mise.is_empty() {
        match (env.find)("mise") {
            Some(m) => {
                let base = Step::new(m, &["use", "--global", "--yes"]);
                x.batch("mise", base, &plan.mise)?;
            }
            None => x.diag(
                &ui::warn(
                    "skipped mise tools: `mise` not found (install: curl https://mise.run | sh)",
                ),
                "",
            )?,
        }
    }

    for script in &plan.scripts {
        let name = script_name(script, repo);
        if !script.is_file() {
            let stem = name.trim_end_matches(".sh");
            x.diag(
                &ui::fail(&format!(
                    "{}{name}: missing (create it with `dots new setup {stem}`)",
                    label("setup")
                )),
                "",
            )?;
            x.failed.push(format!("setup/{name}"));
            continue;
        }
        let t = Instant::now();
        // Scripts keep the terminal: they may prompt (chsh, installers).
        let res = x.runner.run(&setup_step(script, repo, env.os), false);
        let code = match res {
            Ok((c, _)) => c,
            Err(e) => {
                x.diag(&ui::fail(&format!("{}{name}: {e:#}", label("setup"))), "")?;
                x.failed.push(format!("setup/{name}"));
                continue;
            }
        };
        match setup_outcome(code) {
            Ok(msg) => x.line(&ui::done(&format!(
                "{}{name} {msg}{}",
                label("setup"),
                timing(t)
            )))?,
            Err(msg) => {
                x.diag(&ui::fail(&format!("{}{name}: {msg}", label("setup"))), "")?;
                x.failed.push(format!("setup/{name}"));
            }
        }
    }

    if !x.failed.is_empty() {
        bail!(
            "{} failed: {}",
            ui::count(x.failed.len(), "install step", "install steps"),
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
configs = ["a", "b"]
packages = ["a", "b", "i"]
setup = ["a"]
[packages.a]
brew = ["git", "fish", "cask:ghostty"]
pacman = ["git"]
apt = ["fish"]
mise = ["fzf"]
[packages.b]
brew = ["fish", "bat", "cask:ghostty", "cask:zed"]
pacman = ["git", "bat"]
[packages.i]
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
        fn run(&mut self, step: &Step, _quiet: bool) -> Result<(i32, String)> {
            self.ran.push(step.clone());
            let d = step.display();
            let script = step.args.last().cloned().unwrap_or_default();
            let code = self
                .codes
                .iter()
                .find(|(k, _)| *k == &d || script.ends_with(k.as_str()))
                .map(|(_, c)| *c)
                .unwrap_or(0);
            Ok((code, String::new()))
        }
    }

    fn find_all(c: &str) -> Option<PathBuf> {
        Some(PathBuf::from(format!("/usr/bin/{c}")))
    }

    fn run_with(env: &Env, plan: &Plan, fake: &mut Fake, dry: bool) -> (Result<()>, String) {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let r = run(plan, env, Path::new("/r"), dry, fake, &mut out, &mut err);
        out.extend(err);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn v10_dedup_keeps_profile_order_and_splits_casks() {
        let p = plan_in(Path::new("/nonexistent"));
        assert_eq!(p.brew, vec!["git", "fish", "bat"]);
        assert_eq!(p.cask, vec!["ghostty", "zed"]);
        assert_eq!(p.pacman, vec!["git", "bat", "ghostty"]);
        assert_eq!(p.mise, vec!["fzf"]);
        // only the listed setup script, not one per install of the same name
        assert_eq!(p.scripts, vec![PathBuf::from("/nonexistent/setup/a.sh")]);
    }

    #[test]
    fn v10_brewfile_on_mac_and_missing_managers_are_notes() {
        let mut p = plan_in(Path::new("/r"));
        p.scripts.clear(); // packages only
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
            assert!(out.contains(&format!("skipped {m}")), "{out}");
        }
    }

    #[test]
    fn v10_linux_sudo_apt_update_and_per_package_retry() {
        let mut p = plan_in(Path::new("/r"));
        p.scripts.clear(); // packages only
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
        assert!(e.contains("1 install step failed: pacman bat"), "{e}");
        assert!(
            out.contains("skipped 2 casks") && out.contains("2 of 3 installed, failed: bat"),
            "{out}"
        );
        let shown: Vec<String> = f.ran.iter().map(Step::display).collect();
        assert_eq!(
            shown,
            vec![
                "brew bundle --file=-",
                "sudo -v",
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
            out.contains("Dry run") && out.contains("pacman") && out.contains("check → apply"),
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
        let mut err = Vec::new();
        let r = run(
            &plan,
            &env,
            &repo,
            false,
            &mut RealRunner,
            &mut out,
            &mut err,
        );
        out.extend(err);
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
            out.contains("already set up") && !out.contains("[A]"),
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
        let r = run(
            &plan,
            &env,
            &repo,
            false,
            &mut RealRunner,
            &mut Vec::new(),
            &mut Vec::new(),
        );
        assert!(r.unwrap_err().to_string().contains("setup/a.sh"));
        assert!(repo.join("b-ran").exists());
    }
}
