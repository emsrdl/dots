//! `dots remove`: the way back from `dots add` (V25). Files leave configs and
//! become regular files in `$HOME` again, or with `delete` go from both (git keeps them).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::{Linker, copy_atomic, prune, prune_below, tilde};
use crate::git::Git;
use crate::manifest::{CONFIGS_DIR, configs_dir};
use crate::state::State;
use crate::ui::{self, Io, Mark};
use crate::util;

#[derive(Debug, Clone, Copy, Default)]
pub struct RemoveOpts<'a> {
    /// Only files of these configs; empty = all active ones.
    pub from: &'a [String],
    pub delete: bool,
    pub dry: bool,
}

struct Entry<'a> {
    configs: &'a str,
    rel: PathBuf,
    src: PathBuf,
}

impl Linker<'_> {
    pub fn remove(&self, path: &Path, opts: RemoveOpts, io: &mut Io) -> Result<()> {
        for name in opts.from {
            if !self.active.contains(name) {
                bail!(
                    "configs `{name}` is not active on this machine (active: {})",
                    self.active.join(", ")
                );
            }
        }
        let abs = util::expand_path(path, self.home)?;
        let rel = match abs.strip_prefix(self.home) {
            Ok(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
            _ => bail!("{} is not inside $HOME; refusing", abs.display()),
        };
        if util::canonicalize_parent(&abs).starts_with(&self.repo_c) {
            bail!(
                "{} is inside the repo; pass its path in $HOME",
                abs.display()
            );
        }

        let entries = self.entries(&rel, opts.from)?;
        if entries.is_empty() {
            if !opts.from.is_empty() {
                bail!(
                    "{} has no files from configs {}",
                    tilde(&rel),
                    opts.from.join(", ")
                );
            }
            if self.is_owned_link(&abs) {
                bail!(
                    "{} is not in this machine's active configs; `dots link` cleans up leftover links",
                    tilde(&rel)
                );
            }
            bail!("{} is not managed by dots", tilde(&rel));
        }
        self.check_linked(&entries, opts.delete)?;

        let mut per_configs: BTreeMap<&str, usize> = BTreeMap::new();
        for e in &entries {
            *per_configs.entry(e.configs).or_default() += 1;
        }
        let several = per_configs.len() > 1;
        let lines: Vec<String> = entries
            .iter()
            .map(|e| {
                let mark = if opts.delete {
                    Mark::Removed
                } else {
                    Mark::Copied
                };
                let from = if several {
                    format!(" {}", ui::dim(&format!("({})", e.configs)))
                } else {
                    String::new()
                };
                ui::item(mark, &format!("{}{from}", tilde(&e.rel)))
            })
            .collect();
        let files = ui::count(entries.len(), "file", "files");
        let sources = per_configs
            .keys()
            .map(|c| format!("{CONFIGS_DIR}/{c}"))
            .collect::<Vec<_>>()
            .join(", ");

        if opts.dry {
            let what = if opts.delete {
                format!("would delete {files} from {sources} and $HOME")
            } else {
                format!("would move {files} from {sources} back into $HOME")
            };
            writeln!(io.out, "Dry run · {what}")?;
            for l in ui::capped(&lines) {
                writeln!(io.out, "{l}")?;
            }
            return Ok(());
        }

        if several && opts.from.is_empty() {
            let list = per_configs
                .iter()
                .map(|(c, n)| format!("{c} ({})", ui::count(*n, "file", "files")))
                .collect::<Vec<_>>()
                .join(", ");
            let msg = format!("{} has files from several configs: {list}", tilde(&rel));
            if !io.interactive {
                bail!("nothing changed: {msg}; choose with --from <CONFIGS>");
            }
            writeln!(io.err, "{}", ui::warn(&msg))?;
            for l in ui::capped(&lines) {
                writeln!(io.err, "{l}")?;
            }
            if !io.confirm("Remove from all of them?", false)? {
                bail!("aborted, nothing changed (choose with --from <CONFIGS>)");
            }
        }

        let mut state = State::load(self.home)?;
        let res = self.remove_files(&entries, opts.delete, &mut state);
        state.save(self.home)?;
        for name in per_configs.keys() {
            self.keep_folder(name)?;
        }
        res?;

        let msg = if opts.delete {
            format!("Deleted {} from {sources} and $HOME ({files})", tilde(&rel))
        } else {
            format!("Moved {} out of {sources} ({files})", tilde(&rel))
        };
        writeln!(io.out, "{}", ui::done(&msg))?;
        if ui::verbose() {
            for l in &lines {
                writeln!(io.out, "{l}")?;
            }
        }
        Ok(())
    }

    /// Files of the active configs (or only `from`) at or below `rel`.
    fn entries(&self, rel: &Path, from: &[String]) -> Result<Vec<Entry<'_>>> {
        let mut out = Vec::new();
        for name in self.active {
            if !from.is_empty() && !from.contains(name) {
                continue;
            }
            let root = configs_dir(self.repo, name);
            for r in self.configs_files(name)?.unwrap_or_default() {
                if r.starts_with(rel) {
                    out.push(Entry {
                        configs: name,
                        src: root.join(&r),
                        rel: r,
                    });
                }
            }
        }
        Ok(out)
    }

    /// Every file must be linked to exactly its repo file: a missing or
    /// replaced one is a decision for `dots link`, not for us to lose. With
    /// `delete`, git must hold the same content, as it is the only way back.
    fn check_linked(&self, entries: &[Entry], delete: bool) -> Result<()> {
        let mut problems = Vec::new();
        for e in entries {
            let dest = util::resolve_link(&self.home.join(&e.rel));
            if dest != Some(util::canonicalize_parent(&e.src)) {
                problems.push(format!(
                    "  {} is not linked to {}; run `dots link` first",
                    tilde(&e.rel),
                    self.repo_label(&e.src)
                ));
            } else if !delete && !e.src.is_file() {
                problems.push(format!(
                    "  {} is not a regular file",
                    self.repo_label(&e.src)
                ));
            }
        }
        problems.extend(self.left_dangling(entries)?);
        if delete && problems.is_empty() {
            let paths: Vec<String> = entries
                .iter()
                .map(|e| {
                    let p = e.src.strip_prefix(self.repo).unwrap_or(&e.src);
                    p.to_string_lossy().into_owned()
                })
                .collect();
            for p in Git::new(self.repo).not_in_head(&paths)? {
                problems.push(format!(
                    "  repo/{p} has uncommitted changes; run `dots` first, or remove it without --delete"
                ));
            }
        }
        if !problems.is_empty() {
            bail!("nothing changed:\n{}", problems.join("\n"));
        }
        Ok(())
    }

    /// Repo links that stay but lead to or through a file that goes, in any
    /// configs: other machines may use the inactive ones.
    fn left_dangling(&self, entries: &[Entry]) -> Result<Vec<String>> {
        const MAX_HOPS: usize = 40;
        let gone: BTreeSet<PathBuf> = entries
            .iter()
            .map(|e| util::canonicalize_parent(&e.src))
            .collect();
        let mut out = Vec::new();
        for name in self.manifest.all_configs() {
            let root = configs_dir(self.repo, name);
            for r in self.configs_files(name)?.unwrap_or_default() {
                let link = root.join(r);
                if gone.contains(&util::canonicalize_parent(&link)) {
                    continue;
                }
                let hops =
                    std::iter::successors(util::resolve_link(&link), |p| util::resolve_link(p));
                if let Some(to) = hops.take(MAX_HOPS).find(|p| gone.contains(p)) {
                    let to = to.strip_prefix(&self.repo_c).unwrap_or(&to);
                    out.push(format!(
                        "  {} links to repo/{}; remove that link first",
                        self.repo_label(&link),
                        to.display()
                    ));
                }
            }
        }
        Ok(out)
    }

    fn remove_files(&self, entries: &[Entry], delete: bool, state: &mut State) -> Result<()> {
        // All copies are on disk before the first repo file goes: repo files
        // may link to each other, and may exist nowhere else.
        if !delete {
            for e in entries {
                copy_atomic(&e.src, &self.home.join(&e.rel))?;
            }
            for e in entries {
                let target = self.home.join(&e.rel);
                File::open(&target)
                    .and_then(|f| f.sync_all())
                    .with_context(|| format!("syncing {}", target.display()))?;
                if let Some(d) = target.parent().and_then(|p| File::open(p).ok()) {
                    let _ = d.sync_all();
                }
            }
        }
        for e in entries {
            let target = self.home.join(&e.rel);
            if delete {
                fs::remove_file(&target)
                    .with_context(|| format!("removing {}", target.display()))?;
                if let Some(p) = target.parent() {
                    prune(p, self.home);
                }
            }
            fs::remove_file(&e.src).with_context(|| format!("removing {}", e.src.display()))?;
            state.managed_links.remove(&e.rel);
            if let Some(p) = e.src.parent() {
                prune_below(p, &[&configs_dir(self.repo, e.configs)]);
            }
        }
        Ok(())
    }

    /// Git drops empty folders, and a missing configs folder stops the other
    /// machines from removing their links (V24): keep an emptied one.
    fn keep_folder(&self, name: &str) -> Result<()> {
        let git = Git::new(self.repo);
        let kept = if git.is_repo() {
            git.keeps(&format!("{CONFIGS_DIR}/{name}"))?
        } else {
            self.configs_files(name)?.is_some_and(|f| !f.is_empty())
        };
        let keep = configs_dir(self.repo, name).join(".gitkeep");
        if !kept && !keep.exists() {
            fs::write(&keep, "").with_context(|| format!("creating {}", keep.display()))?;
        }
        Ok(())
    }
}
