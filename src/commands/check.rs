//! `dots check`: is `dots.toml` valid, which profile uses what, and would
//! linking work on this machine?

use std::path::Path;

use anyhow::{Result, bail};

use super::{load_manifest, repo_dir, report_plan, select};
use crate::config::Config;
use crate::linker::Linker;
use crate::manifest::{MANIFEST, Manifest};
use crate::{state, ui, util};

/// Read-only; works before `dots init` (then without the linking part).
pub fn cmd_check(dir: Option<&Path>) -> Result<()> {
    let home = util::home()?;
    let cfg = Config::load(&home)?;
    let repo = repo_dir(dir, cfg.as_ref(), &home)?;
    let m = load_manifest(&repo, None)?;
    let mine: &[String] = cfg.as_ref().map_or(&[], |c| &c.profiles);
    outln!(
        "{}",
        ui::done(&format!(
            "{} is valid",
            ui::tilde(&repo.join(MANIFEST), &home),
        ))
    );

    // Too wide for the terminal: one block per profile instead.
    let lines = table(&m, mine, cfg.is_some());
    match ui::cols() {
        Some(cols) if lines.iter().any(|(w, _)| *w > cols) => {
            for l in blocks(&m, mine, cfg.is_some(), cols) {
                outln!("{l}");
            }
        }
        _ => {
            for (_, l) in lines {
                outln!("{l}");
            }
        }
    }

    let Some(cfg) = cfg else {
        outln!(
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
    outln!(
        "{}",
        ui::done(&format!(
            "Linking on this machine works · {}",
            lp.counts().pending()
        ))
    );
    Ok(())
}

/// One row per profile under column heads: name, its configs, packages and
/// setup scripts. Lists stack one entry per line, so a column is only as wide
/// as its longest single entry. Each line with its width (names are ASCII).
fn table(m: &Manifest, mine: &[String], set_up: bool) -> Vec<(usize, String)> {
    let head = ["profile", "configs", "packages", "setup"].map(|h| vec![h.to_string()]);
    let rows: Vec<[Vec<String>; 4]> = m
        .profiles
        .iter()
        .map(|(name, p)| {
            [
                vec![name.clone()],
                p.configs.clone(),
                p.packages.clone(),
                p.setup.clone(),
            ]
        })
        .collect();
    let widths: Vec<usize> = (0..4)
        .map(|i| {
            rows.iter()
                .chain([&head])
                .flat_map(|r| &r[i])
                .map(String::len)
                .max()
                .unwrap_or(0)
        })
        .collect();
    let line = |cells: &[Vec<String>; 4], k: usize| -> String {
        cells
            .iter()
            .zip(&widths)
            .map(|(c, w)| format!("{:<w$}  ", c.get(k).map_or("", String::as_str)))
            .collect()
    };
    // The `active` column only exists once this machine is set up.
    let active = |cell: &str| {
        if set_up {
            format!("{cell:^6}  ")
        } else {
            String::new()
        }
    };
    let mut out = Vec::new();
    let mut push = |plain: String, tail: &str| {
        let width = plain.chars().count() + tail.len();
        out.push((width, format!("{plain}{}", ui::dim(tail))));
    };
    push(
        String::new(),
        &format!("  {}{}when", active("active"), line(&head, 0)),
    );
    for ((name, p), row) in m.profiles.iter().zip(&rows) {
        let mark = if mine.contains(name) { "●" } else { "" };
        let when = p.when.as_ref().map_or("by hand".into(), |w| w.describe());
        push(format!("  {}{}", active(mark), line(row, 0)), &when);
        let height = row.iter().map(Vec::len).max().unwrap_or(1);
        for k in 1..height {
            let l = format!("  {}{}", active(""), line(row, k));
            push(l.trim_end().to_string(), "");
        }
    }
    out
}

/// The table for narrow terminals: each profile as a block, lists wrapped
/// under their value like in `dots status`. Blank lines around every block.
fn blocks(m: &Manifest, mine: &[String], set_up: bool, cols: usize) -> Vec<String> {
    const KEY: usize = 10;
    let indent = if set_up { 6 } else { 4 };
    let width = cols.saturating_sub(indent + KEY);
    let mut out = vec![String::new()];
    for (name, p) in &m.profiles {
        out.push(match (set_up, mine.contains(name)) {
            (false, _) => format!("  {name}"),
            (true, true) => format!("  ● {name}  {}", ui::dim("active")),
            (true, false) => format!("    {name}"),
        });
        let when = p.when.as_ref().map_or("by hand".into(), |w| w.describe());
        for (key, items) in [
            ("when", &vec![when]),
            ("configs", &p.configs),
            ("packages", &p.packages),
            ("setup", &p.setup),
        ] {
            if items.is_empty() {
                continue;
            }
            for (k, line) in ui::wrap_list(items, width).iter().enumerate() {
                let key = if k == 0 { key } else { "" };
                out.push(format!(
                    "{:indent$}{}{line}",
                    "",
                    ui::dim(&format!("{key:<KEY$}"))
                ));
            }
        }
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = "[profiles.base]\nwhen = \"always\"\nconfigs = [\"base\"]\n\n\
        [profiles.desktop]\nconfigs = [\"base\", \"extended\", \"wm\"]\npackages = [\"hyprland\"]\n\n\
        [packages.hyprland]\n";

    #[test]
    fn table_reports_the_widest_line() {
        let m = Manifest::parse(SRC).unwrap();
        let lines = table(&m, &["base".into()], true);
        let (w, l) = &lines[1];
        assert_eq!(*w, l.chars().count(), "{l}");
        assert!(l.starts_with("    ●     base"), "{l}");
        assert_eq!(lines.len(), 5, "head, base, desktop + 2 stacked configs");
    }

    #[test]
    fn blocks_wrap_lists_under_their_value() {
        let m = Manifest::parse(SRC).unwrap();
        let out = blocks(&m, &["base".into()], true, 30);
        assert_eq!(
            out,
            [
                "",
                "  ● base  active",
                "      when      always",
                "      configs   base",
                "",
                "    desktop",
                "      when      by hand",
                "      configs   base,",
                "                extended, wm",
                "      packages  hyprland",
                "",
            ]
        );
        let out = blocks(&m, &[], false, 30);
        assert_eq!(out[1..3], ["  base", "    when      always"]);
    }
}
