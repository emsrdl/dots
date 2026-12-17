/// `print!`/`println!` through `ui::Out`: a closed stdout drops the output
/// instead of panicking halfway through a command.
macro_rules! out {
    ($($t:tt)*) => { $crate::ui::out(format_args!($($t)*)) };
}
macro_rules! outln {
    () => { $crate::ui::out(format_args!("\n")) };
    ($($t:tt)*) => { $crate::ui::out(format_args!("{}\n", format_args!($($t)*))) };
}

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
use clap::{Args, CommandFactory, Parser, Subcommand, ValueHint};
use clap_complete::Shell;

use crate::commands::*;
use crate::linker::{LinkOpts, OnConflict, RemoveOpts};
use crate::manifest::Kind;

#[derive(Parser)]
#[command(
    name = "dots",
    version,
    about = "Dotfiles as plain folders: file-level symlinks, profiles, packages, one-command git sync"
)]
struct Cli {
    /// Your dotfiles repo with the config files (default: `repo` from the machine config)
    #[arg(long, global = true, value_name = "PATH", value_hint = ValueHint::DirPath)]
    dir: Option<PathBuf>,

    /// Show everything: every file and link, and the output of git and package managers
    #[arg(short, long, global = true)]
    verbose: bool,

    #[command(subcommand)]
    cmd: Option<Cmd>,

    #[command(
        flatten,
        next_help_heading = "Sync (`dots` without a command: pull, link, ask, commit and push)"
    )]
    sync: SyncArgs,
}

#[derive(Subcommand)]
enum Cmd {
    /// Set up this machine once: clone <url>, use an existing ~/.files, or start fresh
    Init {
        /// Dotfiles repo to clone (git URL or path); without it, use or create ~/.files
        #[arg(value_hint = ValueHint::Url)]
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
        /// What to do with files that differ from the dotfiles repo: prompt, abort, adopt, restore
        // Value docs only in completions; shown in --help they switch it to the long layout.
        #[arg(long, value_enum, default_value_t = OnConflict::Prompt, hide_possible_values = true)]
        on_conflict: OnConflict,
    },
    /// Install packages and run setup scripts of this machine's profiles
    Install {
        #[command(flatten)]
        dry: Dry,
    },
    /// Update links only, no git
    Link {
        #[command(flatten)]
        dry: Dry,
        /// What to do with files that differ from the dotfiles repo: prompt, abort, adopt, restore
        #[arg(long, value_enum, default_value_t = OnConflict::Prompt, hide_possible_values = true)]
        on_conflict: OnConflict,
    },
    /// Show this machine's profiles, configs, packages, links and git state
    Status,
    /// Check dots.toml and whether linking works on this machine
    Check,
    /// Move a file or folder from $HOME into configs and link it back
    Add {
        /// File or folder under $HOME
        #[arg(value_hint = ValueHint::AnyPath)]
        path: PathBuf,
        /// Configs to move it into (must be active on this machine)
        #[arg(short, long, value_name = "CONFIGS")]
        to: String,
        /// Skip the large/secret-file confirmation
        #[arg(long)]
        force: bool,
    },
    /// Move a file or folder out of configs back into $HOME
    #[command(visible_alias = "rm")]
    Remove {
        /// File or folder under $HOME
        #[arg(value_hint = ValueHint::AnyPath)]
        path: PathBuf,
        /// Only files of these configs, if a folder has files from several (repeatable)
        #[arg(long, value_name = "CONFIGS")]
        from: Vec<String>,
        /// Delete from the repo and from $HOME (a backup is kept in ~/.local/state/dots/backups)
        #[arg(long)]
        delete: bool,
        #[command(flatten)]
        dry: Dry,
    },
    /// Create configs, packages or a setup script, and list it in a profile
    New {
        #[command(subcommand)]
        kind: NewCmd,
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
    /// Print shell completions for fish, zsh, bash, elvish or powershell
    ///
    /// Homebrew installs them for you. Otherwise, e.g.:
    /// `mkdir -p ~/.config/fish/completions && dots completions fish > ~/.config/fish/completions/dots.fish`
    Completions {
        /// Shell to generate them for
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Subcommand)]
enum NewCmd {
    /// A folder configs/<name>/ whose files are linked into $HOME
    Configs(NewArgs),
    /// A package list [packages.<name>] in dots.toml
    Packages(NewArgs),
    /// A setup script setup/<name>.sh
    Setup(NewArgs),
}

#[derive(Args)]
struct NewArgs {
    /// Name as listed in profiles
    name: String,
    /// Profile to list it in
    #[arg(short, long)]
    profile: Option<String>,
}

#[derive(Args, Clone, Copy, Default, PartialEq, Eq)]
struct Dry {
    /// Preview only, change nothing
    #[arg(long = "dry", visible_alias = "dry-run")]
    dry: bool,
}

#[derive(Args, Clone, Default, PartialEq, Eq)]
struct SyncArgs {
    #[command(flatten)]
    dry: Dry,
    /// Commit and push without asking
    #[arg(short = 'y', long)]
    yes: bool,
    /// Commit message
    #[arg(short, long)]
    message: Option<String>,
    /// What to do with files that differ from the dotfiles repo: prompt, abort, adopt, restore
    #[arg(long, value_enum, default_value_t = OnConflict::Prompt, hide_possible_values = true)]
    on_conflict: OnConflict,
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
            on_conflict: s.on_conflict,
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
        } => cmd_init(dir, url.as_deref(), &profiles, no_install, yes, on_conflict),
        Cmd::Config => cmd_config(),
        Cmd::SelfUpdate => update::self_update(),
        Cmd::Completions { shell } => cmd_completions(shell, &mut Cli::command()),
        Cmd::Check => cmd_check(dir),
        Cmd::Install { dry } => cmd_install(&App::load(dir)?, dry.dry),
        Cmd::Link { dry, on_conflict } => cmd_link(
            &App::load(dir)?,
            LinkOpts {
                dry: dry.dry,
                on_conflict,
            },
        ),
        Cmd::Status => cmd_status(&App::load(dir)?),
        Cmd::Add { path, to, force } => cmd_add(&App::load(dir)?, &path, &to, force),
        Cmd::Remove {
            path,
            from,
            delete,
            dry,
        } => cmd_remove(
            &App::load(dir)?,
            &path,
            RemoveOpts {
                from: &from,
                delete,
                dry: dry.dry,
            },
        ),
        Cmd::New { kind } => {
            let (kind, a) = match kind {
                NewCmd::Configs(a) => (Kind::Configs, a),
                NewCmd::Packages(a) => (Kind::Packages, a),
                NewCmd::Setup(a) => (Kind::Setup, a),
            };
            cmd_new(&App::load(dir)?, kind, &a.name, a.profile.as_deref())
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
