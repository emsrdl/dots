//! What each command does, one file per intent. `main.rs` only parses
//! arguments and dispatches here; the plumbing they share lives in this file.

mod add;
mod check;
mod completions;
mod config;
mod init;
mod install;
mod link;
mod new;
mod remove;
mod status;
mod sync;

pub use add::cmd_add;
pub use check::cmd_check;
pub use completions::cmd_completions;
pub use config::cmd_config;
pub use init::cmd_init;
pub use install::cmd_install;
pub use link::{cmd_link, cmd_unlink};
pub use new::cmd_new;
pub use remove::cmd_remove;
pub use status::cmd_status;
pub use sync::{SyncArgs, cmd_sync};

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Args;

use crate::config::Config;
use crate::linker::{self, LinkOpts, LinkResult, Linker};
use crate::manifest::{MANIFEST, Manifest, Selection};
use crate::ui::Io;
use crate::{ui, util};

#[derive(Args, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dry {
    /// Preview only, change nothing
    #[arg(long = "dry", visible_alias = "dry-run")]
    pub dry: bool,
}

/// A machine set up with `dots init`: its config and repo.
pub struct App {
    home: PathBuf,
    cfg: Config,
    repo: PathBuf,
}

fn no_config(home: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "this machine is not set up yet ({} missing); run `dots init`",
        crate::config::path(home).display()
    )
}

impl App {
    pub fn load(dir: Option<&Path>) -> Result<App> {
        let home = util::home()?;
        let cfg = Config::load(&home)?.ok_or_else(|| no_config(&home))?;
        let repo = repo_dir(dir, Some(&cfg), &home)?;
        Ok(App { home, cfg, repo })
    }

    fn manifest(&self) -> Result<Manifest> {
        load_manifest(&self.repo, Some(&self.cfg.profiles))
    }

    fn selection(&self, m: &Manifest) -> Result<Selection> {
        select(m, &self.cfg.profiles, &self.home)
    }

    fn linker<'a>(&'a self, m: &'a Manifest, sel: &'a Selection) -> Linker<'a> {
        Linker::new(&self.home, &self.repo, m, &sel.configs)
    }

    fn link(&self, m: &Manifest, sel: &Selection, opts: LinkOpts) -> Result<LinkResult> {
        with_terminal(|io| self.linker(m, sel).link(opts, io))
    }

    fn install(&self, m: &Manifest, sel: &Selection, dry: bool) -> Result<()> {
        let plan = crate::install::Plan::collect(m, sel, &self.repo);
        crate::install::run(
            &plan,
            &crate::install::Env::real(),
            &self.repo,
            dry,
            &mut crate::install::RealRunner,
            &mut ui::Out,
            &mut io::stderr(),
        )
    }
}

/// Repo folder: `--dir`, else the machine config's, else `~/.files`.
fn repo_dir(dir: Option<&Path>, cfg: Option<&Config>, home: &Path) -> Result<PathBuf> {
    match (dir, cfg) {
        (Some(d), _) => util::expand_path(d, home),
        (None, Some(c)) => Ok(c.repo.clone()),
        (None, None) => Ok(crate::config::default_repo(home)),
    }
}

/// Runs `f` with the terminal as `Io`: prompts read stdin, results go to
/// stdout, everything else to stderr.
fn with_terminal<T>(f: impl FnOnce(&mut Io) -> Result<T>) -> Result<T> {
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = ui::Out;
    let mut err = io::stderr();
    f(&mut Io {
        interactive: ui::stdin_is_tty(),
        raw: ui::stdin_is_tty(),
        input: &mut input,
        out: &mut out,
        err: &mut err,
    })
}

/// Loads and validates `dots.toml` (V14); every command that reads it shows
/// the V22 warnings, on stderr. `machine`: see `Manifest::lint`.
fn load_manifest(repo: &Path, machine: Option<&[String]>) -> Result<Manifest> {
    if !repo.join(MANIFEST).is_file() {
        bail!("no {MANIFEST} in {}", repo.display());
    }
    let m = Manifest::load(repo)?;
    for w in m.lint(repo, machine) {
        eprintln!("{}", ui::warn(&w));
    }
    Ok(m)
}

/// V15: a machine's profiles come from its config verbatim.
fn select(m: &Manifest, profiles: &[String], home: &Path) -> Result<Selection> {
    m.select(profiles).with_context(|| {
        format!(
            "in {} (edit with `dots config`)",
            crate::config::path(home).display()
        )
    })
}

/// Conflicts and hard errors of a link plan, on stderr.
fn report_plan(lp: &linker::Plan) {
    for it in lp
        .items
        .iter()
        .filter(|i| i.action == linker::Action::Conflict)
    {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "{} differs from the repo; `dots` will ask what to do",
                ui::tilde_rel(&it.rel)
            ))
        );
    }
    for e in &lp.errors {
        eprintln!("{}", ui::fail(e));
    }
}

fn print_link(res: &LinkResult) {
    outln!("{}", ui::done(&res.summary()));
    for l in res.lines() {
        outln!("{l}");
    }
}

/// Dry run: what a link run would change, conflicts with their diff.
fn print_link_preview(res: &LinkResult) {
    let lines = res.lines();
    if lines.is_empty() && res.conflicts.is_empty() {
        outln!(
            "  {}",
            ui::dim(&format!("{}, nothing to link", res.summary()))
        );
    }
    for l in lines {
        outln!("{l}");
    }
    for c in &res.conflicts {
        eprintln!("{c}");
    }
    if !res.conflicts.is_empty() {
        eprintln!(
            "  {}",
            ui::dim("decide with `dots link` in a terminal, or --on-conflict adopt|restore")
        );
    }
}
