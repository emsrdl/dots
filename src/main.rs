mod commands;
mod config;
mod git;
mod install;
mod linker;
mod manifest;
mod state;
mod ui;
mod update;
mod util;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::commands::*;
use crate::linker::{LinkOpts, OnConflict};

#[derive(Parser)]
#[command(
    name = "dots",
    version,
    about = "Dotfiles via file-level symlinks, profiles, installs, and 1-command git sync",
    after_help = "Without a command, `dots` syncs: pull, link, commit, ask to push."
)]
struct Cli {
    /// Dotfiles repo (default: `repo` from the machine config)
    #[arg(long, global = true, value_name = "PATH")]
    dir: Option<PathBuf>,

    /// Show everything: every file and link, and the output of git and package managers
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    cmd: Option<Cmd>,

    #[command(flatten)]
    sync: SyncArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// Set up this machine once: clone <url>, adopt an existing repo, or start fresh
    Init {
        url: Option<String>,
        /// Profile for this machine (repeatable; default: suggested by `when`)
        #[arg(long = "profile", value_name = "NAME")]
        profiles: Vec<String>,
        /// Only link and sync on this machine; never install
        #[arg(long)]
        no_install: bool,
        /// Accept suggestions without asking
        #[arg(short = 'y', long)]
        yes: bool,
        /// What to do with files that differ from the repo
        #[arg(long, value_enum, default_value_t = ConflictArg::Prompt)]
        on_conflict: ConflictArg,
    },
    /// Install packages and run setup scripts of this machine's profiles
    Install {
        #[command(flatten)]
        dry: Dry,
    },
    /// Reconcile symlinks only (no git, no commit)
    Link {
        #[command(flatten)]
        dry: Dry,
        /// What to do with files that differ from the repo
        #[arg(long, value_enum, default_value_t = ConflictArg::Prompt)]
        on_conflict: ConflictArg,
    },
    /// Overview of this machine: profiles, modules, links, git
    Status,
    /// Add a config, setup script, or module to the repo
    Add {
        #[command(subcommand)]
        what: AddCmd,
    },
    /// Remove the links dots created
    Unlink {
        #[command(flatten)]
        dry: Dry,
        /// Replace each link with a copy of its file (configs keep working without dots)
        #[arg(long)]
        copy: bool,
    },
    /// Edit this machine's config (~/.config/dots/config.toml) in $EDITOR
    Config,
    /// Update dots to the latest release (Homebrew: `brew upgrade dots`)
    SelfUpdate,
    /// Check dots.toml and whether linking works on this machine (changes nothing)
    Check,
}

#[derive(Subcommand)]
enum AddCmd {
    /// Move a file/dir from $HOME into a module and link it back
    Config {
        path: PathBuf,
        #[arg(short, long)]
        module: String,
        /// Skip the large/secret-file confirmation
        #[arg(long)]
        force: bool,
    },
    /// Create setup/<name>.sh for a module or install
    Setup { name: String },
    /// Create a module folder and add it to a profile (default: a new profile of the same name)
    Module {
        name: String,
        #[arg(short, long)]
        profile: Option<String>,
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
    /// Commit message
    #[arg(short, long)]
    message: Option<String>,
    /// What to do with files that differ from the repo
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

fn run() -> Result<()> {
    let cli = Cli::parse();
    // Top-level flags are the implicit sync; `--dir` stays global.
    if cli.cmd.is_some() && cli.sync != SyncArgs::default() {
        bail!(
            "-y/-m/--dry/--on-conflict belong to `dots` (sync) itself; put them after the subcommand"
        );
    }
    ui::set_verbose(cli.verbose);
    let dir = cli.dir.as_deref();
    let Some(cmd) = cli.cmd else {
        let s = cli.sync;
        let opts = SyncOpts {
            dry: s.dry.dry,
            yes: s.yes,
            message: s.message,
            on_conflict: s.on_conflict.into(),
        };
        return cmd_sync(&App::load(dir)?, &opts);
    };
    match cmd {
        Cmd::Init {
            url,
            profiles,
            no_install,
            yes,
            on_conflict,
        } => cmd_init(
            dir,
            url.as_deref(),
            &profiles,
            no_install,
            yes,
            on_conflict.into(),
        ),
        Cmd::Config => cmd_config(),
        Cmd::SelfUpdate => update::self_update(),
        Cmd::Check => cmd_check(dir),
        Cmd::Install { dry } => cmd_install(&App::load(dir)?, dry.dry),
        Cmd::Link { dry, on_conflict } => cmd_link(
            &App::load(dir)?,
            LinkOpts {
                dry: dry.dry,
                on_conflict: on_conflict.into(),
            },
        ),
        Cmd::Status => cmd_status(&App::load(dir)?),
        Cmd::Add { what } => {
            let app = App::load(dir)?;
            match what {
                AddCmd::Config {
                    path,
                    module,
                    force,
                } => cmd_add_config(&app, &path, &module, force),
                AddCmd::Setup { name } => cmd_add_setup(&app, &name),
                AddCmd::Module { name, profile } => cmd_add_module(&app, &name, profile.as_deref()),
            }
        }
        Cmd::Unlink { dry, copy } => cmd_unlink(&App::load(dir)?, dry.dry, copy),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            let msg = format!("{e:#}");
            let mut c = msg.chars();
            let msg = match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => msg,
            };
            eprintln!("{}", ui::fail(&msg));
            ExitCode::FAILURE
        }
    }
}
