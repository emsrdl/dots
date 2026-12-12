//! `dots check`: is `dots.toml` valid, which profile uses what, and would
//! linking work on this machine?

use std::path::Path;

use anyhow::{Result, bail};

use super::{load_manifest, repo_dir, report_plan, select};
use crate::config::Config;
use crate::linker::Linker;
use crate::manifest::{self, MANIFEST};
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
            "{} is valid · {}, {}, {}",
            ui::tilde(&repo.join(MANIFEST), &home),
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
    let width = |it: &mut dyn Iterator<Item = usize>, head: &str| {
        it.max().unwrap_or(0).max(head.chars().count())
    };
    let wn = width(&mut m.profiles.keys().map(|k| k.chars().count()), "profile");
    let wu = width(
        &mut m.profiles.values().map(|p| uses(p).chars().count()),
        "uses",
    );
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
        ui::dim(&format!(
            "{}{:<wn$}  {:<wu$}  when",
            active("active"),
            "profile",
            "uses"
        ))
    );
    for (name, p) in &m.profiles {
        let mark = if mine.contains(name) { "●" } else { "" };
        let when = p.when.as_ref().map_or("by hand".into(), |w| w.describe());
        println!(
            "  {}{name:<wn$}  {:<wu$}  {}",
            active(mark),
            uses(p),
            ui::dim(&when)
        );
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
    let lp = Linker::new(&home, &repo, &m, &sel.modules).plan(&st)?;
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
