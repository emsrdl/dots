//! Package installs for active modules (V10). Dry = print only (V1).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::manifest::Module;
use crate::util::{self, Os};

/// Deduplicated (first occurrence wins, module order kept) install plan.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub brew: Vec<String>,
    pub cask: Vec<String>,
    pub pacman: Vec<String>,
    pub apt: Vec<String>,
    pub run: Vec<String>,
}

fn push_unique(dst: &mut Vec<String>, src: &[String]) {
    for s in src {
        if !dst.contains(s) {
            dst.push(s.clone());
        }
    }
}

impl Plan {
    pub fn collect<'a>(modules: impl IntoIterator<Item = &'a Module>) -> Plan {
        let mut p = Plan::default();
        for m in modules {
            push_unique(&mut p.brew, &m.install.brew);
            push_unique(&mut p.cask, &m.install.cask);
            push_unique(&mut p.pacman, &m.install.pacman);
            push_unique(&mut p.apt, &m.install.apt);
            push_unique(&mut p.run, &m.install.run);
        }
        p
    }

    pub fn is_empty(&self) -> bool {
        *self == Plan::default()
    }
}

/// A command to execute: program, args, optional stdin, optional cwd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub prog: PathBuf,
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub cwd: Option<PathBuf>,
}

impl Step {
    fn display(&self) -> String {
        let mut s = self.prog.display().to_string();
        for a in &self.args {
            s.push(' ');
            if a.contains(' ') {
                s.push_str(&format!("{a:?}"));
            } else {
                s.push_str(a);
            }
        }
        s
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
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false)
}

/// Brewfile text for `brew bundle --file=-`.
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

/// Turn a plan into concrete steps, noting skipped managers.
pub fn steps(plan: &Plan, env: &Env, repo: &Path) -> (Vec<Step>, Vec<String>) {
    let mut steps = Vec::new();
    let mut notes = Vec::new();

    let casks: &[String] = if env.os == Os::Mac {
        &plan.cask
    } else {
        if !plan.cask.is_empty() {
            notes.push(format!(
                "skipping {} cask(s): casks are macOS-only",
                plan.cask.len()
            ));
        }
        &[]
    };
    if !plan.brew.is_empty() || !casks.is_empty() {
        match (env.find)("brew") {
            Some(brew) => steps.push(Step {
                prog: brew,
                args: vec!["bundle".into(), "--file=-".into()],
                stdin: Some(brewfile(&plan.brew, casks)),
                cwd: None,
            }),
            None => notes.push("skipping brew/cask: `brew` not found".into()),
        }
    }

    let sudo = |prog: PathBuf, args: Vec<String>| -> Step {
        match (env.is_root, (env.find)("sudo")) {
            (false, Some(sudo)) => {
                let mut a = vec![prog.display().to_string()];
                a.extend(args);
                Step {
                    prog: sudo,
                    args: a,
                    stdin: None,
                    cwd: None,
                }
            }
            _ => Step {
                prog,
                args,
                stdin: None,
                cwd: None,
            },
        }
    };

    if !plan.pacman.is_empty() {
        match (env.find)("pacman") {
            Some(p) => {
                let mut args: Vec<String> =
                    vec!["-S".into(), "--noconfirm".into(), "--needed".into()];
                args.extend(plan.pacman.iter().cloned());
                steps.push(sudo(p, args));
            }
            None => notes.push("skipping pacman packages: `pacman` not found".into()),
        }
    }
    if !plan.apt.is_empty() {
        match (env.find)("apt-get") {
            Some(p) => {
                let mut args: Vec<String> = vec!["install".into(), "-y".into()];
                args.extend(plan.apt.iter().cloned());
                steps.push(sudo(p, args));
            }
            None => notes.push("skipping apt packages: `apt-get` not found".into()),
        }
    }
    for r in &plan.run {
        steps.push(Step {
            prog: "sh".into(),
            args: vec!["-c".into(), r.clone()],
            stdin: None,
            cwd: Some(repo.to_path_buf()),
        });
    }
    (steps, notes)
}

fn exec(step: &Step) -> Result<()> {
    let mut cmd = Command::new(&step.prog);
    cmd.args(&step.args);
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
    let status = child.wait()?;
    if !status.success() {
        bail!("exited with {status}");
    }
    Ok(())
}

