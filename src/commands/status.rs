//! `dots status`: overview of this machine.

use anyhow::Result;

use super::{App, report_plan};
use crate::git::{self, Git};
use crate::util::Os;
use crate::{config, install, state, ui};

pub fn cmd_status(app: &App) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let git = Git::new(&app.repo);
    let is_repo = git.is_repo();
    let where_ = if is_repo {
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
        ui::dim(&format!("({where_})"))
    );

    const KEY: usize = 10;
    let row = |k: &str, v: &str| println!("{}{v}", ui::dim(&format!("{k:<KEY$}")));
    // Long lists wrap at commas, continued under the value, not the key.
    let width = ui::cols().map_or(usize::MAX, |c| c.saturating_sub(KEY));
    let list = |k: &str, items: &[String]| {
        for (i, line) in ui::wrap_list(items, width).iter().enumerate() {
            row(if i == 0 { k } else { "" }, line);
        }
    };
    list("profiles", &app.cfg.profiles);
    list("configs", &sel.configs);
    if !sel.packages.is_empty() {
        list("packages", &sel.packages);
    }
    let plan = install::Plan::collect(&m, &sel, &app.repo);
    if !plan.scripts.is_empty() {
        let names: Vec<String> = plan
            .scripts
            .iter()
            .map(|s| install::script_name(s, &app.repo))
            .collect();
        list("setup", &names);
    }

    let st = state::State::load(&app.home)?;
    let l = app.linker(&m, &sel);
    let lp = l.plan(&st)?;
    let counts = lp.counts();
    let hint = if counts.has_pending() && !ui::verbose() {
        format!("      {}", ui::dim("dots status -v for details"))
    } else {
        String::new()
    };
    row("links", &format!("{}{hint}", counts.pending()));
    let git_status = if is_repo {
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
    if let Some(h) = crate::update::hint(&app.home) {
        row("update", &h);
    }
    if ui::verbose() {
        row("config", &ui::tilde(&config::path(&app.home), &app.home));
        let lines = l.preview(&lp).lines();
        if !lines.is_empty() {
            println!("\n{}", ui::dim("links"));
            for line in lines {
                println!("{line}");
            }
        }
        if dirty > 0 {
            println!("\n{}", ui::dim("uncommitted"));
            print!("{}", ui::indent(&git_status));
        }
    }
    report_plan(&lp);
    Ok(())
}
