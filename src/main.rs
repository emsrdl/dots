mod git;
mod install;
mod linker;
mod manifest;
mod state;
mod util;

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::git::Git;
use crate::linker::{Io, LinkOpts, Linker, OnConflict};
use crate::manifest::{Ctx, MANIFEST, Manifest};
use crate::state::Config;
use crate::util::Os;

#[derive(Parser)]
#[command(
    name = "dots",
    version,
    about = "Dotfiles via file-level symlinks, OS/profile modules, and 1-command git sync"
)]
struct Cli {
    /// Dotfiles repo (default: machine config `repo`, else ~/.files)
    #[arg(long, global = true, value_name = "PATH")]
    dir: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Option<Cmd>,

    #[command(flatten)]
    sync: SyncArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// Pull, reconcile links, optionally install, commit, and push (default)
    Sync(SyncArgs),
    /// Reconcile symlinks only (no git)
    Link {
        #[command(flatten)]
        dry: Dry,
        #[arg(long, value_enum, default_value_t = ConflictArg::Prompt)]
        on_conflict: ConflictArg,
    },
    /// Run active modules' install blocks
    Install {
        #[command(flatten)]
        dry: Dry,
    },
    /// Read-only overview of repo, modules, links, and git
    Status,
    /// Set up a machine: clone <url>, adopt an existing dir, or start fresh
    Init {
        url: Option<String>,
        /// Active profile (repeatable)
        #[arg(long = "profile", value_name = "P")]
        profiles: Vec<String>,
        /// Run installs during daily sync on this machine
        #[arg(long)]
        sync_install: bool,
        /// Run install blocks after linking
        #[arg(long)]
        install: bool,
    },
    /// View or change machine config (~/.local/state/dots/config.toml)
    Config {
        #[command(subcommand)]
        action: Option<ConfigCmd>,
    },
    /// Move a file/dir under $HOME into a module and link it back
    Add {
        path: PathBuf,
        #[arg(short, long)]
        module: String,
        /// Skip the large/secret-file confirmation
        #[arg(long)]
        force: bool,
    },
    /// Remove all dots-managed symlinks
    Unlink {
        #[command(flatten)]
        dry: Dry,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    Show,
    /// Comma-separated list, e.g. `full,work`
    SetProfiles {
        csv: String,
    },
    SetSyncInstall {
        #[arg(action = clap::ArgAction::Set)]
        value: bool,
    },
    SetRepo {
        path: PathBuf,
    },
}

#[derive(Args, Clone, Copy, Default, PartialEq, Eq)]
struct Dry {
    /// Strictly read-only preview
    #[arg(long = "dry", visible_alias = "dry-run")]
    dry: bool,
}

#[derive(Args, Clone, Default, PartialEq, Eq)]
struct SyncArgs {
    #[command(flatten)]
    dry: Dry,
    /// Push without asking
    #[arg(short = 'y', long)]
    yes: bool,
    /// Run install blocks
    #[arg(long, conflicts_with = "no_install")]
    install: bool,
    /// Skip install blocks even if `sync_install = true`
    #[arg(long)]
    no_install: bool,
    /// Commit message
    #[arg(short, long)]
    message: Option<String>,
    #[arg(long, value_enum, default_value_t = ConflictArg::Prompt)]
    on_conflict: ConflictArg,
}

#[derive(ValueEnum, Clone, Copy, Default, PartialEq, Eq)]
enum ConflictArg {
    #[default]
    Prompt,
    Abort,
    Adopt,
    Restore,
}

impl From<ConflictArg> for OnConflict {
    fn from(c: ConflictArg) -> OnConflict {
        match c {
            ConflictArg::Prompt => OnConflict::Prompt,
            ConflictArg::Abort => OnConflict::Abort,
            ConflictArg::Adopt => OnConflict::Adopt,
            ConflictArg::Restore => OnConflict::Restore,
        }
    }
}

struct App {
    home: PathBuf,
    cfg: Config,
    repo: PathBuf,
}

impl App {
    fn new(dir: Option<&Path>) -> Result<App> {
        let home = util::home()?;
        let cfg = Config::load(&home)?;
        let repo = match dir {
            Some(d) => util::expand_path(d, &home)?,
            None => cfg.repo.clone(),
        };
        Ok(App { home, cfg, repo })
    }

