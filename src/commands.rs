//! What each command does. `main.rs` only parses arguments and dispatches here.

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::config::Config;
use crate::git::{self, Git};
use crate::install;
use crate::linker::{self, Io, LinkOpts, LinkResult, Linker, OnConflict};
use crate::manifest::{self, MANIFEST, MODULES_DIR, Manifest, SETUP_DIR, Selection, module_dir};
use crate::state;
use crate::ui;
use crate::util::{self, Os};

/// A machine set up with `dots init`: config + repo + its resolved profiles.
pub struct App {
    home: PathBuf,
    cfg: Config,
    repo: PathBuf,
}

fn no_config(home: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "this machine is not set up yet ({} missing); run `dots init`",
        util::config_path(home).display()
    )
}

impl App {
    pub fn load(dir: Option<&Path>) -> Result<App> {
        let home = util::home()?;
        let cfg = Config::load(&home)?.ok_or_else(|| no_config(&home))?;
        let repo = match dir {
            Some(d) => util::expand_path(d, &home)?,
            None => cfg.repo.clone(),
        };
        Ok(App { home, cfg, repo })
    }

    fn manifest(&self) -> Result<Manifest> {
        if !self.repo.join(MANIFEST).is_file() {
            bail!("no {MANIFEST} in {}", self.repo.display());
        }
        Manifest::load(&self.repo)
    }

    /// V15: profiles come from the config verbatim.
    fn selection(&self, m: &Manifest) -> Result<Selection> {
        m.select(&self.cfg.profiles).with_context(|| {
            format!(
                "in {} (edit with `dots config`)",
                util::config_path(&self.home).display()
            )
        })
    }

    fn link(&self, m: &Manifest, sel: &Selection, opts: LinkOpts) -> Result<LinkResult> {
        let stdin = io::stdin();
        let mut input = stdin.lock();
        let mut out = io::stdout();
        let mut err = io::stderr();
        let mut io = Io {
            interactive: util::stdin_is_tty(),
            input: &mut input,
            out: &mut out,
            err: &mut err,
        };
        Linker::new(&self.home, &self.repo, m, &sel.modules).link(opts, &mut io)
    }

    fn install(&self, m: &Manifest, sel: &Selection, dry: bool) -> Result<()> {
        let plan = install::Plan::collect(m, sel, &self.repo);
        install::run(
            &plan,
            &install::Env::real(),
            &self.repo,
            dry,
            &mut install::RealRunner,
            &mut io::stdout(),
            &mut io::stderr(),
        )
    }
}

/// V22 repo warnings, on stderr.
fn warn_lint(m: &Manifest, repo: &Path) -> usize {
    let w = m.lint(repo);
    for l in &w {
        eprintln!("{}", ui::warn(l));
    }
    w.len()
}

