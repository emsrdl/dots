//! What each command does. `main.rs` only parses arguments and dispatches here.

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::config::Config;
use crate::git::{self, Git};
use crate::install;
use crate::linker::{self, Io, LinkOpts, Linker, OnConflict};
use crate::manifest::{self, MANIFEST, MODULES_DIR, Manifest, SETUP_DIR, Selection, module_dir};
use crate::state;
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

    fn link(&self, m: &Manifest, sel: &Selection, opts: LinkOpts) -> Result<linker::Counts> {
        let stdin = io::stdin();
        let mut input = stdin.lock();
        let mut out = io::stdout();
        let mut io = Io {
            interactive: util::stdin_is_tty(),
            input: &mut input,
            out: &mut out,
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
        )
    }
}

fn heading(s: &str) {
    println!("{}", util::bold(&util::cyan(&format!("==> {s}"))));
}

fn warn_orphan(script: &str) {
    println!(
        "{} {script} never runs: no module or install has that name",
        util::yellow("warning:")
    );
}

fn note(s: &str) {
    println!("{} {s}", util::yellow("note:"));
}

fn read_line() -> Result<String> {
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

fn confirm(question: &str, default_yes: bool) -> Result<bool> {
    print!("{question} [{}] ", if default_yes { "Y/n" } else { "y/N" });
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

// ---------------------------------------------------------------- commands

pub struct SyncOpts {
    pub dry: bool,
    pub yes: bool,
    pub message: Option<String>,
    pub on_conflict: OnConflict,
}

pub fn cmd_sync(app: &App, a: &SyncOpts) -> Result<()> {
    let dry = a.dry;
    let git = Git::new(&app.repo);
    let is_repo = git.is_repo();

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
    let sel = app.selection(&m)?;
    heading("link");
    app.link(
        &m,
        &sel,
        LinkOpts {
            dry,
            on_conflict: a.on_conflict,
        },
    )?;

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
        confirm("Push?", false)?
    } else {
        println!("  non-interactive; not pushing (use -y)");
        false
    };
    if go {
        git.push()?;
    }
    Ok(())
}

pub fn cmd_install(app: &App, dry: bool) -> Result<()> {
    if !app.cfg.installs {
        note("installs = false on this machine; running because you asked");
    }
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    for o in install::orphan_scripts(&m, &app.repo) {
        warn_orphan(&o);
    }
    app.install(&m, &sel, dry)
}

fn list(v: &[String]) -> String {
    if v.is_empty() {
        util::dim("none")
    } else {
        v.join(", ")
    }
}

pub fn cmd_status(app: &App, verbose: bool) -> Result<()> {
    let row = |k: &str, v: &str| println!("{} {v}", util::bold(&format!("{k:<9}")));
    row(
        "config:",
        &util::config_path(&app.home).display().to_string(),
    );
    row("repo:", &app.repo.display().to_string());
    row("os:", Os::current().name());
    row("profiles:", &list(&app.cfg.profiles));
    row(
        "mode:",
        if app.cfg.installs {
            "links + installs"
        } else {
            "links only (installs = false)"
        },
    );
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    row("modules:", &util::green(&list(&sel.modules)));
    row("installs:", &list(&sel.installs));
    let scripts: Vec<String> = install::Plan::collect(&m, &sel, &app.repo)
        .scripts
        .iter()
        .map(|p| p.strip_prefix(&app.repo).unwrap_or(p).display().to_string())
        .collect();
    row("setup:", &list(&scripts));
    for o in install::orphan_scripts(&m, &app.repo) {
        warn_orphan(&o);
    }

    let st = state::State::load(&app.home)?;
    let l = Linker::new(&app.home, &app.repo, &m, &sel.modules);
    let plan = l.plan(&st)?;
    let counts = plan.counts();
    row("links:", &counts.to_string());
    l.report(&plan, verbose, &mut io::stdout())?;
    let pending =
        plan.items.iter().any(|i| i.action != linker::Action::Ok) || !plan.unlinks.is_empty();
    if pending && !verbose {
        println!(
            "{}",
            util::dim("          `dots status -v` lists each change; `dots link` applies them")
        );
    }

    let git = Git::new(&app.repo);
    if git.is_repo() {
        let branch = git.branch().unwrap_or_else(|| "(detached)".into());
        let up = git.upstream().unwrap_or_else(|| "no upstream".into());
        row("git:", &format!("{branch} → {up}, {} ahead", git.ahead()?));
        let s = git.status_short()?;
        if !s.trim().is_empty() {
            print!("{s}");
        }
    } else {
        row("git:", "not a git repo");
    }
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
    } else if !repo.exists() {
        let base = module_dir(&repo, "base");
        fs::create_dir_all(&base)?;
        Git::new(&repo).init()?;
        fs::write(base.join(".gitkeep"), "")?;
        fs::write(repo.join(MANIFEST), manifest::greenfield_manifest())?;
        fs::write(repo.join("README.md"), manifest::starter_readme())?;
        println!(
            "created {} (git, {MODULES_DIR}/base/, {MANIFEST}, README.md)",
            repo.display()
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
            "wrote {} with one profile per module: {}",
            repo.join(MANIFEST).display(),
            names.join(", ")
        );
        println!("review it (and `git status`), then run `dots init` again");
        return Ok(());
    }

    let m = Manifest::load(&repo)?;
    let interactive = util::stdin_is_tty() && !yes;
    let mut profiles = if flag_profiles.is_empty() {
        m.suggest(Os::current(), &util::has_cmd)
    } else {
        flag_profiles.to_vec()
    };
    if interactive && flag_profiles.is_empty() {
        println!("available profiles: {}", m.profile_names());
        print!("profiles for this machine [{}]: ", profiles.join(", "));
        io::stdout().flush()?;
        let answer = read_line()?;
        if !answer.is_empty() {
            profiles = csv(&answer);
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
        confirm(
            "Install packages and run setup scripts on this machine?",
            true,
        )?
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
    println!("wrote {}", cfg_path.display());

    heading("link");
    app.link(
        &m,
        &sel,
        LinkOpts {
            dry: false,
            on_conflict,
        },
    )
    .context("linking failed; the machine config is written, finish with `dots link` then `dots install`")?;
    if installs {
        heading("install");
        app.install(&m, &sel, false)?;
    }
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
        println!("moved {n}/ → {to}/");
    }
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
        println!("{}", util::dim(&format!("# {}", path.display())));
        print!("{}", fs::read_to_string(&path)?);
    }
    let app = App::load(None)?;
    if let Ok(m) = app.manifest() {
        let names = m.profile_names();
        println!("{}", util::dim(&format!("# available profiles: {names}")));
    }
    validate_config(&app)?;
    println!("{}", util::green("config ok"));
    Ok(())
}