    fn manifest(&self) -> Result<Manifest> {
        if !self.repo.join(MANIFEST).is_file() {
            bail!(
                "no {MANIFEST} in {} — run `dots init` first (or pass --dir)",
                self.repo.display()
            );
        }
        Manifest::load(&self.repo)
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            os: Os::current(),
            profiles: &self.cfg.profiles,
            has_cmd: &util::has_cmd,
        }
    }

    fn link(&self, m: &Manifest, opts: LinkOpts) -> Result<linker::Counts> {
        let stdin = io::stdin();
        let mut input = stdin.lock();
        let mut out = io::stdout();
        let mut io = Io {
            interactive: util::stdin_is_tty(),
            input: &mut input,
            out: &mut out,
        };
        Linker::new(&self.home, &self.repo, m).link(&self.ctx(), opts, &mut io)
    }

    fn install(&self, m: &Manifest, dry: bool) -> Result<()> {
        let ctx = self.ctx();
        let modules: Vec<_> = m.active(&ctx).into_iter().map(|(_, m)| m).collect();
        let plan = install::Plan::collect(modules);
        install::run(
            &plan,
            &install::Env::real(),
            &self.repo,
            dry,
            &mut io::stdout(),
        )
    }
}

fn heading(s: &str) {
    println!("{}", util::bold(&util::cyan(&format!("==> {s}"))));
}