fn read_line() -> Result<String> {
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn confirm(question: &str, default_yes: bool) -> Result<bool> {
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("{} ", ui::ask(&format!("{question} {hint}")));
    io::stdout().flush()?;
    Ok(match read_line()?.as_str() {
        "" => default_yes,
        a => matches!(a, "y" | "Y" | "yes"),
    })
}

fn csv(s: &str) -> Vec<String> {
    s.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// `base` plus `extra`, without duplicates, in order.
fn merge_profiles(mut base: Vec<String>, extra: Vec<String>) -> Vec<String> {
    for p in extra {
        if !base.contains(&p) {
            base.push(p);
        }
    }
    base
}

fn print_link(res: &LinkResult) {
    println!("{}", ui::done(&res.summary()));
    for l in res.lines() {
        println!("{l}");
    }
}

/// Dry run: what a link run would change, conflicts with their diff.
fn print_link_preview(res: &LinkResult) {
    let lines = res.lines();
    if lines.is_empty() && res.conflicts.is_empty() {
        println!(
            "  {}",
            util::dim(&format!("{}, nothing to link", res.summary()))
        );
    }
    for l in lines {
        println!("{l}");
    }
    for c in &res.conflicts {
        eprintln!("{c}");
    }
    if res.counts.conflict > 0 {
        eprintln!(
            "  {}",
            util::dim("decide with `dots link` in a terminal, or --on-conflict adopt|restore")
        );
    }
}

// ---------------------------------------------------------------- commands

pub struct SyncOpts {
    pub dry: bool,
    pub yes: bool,
    pub message: Option<String>,
    pub on_conflict: OnConflict,
}

pub fn cmd_sync(app: &App, a: &SyncOpts) -> Result<()> {
    let git = Git::new(&app.repo);
    let is_repo = git.is_repo();
    let opts = LinkOpts {
        dry: a.dry,
        on_conflict: a.on_conflict,
    };

    if a.dry {
        let m = app.manifest()?;
        warn_lint(&m, &app.repo);
        let sel = app.selection(&m)?;
        println!("Dry run · nothing changed");
        if is_repo && let Some(up) = git.upstream() {
            println!("  ↓ would pull from {up}");
        }
        print_link_preview(&app.link(&m, &sel, opts)?);
        if is_repo {
            let n = git.status_short()?.lines().count();
            if n > 0 {
                println!("  ↑ {} to commit", ui::count(n, "file", "files"));
            }
        }
        return Ok(());
    }

    let pull = if is_repo { git.pull()? } else { None };
    let pulled = pull.as_ref().map_or(0, |p| p.commits);
    for n in pull.iter().flat_map(|p| &p.notes) {
        eprintln!("{}", ui::warn(&format!("git: {n}")));
    }
    if pulled > 0 {
        println!(
            "{}",
            ui::done(&format!(
                "Pulled {}",
                ui::count(pulled, "commit", "commits")
            ))
        );
    }
    // Load after pull: the manifest may have changed upstream.
    let m = app.manifest()?;
    warn_lint(&m, &app.repo);
    let sel = app.selection(&m)?;
    let res = app.link(&m, &sel, opts)?;
    // Report applied link changes before git can fail.
    if res.changed() || !is_repo {
        print_link(&res);
    }
    if !is_repo {
        return Ok(());
    }
    let msg = a.message.clone().unwrap_or_else(git::default_message);
    let commit = git.commit_all(&msg)?;
    let ahead = if git.has_remote() { git.ahead()? } else { 0 };

    if pulled == 0 && !res.changed() && commit.is_none() && ahead == 0 {
        println!("{}", ui::done(&format!("Up to date · {}", res.summary())));
        for l in res.lines() {
            println!("{l}");
        }
        return Ok(());
    }
    if !res.changed() {
        print_link(&res);
    }
    match commit {
        Some(st) => {
            println!(
                "{}",
                ui::done(&format!(
                    "Committed {} (+{} −{})",
                    ui::count(st.files, "file", "files"),
                    st.insertions,
                    st.deletions
                ))
            );
            if ui::verbose() {
                print!("{}", ui::indent(&git.last_commit_stat()?));
            }
        }
        None if pulled > 0 || res.changed() => println!("{}", ui::done("Nothing to commit")),
        None => {}
    }
    if ahead == 0 {
        return Ok(());
    }
    let target = git.push_target().unwrap_or_else(|| "the remote".into());
    let commits = ui::count(ahead, "commit", "commits");
    let go = if a.yes {
        true
    } else if util::stdin_is_tty() {
        confirm(&format!("Push {commits} to {target}?"), false)?
    } else {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "Not pushing {commits}: no terminal to ask (use -y)"
            ))
        );
        false
    };
    if go {
        git.push()?;
        println!("{}", ui::done(&format!("Pushed to {target}")));
    }
    Ok(())
}

