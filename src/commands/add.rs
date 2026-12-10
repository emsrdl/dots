//! `dots add config|setup|module`: bring things into the repo.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::{App, with_terminal};
use crate::install;
use crate::manifest::{self, MANIFEST, MODULES_DIR, Manifest, SETUP_DIR, module_dir};
use crate::{ui, util};

pub fn cmd_add_config(app: &App, path: &Path, module: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    // Relative paths resolve against cwd (like any CLI), `~` against $HOME.
    let abs = util::expand_path(path, &app.home).context("resolving path")?;
    with_terminal(|io| app.linker(&m, &sel).add(&abs, module, force, io))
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
    let listed_in: Vec<String> = Manifest::parse(&src)?
        .profiles
        .into_iter()
        .filter(|(_, p)| p.modules.iter().any(|m| m == name))
        .map(|(n, _)| n)
        .collect();
    // Already listed in a profile (no --profile): only the folder is missing.
    let edited = if profile.is_none() && !listed_in.is_empty() {
        None
    } else {
        Some(manifest::add_module_to(&src, name, profile)?)
    };
    let dir = module_dir(&app.repo, name);
    if dir.exists() && !dir.is_dir() {
        bail!("{} exists and is not a folder", dir.display());
    }
    let created = !dir.exists();
    if edited.is_none() && !created {
        bail!("module {name} already exists ({MODULES_DIR}/{name}/)");
    }
    if created {
        fs::create_dir_all(&dir)?;
        fs::write(dir.join(".gitkeep"), "")?;
    }
    if let Some(out) = &edited {
        util::write_atomic(&path, out.as_bytes())?;
    }
    let profiles = match (&edited, profile) {
        (None, _) => listed_in,
        (Some(_), p) => vec![p.unwrap_or(name).to_string()],
    };
    let p = profiles.join(", ");
    let what = match (edited.is_some(), created, profile) {
        (false, _, _) => format!("Created {MODULES_DIR}/{name} (in profile {p})"),
        (true, true, Some(_)) => {
            format!("Created {MODULES_DIR}/{name} and added it to profile {p}")
        }
        (true, false, Some(_)) => format!("Added module {name} to profile {p}"),
        (true, true, None) => format!("Created {MODULES_DIR}/{name} and profile {p}"),
        (true, false, None) => format!("Created profile {p} for {MODULES_DIR}/{name}"),
    };
    println!("{}", ui::done(&what));
    if profiles.iter().any(|x| app.cfg.profiles.contains(x)) {
        println!(
            "  {}",
            ui::dim(&format!("next: dots add config <path> -m {name}"))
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