fn confirm(question: &str) -> Result<bool> {
    print!("{question} [y/N] ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(matches!(line.trim(), "y" | "Y" | "yes"))
}

// ---------------------------------------------------------------- commands

fn cmd_sync(app: &App, a: &SyncArgs) -> Result<()> {
    let dry = a.dry.dry;
    let git = Git::new(&app.repo);
    let is_repo = git.is_repo();
    let do_install = if a.install {
        true
    } else if a.no_install {
        false
    } else {
        app.cfg.sync_install
    };

    heading("pull");
    if !is_repo {
        println!("  not a git repo; skipping git");
    } else if git.upstream().is_none() {
        println!("  no upstream; skipping pull");
    } else if dry {
        println!("  would run: git pull --autostash");
    } else {
        git.pull()?;
    }

    // Load after pull: the manifest may have changed upstream.
    let m = app.manifest()?;
    heading("link");
    app.link(
        &m,
        LinkOpts {
            dry,
            on_conflict: a.on_conflict.into(),
        },
    )?;

    if do_install {
        heading("install");
        app.install(&m, dry)?;
    }

    if !is_repo {
        return Ok(());
    }
    heading("commit");
    if dry {
        let st = git.status_short()?;
        if st.trim().is_empty() {
            println!("  nothing to commit");
        } else {
            println!("  would commit:\n{st}");
        }
        return Ok(());
    }
    let msg = a.message.clone().unwrap_or_else(git::default_message);
    if git.commit_all(&msg)? {
        println!("  {}", util::green(&format!("committed: {msg}")));
    } else {
        println!("  nothing to commit");
    }

    if !git.has_remote() {
        return Ok(());
    }
    let ahead = git.ahead()?;
    if ahead == 0 {
        println!("  up to date with remote");
        return Ok(());
    }
    heading(&format!("push ({ahead} commit(s))"));
    print!("{}", git.outgoing_stat()?);
    let go = if a.yes {
        true
    } else if util::stdin_is_tty() {
        confirm("Push?")?
    } else {
        println!("  non-interactive; not pushing (use -y)");
        false
    };
    if go {
        git.push()?;
    }
    Ok(())
}

fn cmd_status(app: &App) -> Result<()> {
    let ctx = app.ctx();
    println!("{} {}", util::bold("repo:    "), app.repo.display());
    println!("{} {}", util::bold("os:      "), ctx.os.name());
    println!(
        "{} {}",
        util::bold("profiles:"),
        app.cfg.profiles.join(", ")
    );
    println!(
        "{} {}",
        util::bold("install: "),
        if app.cfg.sync_install {
            "during sync"
        } else {
            "manual (dots install / --install)"
        }
    );
    let m = app.manifest()?;
    let active: Vec<&str> = m.active(&ctx).iter().map(|(n, _)| *n).collect();
    let inactive: Vec<&str> = m
        .modules
        .keys()
        .map(String::as_str)
        .filter(|n| !active.contains(n))
        .collect();
    println!(
        "{} {}",
        util::bold("active:  "),
        util::green(&active.join(", "))
    );
    println!(
        "{} {}",
        util::bold("inactive:"),
        util::dim(&inactive.join(", "))
    );

    let st = state::State::load(&app.home)?;
    let l = Linker::new(&app.home, &app.repo, &m);
    let plan = l.plan(&ctx, &st)?;
    println!("{} {}", util::bold("links:   "), plan.counts());
    let mut out = io::stdout();
    l.report(&plan, true, &mut out)?;

    let git = Git::new(&app.repo);
    if git.is_repo() {
        let branch = git.branch().unwrap_or_else(|| "(detached)".into());
        let up = git.upstream().unwrap_or_else(|| "no upstream".into());
        println!(
            "{} {branch} → {up}, {} ahead",
            util::bold("git:     "),
            git.ahead()?
        );
        let s = git.status_short()?;
        if !s.trim().is_empty() {
            print!("{s}");
        }
    } else {
        println!("{} not a git repo", util::bold("git:     "));
    }
    Ok(())
}

fn save_config(app: &App, profiles: &[String], sync_install: bool) -> Result<Config> {
    let mut cfg = app.cfg.clone();
    cfg.repo = app.repo.clone();
    if !profiles.is_empty() {
        cfg.profiles = profiles.to_vec();
    }
    if sync_install {
        cfg.sync_install = true;
    }
    cfg.save(&app.home)?;
    println!(
        "wrote {} (repo {}, profiles {})",
        util::config_path(&app.home).display(),
        cfg.repo.display(),
        cfg.profiles.join(",")
    );
    Ok(cfg)
}

fn cmd_init(
    app: App,
    url: Option<&str>,
    profiles: &[String],
    sync_install: bool,
    do_install: bool,
) -> Result<()> {
    let repo = app.repo.clone();
    let exists = repo.exists();

    if let Some(url) = url {
        if exists && fs::read_dir(&repo)?.next().is_some() {
            bail!("{} already exists and is not empty", repo.display());
        }
        git::clone(url, &repo)?;
        if !repo.join(MANIFEST).exists() {
            let (src, names) = manifest::infer_manifest(&repo)?;
            state::write_atomic(&repo.join(MANIFEST), src.as_bytes())?;
            println!(
                "no {MANIFEST} in clone; inferred modules: {}",
                names.join(", ")
            );
        }
        let cfg = save_config(&app, profiles, sync_install)?;
        let app = App { cfg, ..app };
        let m = app.manifest()?;
        heading("link");
        app.link(&m, LinkOpts::default())?;
        if do_install {
            heading("install");
            app.install(&m, false)?;
        }
        return Ok(());
    }

    if exists {
        if !repo.is_dir() {
            bail!("{} exists and is not a directory", repo.display());
        }
        if repo.join(MANIFEST).exists() {
            println!("{} already has {MANIFEST}", repo.display());
        } else {
            let (src, names) = manifest::infer_manifest(&repo)?;
            state::write_atomic(&repo.join(MANIFEST), src.as_bytes())?;
            println!(
                "wrote {} with modules: {}",
                repo.join(MANIFEST).display(),
                names.join(", ")
            );
        }
        save_config(&app, profiles, sync_install)?;
        println!("next: review {MANIFEST}, then `dots status` and `dots link`");
        return Ok(());
    }

    // Greenfield.
    fs::create_dir_all(repo.join("base"))?;
    Git::new(&repo).init()?;
    fs::write(repo.join("base/.gitkeep"), "")?;
    fs::write(repo.join(MANIFEST), manifest::greenfield_manifest())?;
    fs::write(repo.join("README.md"), manifest::starter_readme())?;
    println!(
        "created {} (git, base/, {MANIFEST}, README.md)",
        repo.display()
    );
    save_config(&app, profiles, sync_install)?;
    println!("next: dots add ~/.config/<app> --module base");
    if do_install {
        let m = app.manifest()?;
        app.install(&m, false)?;
    }
    Ok(())
}

fn cmd_config(mut app: App, action: Option<ConfigCmd>) -> Result<()> {
    let path = util::config_path(&app.home);
    match action.unwrap_or(ConfigCmd::Show) {
        ConfigCmd::Show => {
            let exists = path.exists();
            println!(
                "# {}{}",
                path.display(),
                if exists {
                    ""
                } else {
                    " (not written yet; defaults)"
                }
            );
            print!("{}", toml::to_string(&app.cfg)?);
            return Ok(());
        }
        ConfigCmd::SetProfiles { csv } => {
            app.cfg.profiles = csv
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        ConfigCmd::SetSyncInstall { value } => app.cfg.sync_install = value,
        ConfigCmd::SetRepo { path: p } => {
            let p = util::expand_path(&p, &app.home)?;
            if !p.join(MANIFEST).is_file() {
                eprintln!(
                    "{} {} has no {MANIFEST}",
                    util::yellow("warning:"),
                    p.display()
                );
            }
            app.cfg.repo = p;
        }
    }
    app.cfg.save(&app.home)?;
    print!("{}", toml::to_string(&app.cfg)?);
    Ok(())
}

fn cmd_add(app: &App, path: &Path, module: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    let mut io = Io {
        interactive: util::stdin_is_tty(),
        input: &mut input,
        out: &mut out,
    };
    // Relative paths resolve against cwd (like any CLI), `~` against $HOME.
    let abs = util::expand_path(path, &app.home).context("resolving path")?;
    Linker::new(&app.home, &app.repo, &m).add(&app.ctx(), &abs, module, force, &mut io)
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    // Top-level flags are the implicit `sync`; `--dir` stays global.
    if cli.cmd.is_some() && cli.sync != SyncArgs::default() {
        bail!(
            "-y/-m/--dry/--install/--on-conflict before a subcommand only apply to sync; put them after the subcommand"
        );
    }
    let app = App::new(cli.dir.as_deref())?;
    match cli.cmd {
        None => cmd_sync(&app, &cli.sync),
        Some(Cmd::Sync(a)) => cmd_sync(&app, &a),
        Some(Cmd::Link { dry, on_conflict }) => {
            let m = app.manifest()?;
            app.link(
                &m,
                LinkOpts {
                    dry: dry.dry,
                    on_conflict: on_conflict.into(),
                },
            )
            .map(|_| ())
        }
        Some(Cmd::Install { dry }) => {
            let m = app.manifest()?;
            app.install(&m, dry.dry)
        }
        Some(Cmd::Status) => cmd_status(&app),
        Some(Cmd::Init {
            url,
            profiles,
            sync_install,
            install,
        }) => cmd_init(app, url.as_deref(), &profiles, sync_install, install),
        Some(Cmd::Config { action }) => cmd_config(app, action),
        Some(Cmd::Add {
            path,
            module,
            force,
        }) => cmd_add(&app, &path, &module, force),
        Some(Cmd::Unlink { dry }) => {
            let m = app.manifest()?;
            let n = Linker::new(&app.home, &app.repo, &m).unlink_all(dry.dry, &mut io::stdout())?;
            let verb = if dry.dry { "would remove" } else { "removed" };
            println!("{verb} {n} link(s)");
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{} {e:#}", util::red("error:"));
            ExitCode::FAILURE
        }
    }
}