/// Run (or with `dry`, print) all steps. Failures don't stop later steps; an
/// error summarising them is returned at the end.
pub fn run(plan: &Plan, env: &Env, repo: &Path, dry: bool, out: &mut dyn Write) -> Result<()> {
    if plan.is_empty() {
        writeln!(out, "nothing to install")?;
        return Ok(());
    }
    let (steps, notes) = steps(plan, env, repo);
    for n in &notes {
        writeln!(out, "{} {n}", util::yellow("note:"))?;
    }
    let mut failed = Vec::new();
    for s in &steps {
        let shown = s.display();
        if dry {
            writeln!(out, "  {} {shown}", util::dim("would run:"))?;
            if let Some(input) = &s.stdin {
                for l in input.lines() {
                    writeln!(out, "      {l}")?;
                }
            }
            continue;
        }
        writeln!(out, "{} {shown}", util::cyan("==>"))?;
        out.flush()?;
        if let Err(e) = exec(s) {
            writeln!(out, "{} {shown}: {e:#}", util::red("failed:"))?;
            failed.push(shown);
        }
    }
    if !failed.is_empty() {
        bail!("{} install step(s) failed", failed.len());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Manifest;

    const M: &str = r#"
[modules.a.install]
brew = ["git", "fish"]
cask = ["ghostty"]
pacman = ["git"]
apt = ["fish"]
run = ["echo a"]
[modules.b.install]
brew = ["fish", "bat"]
cask = ["ghostty", "zed"]
pacman = ["git", "bat"]
run = ["echo a", "echo b"]
"#;

    fn plan() -> Plan {
        let m = Manifest::parse(M).unwrap();
        Plan::collect(m.modules.values())
    }

    #[test]
    fn dedup_preserves_module_order() {
        let p = plan();
        assert_eq!(p.brew, vec!["git", "fish", "bat"]);
        assert_eq!(p.cask, vec!["ghostty", "zed"]);
        assert_eq!(p.pacman, vec!["git", "bat"]);
        assert_eq!(p.run, vec!["echo a", "echo b"]);
    }

    #[test]
    fn brewfile_pipes_brew_and_cask() {
        let p = plan();
        let env = Env {
            os: Os::Mac,
            find: &|c: &str| (c == "brew").then(|| PathBuf::from("/opt/homebrew/bin/brew")),
            is_root: false,
        };
        let (steps, notes) = steps(&p, &env, Path::new("/r"));
        assert_eq!(steps[0].args, vec!["bundle", "--file=-"]);
        assert_eq!(
            steps[0].stdin.as_deref(),
            Some("brew \"git\"\nbrew \"fish\"\nbrew \"bat\"\ncask \"ghostty\"\ncask \"zed\"\n")
        );
        // pacman/apt unavailable → skipped cleanly, run hooks keep cwd = repo
        assert_eq!(notes.len(), 2);
        assert_eq!(steps.len(), 3);
        assert!(
            steps[1..]
                .iter()
                .all(|s| s.cwd.as_deref() == Some(Path::new("/r")))
        );
    }

    #[test]
    fn linux_skips_casks_and_uses_sudo() {
        let p = plan();
        let env = Env {
            os: Os::Linux,
            find: &|c: &str| {
                matches!(c, "pacman" | "sudo").then(|| PathBuf::from(format!("/usr/bin/{c}")))
            },
            is_root: false,
        };
        let (steps, notes) = steps(&p, &env, Path::new("/r"));
        assert!(notes.iter().any(|n| n.contains("cask")));
        assert!(notes.iter().any(|n| n.contains("brew")));
        assert_eq!(steps[0].prog, PathBuf::from("/usr/bin/sudo"));
        assert_eq!(
            steps[0].args,
            vec![
                "/usr/bin/pacman",
                "-S",
                "--noconfirm",
                "--needed",
                "git",
                "bat"
            ]
        );
    }

    #[test]
    fn dry_run_executes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("ran");
        let p = Plan {
            run: vec![format!("touch {}", marker.display())],
            ..Plan::default()
        };
        let env = Env {
            os: Os::current(),
            find: &|_: &str| None,
            is_root: false,
        };
        let mut out = Vec::new();
        run(&p, &env, tmp.path(), true, &mut out).unwrap();
        assert!(!marker.exists());
        assert!(String::from_utf8(out).unwrap().contains("would run"));
        run(&p, &env, tmp.path(), false, &mut Vec::new()).unwrap();
        assert!(marker.exists());
    }

    #[test]
    fn run_hooks_use_repo_cwd_and_report_failures() {
        let tmp = tempfile::tempdir().unwrap();
        let p = Plan {
            run: vec!["false".into(), "pwd > out.txt".into()],
            ..Plan::default()
        };
        let env = Env {
            os: Os::current(),
            find: &|_: &str| None,
            is_root: true,
        };
        let r = run(&p, &env, tmp.path(), false, &mut Vec::new());
        assert!(r.is_err());
        let pwd = std::fs::read_to_string(tmp.path().join("out.txt")).unwrap();
        assert_eq!(
            Path::new(pwd.trim()).canonicalize().unwrap(),
            tmp.path().canonicalize().unwrap()
        );
    }
}