pub fn cmd_install(app: &App, dry: bool) -> Result<()> {
    if !app.cfg.installs {
        eprintln!(
            "{}",
            ui::warn("installs = false on this machine; running because you asked")
        );
    }
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    warn_lint(&m, &app.repo);
    app.install(&m, &sel, dry)
}

pub fn cmd_status(app: &App) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let git = Git::new(&app.repo);
    let where_ = if git.is_repo() {
        let branch = git.branch().unwrap_or_else(|| "detached".into());
        let sync = match (git.upstream(), git.ahead()?, git.behind()?) {
            (None, _, _) => "no upstream".to_string(),
            (Some(_), 0, 0) => "up to date".to_string(),
            (Some(_), a, 0) => format!("{a} ahead"),
            (Some(_), 0, b) => format!("{b} behind"),
            (Some(_), a, b) => format!("{a} ahead, {b} behind"),
        };
        format!("{branch}, {sync}")
    } else {
        "not a git repo".into()
    };
    println!(
        "{} · {} · {} {}\n",
        git::hostname(),
        Os::current().name(),
        ui::tilde(&app.repo, &app.home),
        util::dim(&format!("({where_})"))
    );

    let row = |k: &str, v: &str| println!("{} {v}", util::dim(&format!("{k:<9}")));
    row("profiles", &app.cfg.profiles.join(", "));
    row("modules", &sel.modules.join(", "));
    if !sel.installs.is_empty() {
        row("installs", &sel.installs.join(", "));
    }
    let plan = install::Plan::collect(&m, &sel, &app.repo);
    if !plan.scripts.is_empty() {
        let names: Vec<String> = plan
            .scripts
            .iter()
            .map(|p| {
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        row("setup", &names.join(", "));
    }

    let st = state::State::load(&app.home)?;
    let l = Linker::new(&app.home, &app.repo, &m, &sel.modules);
    let lp = l.plan(&st)?;
    let counts = lp.counts();
    let hint = if counts.has_pending() && !ui::verbose() {
        format!("      {}", util::dim("dots status -v for details"))
    } else {
        String::new()
    };
    row("links", &format!("{}{hint}", counts.pending()));
    let git_status = if git.is_repo() {
        git.status_short()?
    } else {
        String::new()
    };
    let dirty = git_status.lines().count();
    if dirty > 0 {
        row(
            "git",
            &ui::count(dirty, "uncommitted change", "uncommitted changes"),
        );
    }
    if !app.cfg.installs {
        row("mode", "links only (installs = false)");
    }
    if ui::verbose() {
        row(
            "config",
            &ui::tilde(&util::config_path(&app.home), &app.home),
        );
        let mut lines: Vec<String> = l
            .pending(&lp)
            .iter()
            .map(|(mk, w)| ui::item(*mk, w))
            .collect();
        lines.extend(
            lp.items
                .iter()
                .filter(|i| i.action == linker::Action::Ok)
                .map(|i| ui::item(ui::Mark::Ok, &ui::tilde(&app.home.join(&i.rel), &app.home))),
        );
        if !lines.is_empty() {
            println!("\n{}", util::dim("links"));
            for line in lines {
                println!("{line}");
            }
        }
        if dirty > 0 {
            println!("\n{}", util::dim("uncommitted"));
            print!("{}", ui::indent(&git_status));
        }
    }
    for it in lp
        .items
        .iter()
        .filter(|i| i.action == linker::Action::Conflict)
    {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "{} differs from the repo",
                ui::tilde(&app.home.join(&it.rel), &app.home)
            ))
        );
    }
    for e in &lp.errors {
        eprintln!("{}", ui::fail(e));
    }
    for w in &lp.warnings {
        eprintln!("{}", ui::warn(w));
    }
    warn_lint(&m, &app.repo);
    Ok(())
}

