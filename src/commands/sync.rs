//! `dots`: pull → link → commit → ask to push.

use anyhow::Result;

use super::{App, print_link, print_link_preview, with_terminal};
use crate::git::{self, Git};
use crate::linker::{LinkOpts, OnConflict};
use crate::ui;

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

    let pull = if is_repo {
        let _p = git
            .upstream()
            .map(|up| ui::progress(&format!("Pulling from {up}")));
        git.pull()?
    } else {
        None
    };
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
    let ahead = if git.has_remote() { git.outgoing()? } else { 0 };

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
    } else if ui::stdin_is_tty() {
        let q = format!("Push {commits} to {target}? [y]es [N]o [d]iff");
        loop {
            match with_terminal(|io| io.choose(&q, "yYnNdD", Some('n')))? {
                Some('d' | 'D') => git.show_outgoing()?,
                k => break matches!(k, Some('y' | 'Y')),
            }
        }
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
        let p = ui::progress(&format!("Pushing to {target}"));
        git.push()?;
        drop(p);
        println!("{}", ui::done(&format!("Pushed to {target}")));
    }
    Ok(())
}
