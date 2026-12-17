//! `dots`: pull → link → ask → commit and push.

use anyhow::Result;
use clap::Args;

use super::{App, Dry, print_link, print_link_preview, with_terminal};
use crate::git::{self, Git};
use crate::linker::{LinkOpts, OnConflict};
use crate::ui::{self, Io};

#[derive(Args, Clone, Default, PartialEq, Eq)]
pub struct SyncArgs {
    #[command(flatten)]
    pub dry: Dry,
    /// Commit and push without asking
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Commit message
    #[arg(short, long)]
    pub message: Option<String>,
    /// What to do with files that differ from the dotfiles repo: prompt, abort, adopt, restore
    #[arg(long, value_enum, default_value_t = OnConflict::Prompt, hide_possible_values = true)]
    pub on_conflict: OnConflict,
}

pub fn cmd_sync(app: &App, a: &SyncArgs) -> Result<()> {
    let git = Git::new(&app.repo);
    let is_repo = git.is_repo();
    let opts = LinkOpts {
        dry: a.dry.dry,
        on_conflict: a.on_conflict,
    };

    if opts.dry {
        let m = app.manifest()?;
        let sel = app.selection(&m)?;
        outln!("Dry run · nothing changed");
        if is_repo && let Some(up) = git.upstream() {
            outln!("  ↓ would pull from {up}");
        }
        print_link_preview(&app.link(&m, &sel, opts)?);
        if is_repo {
            let n = git.uncommitted()?;
            if n > 0 {
                outln!("  ↑ {} to commit", ui::count(n, "file", "files"));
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
        outln!(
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
    let files = git.uncommitted()?;
    let remote = git.has_remote();
    let ahead = if remote { git.outgoing()? } else { 0 };
    let unpushed = ui::count(ahead, "commit", "commits");

    if pulled == 0 && !res.changed() && files == 0 && ahead == 0 {
        outln!("{}", ui::done(&format!("Up to date · {}", res.summary())));
        for l in res.lines() {
            outln!("{l}");
        }
        return Ok(());
    }
    if !res.changed() {
        print_link(&res);
    }

    if files > 0 {
        let n = ui::count(files, "file", "files");
        if !a.yes {
            if !ui::stdin_is_tty() {
                eprintln!(
                    "{}",
                    ui::warn(&format!("Not committing {n}: no terminal to ask (use -y)"))
                );
                return Ok(());
            }
            let earlier = if ahead > 0 {
                format!(", {unpushed} to push")
            } else {
                String::new()
            };
            outln!("  ↑ {n} to commit{earlier}");
            if !with_terminal(|io| ask_commit(io, remote, || git.show_uncommitted()))? {
                let repo = ui::tilde(&app.repo, &app.home);
                outln!("  {}", ui::dim(&format!("not committed, still in {repo}")));
                return Ok(());
            }
        }
        let msg = a.message.clone().unwrap_or_else(git::default_message);
        match git.commit_all(&msg)? {
            Some(st) => {
                outln!(
                    "{}",
                    ui::done(&format!(
                        "Committed {} (+{} −{})",
                        ui::count(st.files, "file", "files"),
                        st.insertions,
                        st.deletions
                    ))
                );
                if ui::verbose() {
                    out!("{}", ui::indent(&git.last_commit_stat()?));
                }
            }
            None => outln!("{}", ui::done("Nothing to commit")),
        }
    } else if ahead == 0 {
        outln!("{}", ui::done("Nothing to commit"));
    } else if !a.yes {
        if !ui::stdin_is_tty() {
            eprintln!(
                "{}",
                ui::warn(&format!(
                    "Not pushing {unpushed}: no terminal to ask (use -y)"
                ))
            );
            return Ok(());
        }
        if !with_terminal(|io| io.confirm(&format!("Push {unpushed}?"), false))? {
            return Ok(());
        }
    }

    if remote && git.outgoing()? > 0 {
        let target = git.push_target().unwrap_or_else(|| "the remote".into());
        let p = ui::progress(&format!("Pushing to {target}"));
        git.push()?;
        drop(p);
        outln!("{}", ui::done(&format!("Pushed to {target}")));
    }
    Ok(())
}

/// One question for commit and push; `d` shows the diff and asks again.
fn ask_commit(io: &mut Io, remote: bool, mut diff: impl FnMut() -> Result<()>) -> Result<bool> {
    let q = if remote {
        "Commit & push? [y/N/d]"
    } else {
        "Commit? [y/N/d]"
    };
    loop {
        match io.choose(q, "yYnNdD", Some('n'))? {
            Some('d' | 'D') => {
                io.forget_question()?;
                diff()?
            }
            k => return Ok(matches!(k, Some('y' | 'Y'))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(mut input: &[u8]) -> (bool, usize) {
        let (mut out, mut err, mut shown) = (Vec::new(), Vec::new(), 0);
        let mut io = Io {
            interactive: true,
            raw: false,
            input: &mut input,
            out: &mut out,
            err: &mut err,
        };
        let yes = ask_commit(&mut io, true, || {
            shown += 1;
            Ok(())
        });
        (yes.unwrap(), shown)
    }

    #[test]
    fn commit_question_defaults_to_no_and_repeats_after_the_diff() {
        assert_eq!(answer(b"y\n"), (true, 0));
        assert_eq!(answer(b"n\n"), (false, 0));
        assert_eq!(answer(b"\n"), (false, 0));
        assert_eq!(answer(b""), (false, 0), "end of input");
        assert_eq!(answer(b"d\nD\ny\n"), (true, 2));
        assert_eq!(answer(b"d\nn\n"), (false, 1));
    }
}