pub fn cmd_init(
    dir: Option<&Path>,
    url: Option<&str>,
    flag_profiles: &[String],
    no_install: bool,
    yes: bool,
    on_conflict: OnConflict,
) -> Result<()> {
    let home = util::home()?;
    let cfg_path = util::config_path(&home);
    if cfg_path.exists() {
        bail!(
            "this machine is already set up ({}); change it with `dots config`",
            cfg_path.display()
        );
    }
    let repo = match dir {
        Some(d) => util::expand_path(d, &home)?,
        None => util::default_repo(&home),
    };

    if let Some(url) = url {
        if repo.exists() && fs::read_dir(&repo)?.next().is_some() {
            bail!("{} already exists and is not empty", repo.display());
        }
        git::clone(url, &repo)?;
        println!(
            "{}",
            ui::done(&format!(
                "Cloned {} to {}",
                short_url(url),
                ui::tilde(&repo, &home)
            ))
        );
    } else if !repo.exists() {
        let base = module_dir(&repo, "base");
        fs::create_dir_all(&base)?;
        Git::new(&repo).init()?;
        fs::write(base.join(".gitkeep"), "")?;
        fs::write(repo.join(MANIFEST), manifest::greenfield_manifest())?;
        fs::write(repo.join("README.md"), manifest::starter_readme())?;
        println!(
            "{}",
            ui::done(&format!(
                "Created {} (git, {MODULES_DIR}/base, {MANIFEST}, README.md)",
                ui::tilde(&repo, &home)
            ))
        );
    } else if !repo.is_dir() {
        bail!("{} exists and is not a directory", repo.display());
    }

    if !repo.join(MANIFEST).exists() {
        let (names, under_modules) = manifest::find_modules(&repo);
        if names.is_empty() {
            bail!(
                "no module folders in {0}. dots links folders in {MODULES_DIR}/ that mirror $HOME, e.g. {MODULES_DIR}/base/.config/fish/config.fish → ~/.config/fish/config.fish. Move your files into one (e.g. `mkdir -p {0}/{MODULES_DIR}/base && git -C {0} mv .zshrc .config {MODULES_DIR}/base/`), then run `dots init` again",
                repo.display()
            );
        }
        let src = manifest::infer_manifest(&names)?;
        if !under_modules {
            move_into_modules(&repo, &names)?;
        }
        util::write_atomic(&repo.join(MANIFEST), src.as_bytes())?;
        println!(
            "{}",
            ui::done(&format!(
                "Wrote {MANIFEST} with one profile per module: {}",
                names.join(", ")
            ))
        );
        println!("\nReview it (and `git status`), then run `dots init` again.");
        return Ok(());
    }

    let m = Manifest::load(&repo)?;
    warn_lint(&m, &repo);
    let interactive = util::stdin_is_tty() && !yes;
    let mut profiles = if flag_profiles.is_empty() {
        m.suggest(Os::current(), &util::has_cmd)
    } else {
        flag_profiles.to_vec()
    };
    if interactive && flag_profiles.is_empty() {
        println!(
            "  {}",
            util::dim(&format!("available: {}", m.profile_names()))
        );
        let q = if profiles.is_empty() {
            "Profiles for this machine ›".to_string()
        } else {
            format!("Profiles: {} · add more? ›", profiles.join(", "))
        };
        print!("{} ", ui::ask(&q));
        io::stdout().flush()?;
        let answer = read_line()?;
        if !answer.is_empty() {
            profiles = merge_profiles(profiles, csv(&answer));
            println!(
                "{}",
                ui::done(&format!("Profiles: {}", profiles.join(", ")))
            );
        }
    }
    if profiles.is_empty() {
        bail!(
            "no profiles selected; pass --profile <name> (available: {})",
            m.profile_names()
        );
    }
    let sel = m.select(&profiles)?;
    let installs = if no_install {
        false
    } else if interactive {
        confirm("Install packages and run setup scripts?", true)?
    } else {
        true
    };

    let app = App {
        home: home.clone(),
        cfg: Config {
            repo: repo.clone(),
            profiles,
            installs,
        },
        repo,
    };
    app.cfg.write(&home)?;

    let res = app
        .link(
            &m,
            &sel,
            LinkOpts {
                dry: false,
                on_conflict,
            },
        )
        .context("linking failed; the machine config is saved, finish with `dots link` then `dots install`")?;
    print_link(&res);
    if installs {
        app.install(&m, &sel, false)?;
    }
    println!(
        "\n{}",
        util::dim(
            "Next: `dots` to sync · `dots status` for an overview · `dots config` to change profiles"
        )
    );
    Ok(())
}

