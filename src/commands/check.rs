//! `dots check`: is `dots.toml` valid, which profile uses what, and would
//! linking work on this machine?

use std::path::Path;

use anyhow::{Result, bail};

use super::{load_manifest, repo_dir, report_plan, select};
use crate::config::Config;
use crate::linker::Linker;
use crate::manifest::MANIFEST;
use crate::{state, ui, util};

/// Read-only; works before `dots init` (then without the linking part).
pub fn cmd_check(dir: Option<&Path>) -> Result<()> {
    let home = util::home()?;
    let cfg = Config::load(&home)?;
    let repo = repo_dir(dir, cfg.as_ref(), &home)?;
    let m = load_manifest(&repo, None)?;
    let mine: &[String] = cfg.as_ref().map_or(&[], |c| &c.profiles);
    println!(
        "{}",
        ui::done(&format!(
            "{} is valid · {}, {}, {}, {}",
            ui::tilde(&repo.join(MANIFEST), &home),
            ui::count(m.profiles.len(), "profile", "profiles"),
            ui::count(m.all_configs().len(), "config folder", "config folders"),
            ui::count(m.packages.len(), "package list", "package lists"),
            ui::count(m.all_setup().len(), "setup script", "setup scripts"),
        ))
    );

    // One row per profile: name, its configs, packages and setup scripts.
    let head = ["profile", "configs", "packages", "setup"].map(String::from);
    let rows: Vec<[String; 4]> = m
        .profiles
        .iter()
        .map(|(name, p)| {
            [
                name.clone(),
                p.configs.join(", "),
                p.packages.join(", "),
                p.setup.join(", "),
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..4)
        .map(|i| {
            rows.iter()
                .chain([&head])
                .map(|r| r[i].chars().count())
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[String; 4]| -> String {
        cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{c:<w$}  "))
            .collect()
    };
    // The `active` column only exists once this machine is set up.
    let active = |cell: &str| {
        if cfg.is_some() {
            format!("{cell:^6}  ")
        } else {
            String::new()
        }
    };
    println!(
        "  {}",
        ui::dim(&format!("{}{}when", active("active"), line(&head)))
    );
    for ((name, p), row) in m.profiles.iter().zip(&rows) {
        let mark = if mine.contains(name) { "●" } else { "" };
        let when = p.when.as_ref().map_or("by hand".into(), |w| w.describe());
        println!("  {}{}{}", active(mark), line(row), ui::dim(&when));
    }

    let Some(cfg) = cfg else {
        println!(
            "{}",
            ui::dim("This machine is not set up yet: `dots init` links it")
        );
        return Ok(());
    };
    let sel = select(&m, &cfg.profiles, &home)?;
    let st = state::State::load(&home)?;
    let lp = Linker::new(&home, &repo, &m, &sel.configs).plan(&st)?;
    report_plan(&lp);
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
