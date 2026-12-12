//! `dots new configs|packages|setup <name> [--profile <p>]`: create what is
//! missing, list it in a profile; an error only if there is nothing to do.

use std::fs;

use anyhow::{Context, Result, bail};

use super::App;
use crate::install;
use crate::manifest::{
    self, CONFIGS_DIR, Kind, MANIFEST, Manifest, SETUP_DIR, configs_dir, setup_path,
};
use crate::{ui, util};

pub fn cmd_new(app: &App, kind: Kind, name: &str, profile: Option<&str>) -> Result<()> {
    manifest::check_name(kind, name)?;
    let toml = app.repo.join(MANIFEST);
    let src = fs::read_to_string(&toml).with_context(|| format!("reading {}", toml.display()))?;
    // A profile may list `name` before it exists; that is what we repair.
    let m = Manifest::parse_for_repair(&src)?;
    let (what, exists) = match kind {
        Kind::Configs => {
            let dir = configs_dir(&app.repo, name);
            if dir.exists() && !dir.is_dir() {
                bail!("{} exists and is not a folder", dir.display());
            }
            (format!("{CONFIGS_DIR}/{name}/"), dir.exists())
        }
        Kind::Packages => (format!("[packages.{name}]"), m.packages.contains_key(name)),
        Kind::Setup => {
            let path = setup_path(&app.repo, name);
            if path.exists() && !path.is_file() {
                bail!("{} exists and is not a file", path.display());
            }
            (format!("{SETUP_DIR}/{name}.sh"), path.exists())
        }
    };
    let listed_in: Vec<&str> = m
        .profiles
        .iter()
        .filter(|(_, p)| kind.listed(p).iter().any(|n| n == name))
        .map(|(n, _)| n.as_str())
        .collect();
    // A profile that already lists it needs no edit.
    let to_list = profile.filter(|p| !listed_in.contains(p));
    if exists && to_list.is_none() {
        match profile {
            Some(p) => bail!("nothing to do: {what} exists and profile {p} lists it"),
            None => bail!(
                "nothing to do: {what} already exists; list it in a profile with --profile <profile>"
            ),
        }
    }

    // Every edit first (pure), so a bad profile leaves nothing behind.
    let mut out = src.clone();
    if kind == Kind::Packages && !exists {
        out = manifest::add_install(&out, name)?;
    }
    if let Some(p) = to_list {
        out = manifest::list_in_profile(&out, kind, name, p)?;
    }

    match kind {
        Kind::Configs if !exists => {
            let dir = configs_dir(&app.repo, name);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(".gitkeep"), "")?;
        }
        Kind::Setup if !exists => {
            let path = setup_path(&app.repo, name);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&path, install::SETUP_TEMPLATE)?;
        }
        _ => {}
    }
    if out != src {
        util::write_atomic(&toml, out.as_bytes())?;
    }

    let key = kind.key();
    match (exists, to_list) {
        (false, Some(p)) => println!(
            "{}",
            ui::done(&format!("Created {what} and added it to profile {p}"))
        ),
        (_, Some(p)) => println!("{}", ui::done(&format!("Added {what} to profile {p}"))),
        (_, None) if !listed_in.is_empty() => println!(
            "{}",
            ui::done(&format!(
                "Created {what} (in profile {})",
                listed_in.join(", ")
            ))
        ),
        (_, None) => {
            println!("{}", ui::done(&format!("Created {what}")));
            println!(
                "  {}",
                ui::dim(&format!(
                    "next: list it in a profile with `dots new {key} {name} --profile <profile>`"
                ))
            );
        }
    }
    if let Some(p) = profile {
        if !app.cfg.profiles.iter().any(|x| x == p) {
            eprintln!(
                "{}",
                ui::warn(&format!(
                    "profile {p} is not used on this machine (add it with `dots config`)"
                ))
            );
        } else if kind == Kind::Configs {
            println!(
                "  {}",
                ui::dim(&format!("next: dots add <path> --to {name}"))
            );
        }
    }
    Ok(())
}