/// Stow-style repo: move top-level module folders into `modules/` (git-aware).
fn move_into_modules(repo: &Path, names: &[String]) -> Result<()> {
    fs::create_dir_all(repo.join(MODULES_DIR))?;
    let git = Some(Git::new(repo)).filter(Git::is_repo);
    for n in names {
        let to = format!("{MODULES_DIR}/{n}");
        let moved = git.as_ref().is_some_and(|g| g.mv(n, &to).is_ok());
        if !moved {
            fs::rename(repo.join(n), repo.join(&to))
                .with_context(|| format!("moving {n}/ to {to}/"))?;
        }
    }
    println!(
        "{}",
        ui::done(&format!("Moved {} into {MODULES_DIR}/", names.join(", ")))
    );
    Ok(())
}

fn validate_config(app: &App) -> Result<()> {
    let m = app.manifest()?;
    app.selection(&m)?;
    Ok(())
}

pub fn cmd_config() -> Result<()> {
    let home = util::home()?;
    let path = util::config_path(&home);
    if !path.exists() {
        return Err(no_config(&home));
    }
    if util::stdin_is_tty() && util::stdout_is_tty() {
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "vi".into());
        let st = Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(&path)
            .status()
            .with_context(|| format!("starting {editor}"))?;
        if !st.success() {
            bail!("{editor} exited with {st}");
        }
    } else {
        println!("{}", util::dim(&format!("# {}", ui::tilde(&path, &home))));
        print!("{}", fs::read_to_string(&path)?);
    }
    let app = App::load(None)?;
    if let Ok(m) = app.manifest() {
        let names = m.profile_names();
        println!("{}", util::dim(&format!("# available profiles: {names}")));
    }
    validate_config(&app)?;
    println!("{}", ui::done("Config is valid"));
    Ok(())
}

pub fn cmd_add_config(app: &App, path: &Path, module: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut out = io::stdout();
    let mut err = io::stderr();
    let mut io = Io {
        interactive: util::stdin_is_tty(),
        input: &mut input,
        out: &mut out,
        err: &mut err,
    };
    // Relative paths resolve against cwd (like any CLI), `~` against $HOME.
    let abs = util::expand_path(path, &app.home).context("resolving path")?;
    Linker::new(&app.home, &app.repo, &m, &sel.modules).add(&abs, module, force, &mut io)
}

pub fn cmd_add_setup(app: &App, name: &str) -> Result<()> {
    let m = app.manifest()?;
    if !m.is_unit(name) {
        let mut known: Vec<&str> = m.all_modules().into_iter().collect();
        known.extend(m.installs.keys().map(String::as_str));
        bail!(
            "`{name}` is neither a module nor an install in {MANIFEST} (known: {})",
            known.join(", ")
        );
    }
    let path = app.repo.join(SETUP_DIR).join(format!("{name}.sh"));
    if path.exists() {
        bail!("{} already exists", path.display());
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, install::SETUP_TEMPLATE)?;
    println!("{}", ui::done(&format!("Created {SETUP_DIR}/{name}.sh")));
    Ok(())
}