pub fn cmd_add_config(app: &App, path: &Path, module: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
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
    println!("created {}", path.display());
    Ok(())
}

pub fn cmd_add_module(app: &App, name: &str, profile: Option<&str>) -> Result<()> {
    let path = app.repo.join(MANIFEST);
    let src = fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let out = manifest::add_module_to(&src, name, profile)?;
    let dir = module_dir(&app.repo, name);
    if dir.exists() && !dir.is_dir() {
        bail!("{} exists and is not a folder", dir.display());
    }
    if !dir.exists() {
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(".gitkeep"), "")?;
        println!("created {MODULES_DIR}/{name}/");
    }
    util::write_atomic(&path, out.as_bytes())?;
    let p = profile.unwrap_or(name);
    match profile {
        Some(_) => println!("added module `{name}` to profile `{p}`"),
        None => println!("created profile `{p}` with module `{name}`"),
    }
    if app.cfg.profiles.iter().any(|x| x == p) {
        println!(
            "active on this machine; put files in {MODULES_DIR}/{name}/ or use `dots add config <path> -m {name}`"
        );
    } else {
        note(&format!(
            "profile `{p}` is not used on this machine; add it to `profiles` with `dots config`"
        ));
    }
    Ok(())
}

pub fn cmd_link(app: &App, opts: LinkOpts) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    app.link(&m, &sel, opts).map(|_| ())
}

pub fn cmd_unlink(app: &App, dry: bool, copy: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let n = Linker::new(&app.home, &app.repo, &m, &sel.modules).unlink_all(
        dry,
        copy,
        &mut io::stdout(),
    )?;
    let verb = match (dry, copy) {
        (true, true) => "would replace",
        (true, false) => "would remove",
        (false, true) => "replaced",
        (false, false) => "removed",
    };
    let what = if copy {
        "link(s) with copies"
    } else {
        "link(s)"
    };
    println!("{verb} {n} {what}");
    Ok(())
}