pub fn cmd_add_module(app: &App, name: &str, profile: Option<&str>) -> Result<()> {
    let path = app.repo.join(MANIFEST);
    let src = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    // Already listed in a profile: only the folder is missing.
    let listed_in: Vec<String> = Manifest::parse(&src)?
        .profiles
        .into_iter()
        .filter(|(_, p)| p.modules.iter().any(|m| m == name))
        .map(|(n, _)| n)
        .collect();
    if profile.is_none() && !listed_in.is_empty() {
        let dir = module_dir(&app.repo, name);
        if dir.exists() {
            bail!("module {name} already exists ({MODULES_DIR}/{name}/)");
        }
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(".gitkeep"), "")?;
        println!(
            "{}",
            ui::done(&format!(
                "Created {MODULES_DIR}/{name} (in profile {})",
                listed_in.join(", ")
            ))
        );
        println!(
            "  {}",
            util::dim(&format!("next: dots add config <path> -m {name}"))
        );
        return Ok(());
    }
    let out = manifest::add_module_to(&src, name, profile)?;
    let dir = module_dir(&app.repo, name);
    if dir.exists() && !dir.is_dir() {
        bail!("{} exists and is not a folder", dir.display());
    }
    let created = !dir.exists();
    if created {
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(".gitkeep"), "")?;
    }
    util::write_atomic(&path, out.as_bytes())?;
    let p = profile.unwrap_or(name);
    let what = match (created, profile) {
        (true, Some(_)) => format!("Created {MODULES_DIR}/{name} and added it to profile {p}"),
        (false, Some(_)) => format!("Added module {name} to profile {p}"),
        (true, None) => format!("Created {MODULES_DIR}/{name} and profile {p}"),
        (false, None) => format!("Created profile {p} for {MODULES_DIR}/{name}"),
    };
    println!("{}", ui::done(&what));
    if app.cfg.profiles.iter().any(|x| x == p) {
        println!(
            "  {}",
            util::dim(&format!("next: dots add config <path> -m {name}"))
        );
    } else {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "profile {p} is not used on this machine (add it with `dots config`)"
            ))
        );
    }
    Ok(())
}

/// `dots check`: is `dots.toml` valid, which profile uses what, and would
/// linking work on this machine? Read-only; works before `dots init`.
pub fn cmd_check(dir: Option<&Path>) -> Result<()> {
    let home = util::home()?;
    let cfg = Config::load(&home)?;
    let repo = match (dir, &cfg) {
        (Some(d), _) => util::expand_path(d, &home)?,
        (None, Some(c)) => c.repo.clone(),
        (None, None) => util::default_repo(&home),
    };
    let path = repo.join(MANIFEST);
    if !path.is_file() {
        bail!("no {MANIFEST} in {}", ui::tilde(&repo, &home));
    }
    let m = Manifest::load(&repo)?;
    let mine: &[String] = cfg.as_ref().map_or(&[], |c| &c.profiles);
    println!(
        "{}",
        ui::done(&format!(
            "{} is valid · {}, {}, {}",
            ui::tilde(&path, &home),
            ui::count(m.profiles.len(), "profile", "profiles"),
            ui::count(m.all_modules().len(), "module", "modules"),
            ui::count(m.installs.len(), "install", "installs"),
        ))
    );

    let uses = |p: &manifest::Profile| {
        let mut v: Vec<&str> = p.modules.iter().map(String::as_str).collect();
        v.extend(p.installs.iter().map(String::as_str));
        v.join(", ")
    };
    let wn = m
        .profiles
        .keys()
        .map(|k| k.chars().count())
        .max()
        .unwrap_or(0);
    let wu = m
        .profiles
        .values()
        .map(|p| uses(p).chars().count())
        .max()
        .unwrap_or(0);
    for (name, p) in &m.profiles {
        let mark = if mine.contains(name) { "●" } else { " " };
        let when = p.when.as_ref().map_or("by hand".into(), |w| w.describe());
        println!(
            "  {mark} {name:<wn$}  {:<wu$}  {}",
            uses(p),
            util::dim(&when)
        );
    }
    if cfg.is_some() {
        println!("  {}", util::dim("● this machine"));
    }
    warn_lint(&m, &repo);

    let Some(cfg) = cfg else {
        println!(
            "{}",
            util::dim("This machine is not set up yet: `dots init` links it")
        );
        return Ok(());
    };
    let sel = m.select(&cfg.profiles).with_context(|| {
        format!(
            "in {} (edit with `dots config`)",
            util::config_path(&home).display()
        )
    })?;
    let st = state::State::load(&home)?;
    let lp = Linker::new(&home, &repo, &m, &sel.modules).plan(&st)?;
    for it in lp
        .items
        .iter()
        .filter(|i| i.action == linker::Action::Conflict)
    {
        eprintln!(
            "{}",
            ui::warn(&format!(
                "{} differs from the repo; `dots` will ask what to do",
                ui::tilde(&home.join(&it.rel), &home)
            ))
        );
    }
    for w in &lp.warnings {
        eprintln!("{}", ui::warn(w));
    }
    for e in &lp.errors {
        eprintln!("{}", ui::fail(e));
    }
    if !lp.errors.is_empty() {
        bail!(
            "linking on this machine would fail: {} (nothing changed)",
            ui::count(lp.errors.len(), "problem", "problems")
        );
    }
    println!(
        "{}",
        ui::done(&format!(
            "Linking on this machine works · {}",
            lp.counts().pending()
        ))
    );
    Ok(())
}

pub fn cmd_link(app: &App, opts: LinkOpts) -> Result<()> {
    let m = app.manifest()?;
    warn_lint(&m, &app.repo);
    let sel = app.selection(&m)?;
    let res = app.link(&m, &sel, opts)?;
    if opts.dry {
        println!("Dry run · nothing changed");
        print_link_preview(&res);
    } else {
        print_link(&res);
    }
    Ok(())
}

pub fn cmd_unlink(app: &App, dry: bool, copy: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let done = Linker::new(&app.home, &app.repo, &m, &sel.modules).unlink_all(dry, copy)?;
    let links = ui::count(done.len(), "link", "links");
    let msg = match (dry, copy) {
        (true, true) => format!("Dry run · would replace {links} with copies"),
        (true, false) => format!("Dry run · would remove {links}"),
        (false, true) => ui::done(&format!(
            "Replaced {links} with copies · configs keep working without dots"
        )),
        (false, false) => ui::done(&format!("Removed {links}")),
    };
    println!("{msg}");
    let lines: Vec<String> = done.iter().map(|(mk, w)| ui::item(*mk, w)).collect();
    for l in ui::capped(&lines) {
        println!("{l}");
    }
    Ok(())
}

/// `emsrdl/dotfiles` for `git@github.com:emsrdl/dotfiles.git` and https URLs;
/// local paths stay paths.
fn short_url(url: &str) -> String {
    if url.starts_with(['/', '.', '~']) {
        return url.to_string();
    }
    let u = url.trim_end_matches('/').trim_end_matches(".git");
    let parts: Vec<&str> = u.rsplit(['/', ':']).take(2).collect();
    match parts.as_slice() {
        [repo, owner] if !owner.is_empty() => format!("{owner}/{repo}"),
        _ => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{csv, merge_profiles, short_url};

    #[test]
    fn typed_profiles_extend_suggestions() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            merge_profiles(v(&["base", "mac"]), csv("extended, mac base")),
            v(&["base", "mac", "extended"])
        );
        assert_eq!(merge_profiles(v(&[]), csv("base")), v(&["base"]));
    }

    #[test]
    fn short_url_forms() {
        assert_eq!(
            short_url("git@github.com:emsrdl/dotfiles.git"),
            "emsrdl/dotfiles"
        );
        assert_eq!(
            short_url("https://github.com/emsrdl/dotfiles"),
            "emsrdl/dotfiles"
        );
        assert_eq!(short_url("/srv/git/dots.git"), "/srv/git/dots.git");
    }
}
