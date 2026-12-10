//! Symlink engine: Plan → Decide → Apply (V2–V7), plus `add` (V11) and `unlink`.
//!
//! - Plan: read-only classification of every target + stale links + hard errors.
//! - Decide: collect every conflict decision up front (V3); abort = untouched disk.
//! - Apply: atomic temp-symlink + `rename` for every link mutation (V4/V5).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use similar::TextDiff;

use crate::manifest::{Ignore, MODULES_DIR, Manifest, module_dir};
use crate::state::{self, State};
use crate::ui::{self, Mark};
use crate::util;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnConflict {
    #[default]
    Prompt,
    Abort,
    Adopt,
    Restore,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Absolute symlink to the right repo file already.
    Ok,
    /// Target missing.
    Create,
    /// Owned symlink that is relative (Stow) or points at another repo path.
    Normalize,
    /// Byte-identical regular file (app replaced our link via atomic write).
    Heal,
    /// Diverging regular file.
    Conflict,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub rel: PathBuf,
    pub src: PathBuf,
    pub action: Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Adopt,
    Restore,
    Skip,
}

#[derive(Debug, Default)]
pub struct Plan {
    pub items: Vec<Item>,
    /// Owned symlinks no longer desired (rel to `$HOME`).
    pub unlinks: Vec<PathBuf>,
    /// State entries that are no longer owned links: drop from state, never touch.
    pub forget: Vec<PathBuf>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub ok: usize,
    pub create: usize,
    pub normalize: usize,
    pub heal: usize,
    pub conflict: usize,
    pub unlink: usize,
    pub errors: usize,
}

impl Counts {
    /// Pending work for `dots status`, e.g. `57 ok · 2 to link · 1 conflict`.
    pub fn pending(&self) -> String {
        let mut v = vec![format!("{} ok", self.ok)];
        for (n, one, many) in [
            (self.create, "to link", "to link"),
            (self.heal, "to heal", "to heal"),
            (self.normalize, "to relink", "to relink"),
            (self.unlink, "to remove", "to remove"),
            (self.conflict, "conflict", "conflicts"),
            (self.errors, "problem", "problems"),
        ] {
            if n > 0 {
                v.push(ui::count(n, one, many));
            }
        }
        v.join(" · ")
    }

    pub fn has_pending(&self) -> bool {
        self.create + self.heal + self.normalize + self.unlink + self.conflict + self.errors > 0
    }
}

/// What a link run did (or, dry, would do).
#[derive(Debug, Default)]
pub struct LinkResult {
    pub counts: Counts,
    /// Links that exist (or would) afterwards.
    pub total: usize,
    pub changes: Vec<(Mark, String)>,
    /// Links that were already right (listed with `-v`).
    pub unchanged: Vec<String>,
    /// Dry run: rendered conflicts (`!` line + diff).
    pub conflicts: Vec<String>,
}

impl LinkResult {
    pub fn changed(&self) -> bool {
        !self.changes.is_empty()
    }

    /// `57 links`, or `Linked 59 files (2 new, 1 healed)`.
    pub fn summary(&self) -> String {
        if !self.changed() {
            return ui::count(self.total, "link", "links");
        }
        let mut parts = Vec::new();
        for (mark, word) in [
            (Mark::New, "new"),
            (Mark::Healed, "healed"),
            (Mark::Relinked, "relinked"),
            (Mark::Removed, "removed"),
            (Mark::Adopted, "adopted"),
            (Mark::Restored, "restored"),
            (Mark::Skipped, "skipped"),
        ] {
            let n = self.changes.iter().filter(|(m, _)| *m == mark).count();
            if n > 0 {
                parts.push(format!("{n} {word}"));
            }
        }
        format!(
            "Linked {} ({})",
            ui::count(self.total, "file", "files"),
            parts.join(", ")
        )
    }

    /// Changed links (capped unless `-v`); with `-v` also every unchanged link.
    pub fn lines(&self) -> Vec<String> {
        let mut all: Vec<String> = self.changes.iter().map(|(m, w)| ui::item(*m, w)).collect();
        if ui::verbose() {
            all.extend(self.unchanged.iter().map(|w| ui::item(Mark::Ok, w)));
        }
        ui::capped(&all)
    }
}

impl Plan {
    pub fn counts(&self) -> Counts {
        let mut c = Counts {
            unlink: self.unlinks.len(),
            errors: self.errors.len(),
            ..Counts::default()
        };
        for it in &self.items {
            match it.action {
                Action::Ok => c.ok += 1,
                Action::Create => c.create += 1,
                Action::Normalize => c.normalize += 1,
                Action::Heal => c.heal += 1,
                Action::Conflict => c.conflict += 1,
            }
        }
        c
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LinkOpts {
    pub dry: bool,
    pub on_conflict: OnConflict,
}

/// Interactive I/O handle: `interactive` = stdin is a TTY. Results go to
/// `out`; warnings, conflicts and prompts to `err` (I.output).
pub struct Io<'a> {
    pub interactive: bool,
    pub input: &'a mut dyn BufRead,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
}

pub struct Linker<'a> {
    home: &'a Path,
    repo: &'a Path,
    manifest: &'a Manifest,
    active: &'a [String],
    ignore: Ignore,
    repo_c: PathBuf,
}

fn tilde(rel: &Path) -> String {
    format!("~/{}", rel.display())
}

impl<'a> Linker<'a> {
    /// `active`: modules selected by this machine's profiles.
    pub fn new(
        home: &'a Path,
        repo: &'a Path,
        manifest: &'a Manifest,
        active: &'a [String],
    ) -> Linker<'a> {
        Linker {
            home,
            repo,
            manifest,
            active,
            ignore: manifest.ignore(),
            repo_c: util::canonicalize_lossy(repo),
        }
    }

    /// V6: a symlink is ours iff it resolves (lexically) inside the repo.
    fn owned(&self, link: &Path) -> bool {
        util::resolve_link(link).is_some_and(|d| d.starts_with(&self.repo_c))
    }

    fn is_owned_link(&self, p: &Path) -> bool {
        fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()) && self.owned(p)
    }

    /// Files of a module, relative to its root. `None` if the dir is missing.
    fn module_files(&self, name: &str) -> Result<Option<Vec<PathBuf>>> {
        let root = module_dir(self.repo, name);
        if !root.is_dir() {
            return Ok(None);
        }
        let mut out = Vec::new();
        walk(&root, Path::new(""), &self.ignore, &mut out)?;
        Ok(Some(out))
    }

    fn inactive(&self) -> Vec<&str> {
        self.manifest
            .all_modules()
            .into_iter()
            .filter(|m| !self.active.iter().any(|a| a == m))
            .collect()
    }

    // ------------------------------------------------------------ plan

    pub fn plan(&self, state: &State) -> Result<Plan> {
        let mut plan = Plan::default();
        let mut desired: BTreeMap<PathBuf, (String, PathBuf)> = BTreeMap::new();
        for name in self.active {
            let Some(files) = self.module_files(name)? else {
                plan.warnings.push(format!(
                    "module `{name}`: folder `{MODULES_DIR}/{name}/` is missing"
                ));
                continue;
            };
            for rel in files {
                if let Some((other, _)) = desired.get(&rel) {
                    plan.errors.push(format!(
                        "{}: provided by both modules `{other}` and `{name}`",
                        tilde(&rel)
                    ));
                    continue;
                }
                let src = module_dir(self.repo, name).join(&rel);
                desired.insert(rel, (name.clone(), src));
            }
        }

        for (rel, (_, src)) in &desired {
            match self.classify(rel, src) {
                Ok(action) => plan.items.push(Item {
                    rel: rel.clone(),
                    src: src.clone(),
                    action,
                }),
                Err(e) => plan.errors.push(e),
            }
        }

        // V7: stale = tracked but no longer desired; on first run (empty
        // state) also consider every inactive module's files.
        let mut stale: BTreeSet<PathBuf> = state
            .managed_links
            .iter()
            .filter(|r| !desired.contains_key(*r))
            .cloned()
            .collect();
        if state.managed_links.is_empty() {
            for name in self.inactive() {
                if let Some(files) = self.module_files(name)? {
                    stale.extend(files.into_iter().filter(|r| !desired.contains_key(r)));
                }
            }
        }
        for rel in stale {
            if self.is_owned_link(&self.home.join(&rel)) {
                plan.unlinks.push(rel);
            } else if state.managed_links.contains(&rel) {
                plan.forget.push(rel);
            }
        }
        Ok(plan)
    }

    fn classify(&self, rel: &Path, src: &Path) -> std::result::Result<Action, String> {
        let show = tilde(rel);
        let target = self.home.join(rel);

        // Ancestors must be real dirs (or foreign dir symlinks) or missing.
        let mut cur = self.home.to_path_buf();
        for c in rel.parent().map(|p| p.components()).into_iter().flatten() {
            cur.push(c);
            let at = tilde(cur.strip_prefix(self.home).unwrap_or(&cur));
            match fs::symlink_metadata(&cur) {
                Err(e) if e.kind() == ErrorKind::NotFound => break,
                Err(e) => return Err(format!("{show}: {at}: {e}")),
                Ok(md) if md.file_type().is_symlink() => {
                    if self.owned(&cur) {
                        return Err(format!(
                            "{show}: ancestor {at} is a folded directory symlink into the repo; remove it and re-run"
                        ));
                    }
                    if !cur.is_dir() {
                        return Err(format!("{show}: ancestor {at} is not a directory"));
                    }
                }
                Ok(md) if md.is_dir() => {}
                Ok(_) => return Err(format!("{show}: ancestor {at} is not a directory")),
            }
        }

        if util::canonicalize_parent(&target).starts_with(&self.repo_c) {
            return Err(format!("{show}: target lies inside the repo"));
        }

        let md = match fs::symlink_metadata(&target) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Action::Create),
            Err(e) => return Err(format!("{show}: {e}")),
            Ok(md) => md,
        };
        let ft = md.file_type();
        if ft.is_symlink() {
            let dest = util::resolve_link(&target);
            if dest.as_deref() == Some(util::canonicalize_parent(src).as_path()) {
                let raw = fs::read_link(&target).ok();
                return Ok(if raw.as_deref() == Some(src) {
                    Action::Ok
                } else {
                    Action::Normalize
                });
            }
            if self.owned(&target) {
                return Ok(Action::Normalize);
            }
            let raw = fs::read_link(&target).unwrap_or_default();
            return Err(format!(
                "{show}: foreign symlink to {} (not created by dots)",
                raw.display()
            ));
        }
        if ft.is_dir() {
            return Err(format!("{show}: is a directory, the repo has a file there"));
        }
        if !ft.is_file() {
            return Err(format!("{show}: is a special file"));
        }
        let home_bytes = fs::read(&target).map_err(|e| format!("{show}: {e}"))?;
        let repo_bytes = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
        Ok(if home_bytes == repo_bytes {
            Action::Heal
        } else {
            Action::Conflict
        })
    }

    // ------------------------------------------------------------ decide

    fn repo_label(&self, src: &Path) -> String {
        format!(
            "repo/{}",
            src.strip_prefix(self.repo).unwrap_or(src).display()
        )
    }

    pub fn diff(&self, it: &Item) -> Result<String> {
        let repo = fs::read(&it.src)?;
        let home = fs::read(self.home.join(&it.rel))?;
        Ok(render_diff(
            &repo,
            &home,
            &self.repo_label(&it.src),
            &tilde(&it.rel),
        ))
    }

    /// V3: every decision is collected before anything is applied.
    pub fn decide(
        &self,
        plan: &Plan,
        mode: OnConflict,
        io: &mut Io,
    ) -> Result<BTreeMap<PathBuf, Choice>> {
        let conflicts: Vec<&Item> = plan
            .items
            .iter()
            .filter(|i| i.action == Action::Conflict)
            .collect();
        let n = conflicts.len();
        let mut choices = BTreeMap::new();
        if n == 0 {
            return Ok(choices);
        }
        let mut all = match mode {
            OnConflict::Adopt => Some(Choice::Adopt),
            OnConflict::Restore => Some(Choice::Restore),
            OnConflict::Abort => bail!(
                "nothing changed: {} from the repo (decide with --on-conflict adopt|restore, or run in a terminal)",
                ui::count(n, "file differs", "files differ")
            ),
            OnConflict::Prompt if !io.interactive => bail!(
                "nothing changed: {} from the repo and there is no terminal to ask (pass --on-conflict adopt|restore|abort)",
                ui::count(n, "file differs", "files differ")
            ),
            OnConflict::Prompt => None,
        };
        for (i, it) in conflicts.iter().enumerate() {
            if let Some(c) = all {
                choices.insert(it.rel.clone(), c);
                continue;
            }
            let of = if n > 1 {
                util::dim(&format!(" ({}/{n})", i + 1))
            } else {
                String::new()
            };
            writeln!(
                io.err,
                "{}{of}",
                ui::warn(&format!("{} differs from the repo", tilde(&it.rel)))
            )?;
            write!(io.err, "{}", ui::indent(&self.diff(it)?))?;
            let choice = loop {
                write!(
                    io.err,
                    "{} ",
                    ui::ask(&format!(
                        "[a]dopt yours  [r]estore repo's  [s]kip  [q]uit  {} ›",
                        util::dim("(uppercase = all)")
                    ))
                )?;
                io.err.flush()?;
                let mut line = String::new();
                if io.input.read_line(&mut line)? == 0 {
                    bail!("aborted, nothing changed");
                }
                let (c, sticky) = match line.trim() {
                    "a" => (Choice::Adopt, false),
                    "r" => (Choice::Restore, false),
                    "s" => (Choice::Skip, false),
                    "A" => (Choice::Adopt, true),
                    "R" => (Choice::Restore, true),
                    "S" => (Choice::Skip, true),
                    "q" | "Q" => bail!("aborted, nothing changed"),
                    _ => continue,
                };
                if sticky {
                    all = Some(c);
                }
                break c;
            };
            choices.insert(it.rel.clone(), choice);
        }
        Ok(choices)
    }

    // ------------------------------------------------------------ apply

    pub fn apply(
        &self,
        plan: &Plan,
        choices: &BTreeMap<PathBuf, Choice>,
        state: &mut State,
        changes: &mut Vec<(Mark, String)>,
    ) -> Result<()> {
        let ts = util::timestamp_compact();
        for it in &plan.items {
            let target = self.home.join(&it.rel);
            let show = tilde(&it.rel);
            match it.action {
                Action::Ok => {}
                Action::Create => {
                    if let Some(p) = target.parent() {
                        fs::create_dir_all(p)
                            .with_context(|| format!("creating {}", p.display()))?;
                    }
                    symlink_atomic(&it.src, &target)?;
                    changes.push((Mark::New, show));
                }
                Action::Normalize => {
                    symlink_atomic(&it.src, &target)?;
                    changes.push((Mark::Relinked, show));
                }
                Action::Heal => {
                    symlink_atomic(&it.src, &target)?;
                    changes.push((Mark::Healed, show));
                }
                Action::Conflict => match choices.get(&it.rel).copied().unwrap_or(Choice::Skip) {
                    Choice::Adopt => {
                        let bytes = fs::read(&target)?;
                        util::write_atomic(&it.src, &bytes)?;
                        symlink_atomic(&it.src, &target)?;
                        changes.push((
                            Mark::Adopted,
                            format!("{show} {}", util::dim("(yours, now in the repo)")),
                        ));
                    }
                    Choice::Restore => {
                        let b = state::backup(self.home, &ts, &it.rel, &target)?;
                        symlink_atomic(&it.src, &target)?;
                        changes.push((
                            Mark::Restored,
                            format!(
                                "{show} {}",
                                util::dim(&format!("(backup: {})", ui::tilde(&b, self.home)))
                            ),
                        ));
                    }
                    Choice::Skip => {
                        state.managed_links.remove(&it.rel);
                        changes.push((Mark::Skipped, show));
                        continue;
                    }
                },
            }
            state.managed_links.insert(it.rel.clone());
        }
        for rel in &plan.unlinks {
            let target = self.home.join(rel);
            fs::remove_file(&target).with_context(|| format!("removing {}", target.display()))?;
            if let Some(p) = target.parent() {
                prune(p, self.home);
            }
            state.managed_links.remove(rel);
            changes.push((Mark::Removed, tilde(rel)));
        }
        for rel in &plan.forget {
            state.managed_links.remove(rel);
        }
        Ok(())
    }

    /// What applying `plan` would change (dry run, `status -v`).
    pub fn pending(&self, plan: &Plan) -> Vec<(Mark, String)> {
        let mut v = Vec::new();
        for it in &plan.items {
            let mark = match it.action {
                Action::Ok | Action::Conflict => continue,
                Action::Create => Mark::New,
                Action::Normalize => Mark::Relinked,
                Action::Heal => Mark::Healed,
            };
            v.push((mark, tilde(&it.rel)));
        }
        v.extend(plan.unlinks.iter().map(|r| (Mark::Removed, tilde(r))));
        v
    }

    /// `nothing changed, 2 problems:` + one line per hard error (V2).
    pub fn problems(plan: &Plan) -> String {
        format!(
            "nothing changed, {}:\n{}",
            ui::count(plan.errors.len(), "problem", "problems"),
            plan.errors
                .iter()
                .map(|e| format!("  {e}"))
                .collect::<Vec<_>>()
                .join("\n")
        )
    }

    /// Full reconcile: Plan → (bail on hard errors, V2) → Decide → Apply.
    /// Prints only warnings and conflict prompts; the caller prints the result.
    pub fn link(&self, opts: LinkOpts, io: &mut Io) -> Result<LinkResult> {
        let mut state = State::load(self.home)?;
        let plan = self.plan(&state)?;
        let counts = plan.counts();
        for w in &plan.warnings {
            eprintln!("{}", ui::warn(w));
        }
        if !plan.errors.is_empty() {
            bail!(Self::problems(&plan));
        }
        let mut res = LinkResult {
            counts,
            total: counts.ok + counts.create + counts.normalize + counts.heal + counts.conflict,
            unchanged: plan
                .items
                .iter()
                .filter(|i| i.action == Action::Ok)
                .map(|i| tilde(&i.rel))
                .collect(),
            ..LinkResult::default()
        };
        if opts.dry {
            res.changes = self.pending(&plan);
            for it in plan.items.iter().filter(|i| i.action == Action::Conflict) {
                res.conflicts.push(format!(
                    "{}\n{}",
                    ui::warn(&format!("{} differs from the repo", tilde(&it.rel))),
                    ui::indent(&self.diff(it)?).trim_end()
                ));
            }
            return Ok(res);
        }
        let choices = self.decide(&plan, opts.on_conflict, io)?;
        let before = state.clone();
        let applied = self.apply(&plan, &choices, &mut state, &mut res.changes);
        if state != before || !util::state_path(self.home).exists() {
            state.save(self.home)?;
        }
        applied?;
        res.total -= res
            .changes
            .iter()
            .filter(|(m, _)| *m == Mark::Skipped)
            .count();
        Ok(res)
    }

    // ------------------------------------------------------------ unlink

    /// Remove the links dots created (tracked in state), prune empty parents,
    /// clear state. With `copy`, each link becomes a regular copy of its repo
    /// file instead (V18). Never touches anything dots did not link (V6, V7).
    pub fn unlink_all(&self, dry: bool, copy: bool) -> Result<Vec<(Mark, String)>> {
        let mut state = State::load(self.home)?;
        let cands = state.managed_links.clone();
        let mut done = Vec::new();
        for rel in &cands {
            let target = self.home.join(rel);
            if !self.is_owned_link(&target) {
                continue;
            }
            let src = util::resolve_link(&target).filter(|s| s.is_file());
            let mark = match (copy, &src) {
                (true, Some(_)) => Mark::Copied,
                _ => Mark::Removed,
            };
            done.push((mark, tilde(rel)));
            if dry {
                continue;
            }
            match (copy, src) {
                (true, Some(src)) => copy_atomic(&src, &target)?,
                _ => {
                    fs::remove_file(&target)
                        .with_context(|| format!("removing {}", target.display()))?;
                    if let Some(p) = target.parent() {
                        prune(p, self.home);
                    }
                }
            }
            state.managed_links.remove(rel);
        }
        if !dry {
            state.managed_links.clear();
            state.save(self.home)?;
        }
        Ok(done)
    }

    // ------------------------------------------------------------ add (V11)

    pub fn add(&self, path: &Path, module: &str, force: bool, io: &mut Io) -> Result<()> {
        if !self.active.iter().any(|a| a == module) {
            bail!(
                "module `{module}` is not active on this machine (active: {}); add it with `dots add module {module} --profile <profile>`",
                if self.active.is_empty() {
                    "none".to_string()
                } else {
                    self.active.join(", ")
                }
            );
        }
        let abs = util::expand_path(path, self.home)?;
        let rel = match abs.strip_prefix(self.home) {
            Ok(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
            _ => bail!("{} is not inside $HOME; refusing", abs.display()),
        };
        if util::canonicalize_parent(&abs).starts_with(&self.repo_c) {
            bail!("{} is inside the repo; refusing", abs.display());
        }
        if abs.starts_with(util::state_dir(self.home)) {
            bail!("{} is dots' own state; refusing", abs.display());
        }
        let md = fs::symlink_metadata(&abs).with_context(|| format!("{}", abs.display()))?;
        if md.file_type().is_symlink() {
            if self.owned(&abs) {
                bail!("{} is already managed by dots", tilde(&rel));
            }
            bail!(
                "{} is a symlink pointing outside the repo; refusing",
                tilde(&rel)
            );
        }

        let mroot = module_dir(self.repo, module);
        let ig = &self.ignore;

        let mut files = Vec::new();
        if md.is_dir() {
            let mut all = Vec::new();
            walk(self.home, &rel, ig, &mut all)?;
            for r in all {
                let p = self.home.join(&r);
                let fmd = fs::symlink_metadata(&p)?;
                if fmd.is_file() {
                    files.push(r);
                } else if fmd.file_type().is_symlink() && self.owned(&p) {
                    // already managed: nothing to do
                } else {
                    writeln!(
                        io.err,
                        "{}",
                        ui::warn(&format!("skipped {} (symlink or special file)", tilde(&r)))
                    )?;
                }
            }
        } else if md.is_file() {
            files.push(rel.clone());
        } else {
            bail!("{} is a special file; refusing", tilde(&rel));
        }
        if !force {
            let local = machine_local()?;
            if md.is_file() && local(&rel) {
                bail!(
                    "{} is a machine-local file (local.* / *.local); keep it out of the repo, or use --force",
                    tilde(&rel)
                );
            }
            for r in files.iter().filter(|r| local(r)) {
                writeln!(
                    io.out,
                    "  {} {} {}",
                    util::dim("kept out:"),
                    tilde(r),
                    util::dim("(machine-local)")
                )?;
            }
            files.retain(|r| !local(r));
        }
        if files.is_empty() {
            bail!("nothing to add under {}", tilde(&rel));
        }

        let collisions: Vec<String> = files
            .iter()
            .filter(|r| fs::symlink_metadata(mroot.join(r)).is_ok())
            .map(|r| format!("  {}", self.repo_label(&mroot.join(r))))
            .collect();
        if !collisions.is_empty() {
            bail!(
                "already present in the repo; refusing:\n{}",
                collisions.join("\n")
            );
        }

        let sus = suspicious(self.home, &files)?;
        if !sus.is_empty() && !force {
            for s in &sus {
                writeln!(io.err, "{}", ui::warn(s))?;
            }
            if !io.interactive {
                bail!(
                    "nothing changed: possible secrets or large files (add --force to add anyway)"
                );
            }
            write!(io.err, "{} ", ui::ask("Add anyway? [y/N]"))?;
            io.err.flush()?;
            let mut line = String::new();
            io.input.read_line(&mut line)?;
            if !matches!(line.trim(), "y" | "Y" | "yes") {
                bail!("aborted, nothing changed");
            }
        }

        let mut state = State::load(self.home)?;
        let res = self.add_files(&files, &mroot, &mut state);
        state.save(self.home)?;
        res?;
        writeln!(
            io.out,
            "{}",
            ui::done(&format!(
                "Moved {} to {}/{module} ({})",
                tilde(&rel),
                MODULES_DIR,
                ui::count(files.len(), "file", "files")
            ))
        )?;
        if ui::verbose() {
            for f in &files {
                writeln!(io.out, "{}", ui::item(Mark::New, &tilde(f)))?;
            }
        }
        Ok(())
    }

    fn add_files(&self, files: &[PathBuf], mroot: &Path, state: &mut State) -> Result<()> {
        for rel in files {
            let src = self.home.join(rel);
            let dest = mroot.join(rel);
            if let Some(p) = dest.parent() {
                fs::create_dir_all(p).with_context(|| format!("creating {}", p.display()))?;
            }
            // copy (keeps mode) then atomically swap the original for a link:
            // a crash in between leaves the original intact.
            fs::copy(&src, &dest)
                .with_context(|| format!("copying {} -> {}", src.display(), dest.display()))?;
            symlink_atomic(&dest, &src)?;
            state.managed_links.insert(rel.clone());
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- helpers

/// Recursive, sorted walk; ignored entries are skipped and ignored dirs never
/// descended (V8). Symlinks are leaves.
fn walk(root: &Path, rel: &Path, ig: &Ignore, out: &mut Vec<PathBuf>) -> Result<()> {
    let dir = root.join(rel);
    let mut entries = fs::read_dir(&dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let r = rel.join(e.file_name());
        if ig.is_ignored(&r) {
            continue;
        }
        if e.file_type()?.is_dir() {
            walk(root, &r, ig, out)?;
        } else {
            out.push(r);
        }
    }
    Ok(())
}

/// Create `target -> src` via a temp symlink in the target dir + `rename`.
fn symlink_atomic(src: &Path, target: &Path) -> Result<()> {
    let dir = target
        .parent()
        .with_context(|| format!("{} has no parent", target.display()))?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.dots-tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(src, &tmp)
        .with_context(|| format!("creating symlink {}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, target) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("replacing {}", target.display()));
    }
    Ok(())
}

/// Replace `target` with a regular copy of `src` (bytes + mode) via temp file + `rename`.
fn copy_atomic(src: &Path, target: &Path) -> Result<()> {
    let dir = target
        .parent()
        .with_context(|| format!("{} has no parent", target.display()))?;
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.dots-tmp.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    let res = fs::copy(src, &tmp)
        .map(|_| ())
        .and_then(|_| fs::rename(&tmp, target));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.with_context(|| format!("copying {} -> {}", src.display(), target.display()))
}

/// Remove empty dirs from `dir` upward; never `$HOME` or `$HOME/.config` (V7).
fn prune(mut dir: &Path, home: &Path) {
    let cfg = home.join(".config");
    while dir.starts_with(home) && dir != home && dir != cfg {
        if fs::remove_dir(dir).is_err() {
            break;
        }
        match dir.parent() {
            Some(p) => dir = p,
            None => break,
        }
    }
}

const SUSPICIOUS: &[&str] = &[
    ".env*",
    "hosts.yml",
    "*.db",
    "*.sqlite",
    "id_rsa*",
    "id_ed25519*",
    "cache",
];
const MAX_SIZE: u64 = 1024 * 1024;

/// File names of per-machine overrides (`~/.gitconfig.local`, `~/.config/fish/local.fish`)
/// that a shared config includes; they must never be moved into the repo.
const MACHINE_LOCAL: &[&str] = &["local.*", "?*.local"];

fn machine_local() -> Result<impl Fn(&Path) -> bool> {
    let pats: Vec<String> = MACHINE_LOCAL.iter().map(|s| s.to_string()).collect();
    let ig = Ignore::new(&pats)?;
    Ok(move |rel: &Path| rel.file_name().is_some_and(|n| ig.is_ignored(Path::new(n))))
}

fn suspicious(home: &Path, files: &[PathBuf]) -> Result<Vec<String>> {
    let pats: Vec<String> = SUSPICIOUS.iter().map(|s| s.to_string()).collect();
    let ig = Ignore::new(&pats)?;
    let mut out = Vec::new();
    for rel in files {
        if ig.is_ignored(rel) {
            out.push(format!("{} looks like a secret or cache file", tilde(rel)));
        }
        let size = fs::metadata(home.join(rel))?.len();
        if size > MAX_SIZE {
            out.push(format!("{} is large ({} KiB)", tilde(rel), size / 1024));
        }
    }
    Ok(out)
}

/// Unified diff repo → home; binary-safe; colored when stdout is a TTY.
pub fn render_diff(repo: &[u8], home: &[u8], repo_label: &str, home_label: &str) -> String {
    let text = match (std::str::from_utf8(repo), std::str::from_utf8(home)) {
        (Ok(a), Ok(b)) if !a.contains('\0') && !b.contains('\0') => Some((a, b)),
        _ => None,
    };
    let Some((a, b)) = text else {
        return format!(
            "Binary files {repo_label} ({} bytes) and {home_label} ({} bytes) differ\n",
            repo.len(),
            home.len()
        );
    };
    let diff = TextDiff::from_lines(a, b)
        .unified_diff()
        .context_radius(3)
        .header(repo_label, home_label)
        .to_string();
    diff.lines()
        .map(|l| {
            let colored = if l.starts_with("+++") || l.starts_with("---") {
                util::bold(l)
            } else if l.starts_with('+') {
                util::green(l)
            } else if l.starts_with('-') {
                util::red(l)
            } else if l.starts_with("@@") {
                util::cyan(l)
            } else {
                l.to_string()
            };
            colored + "\n"
        })
        .collect()
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::MANIFEST;
    use std::os::unix::fs::symlink;

    struct T {
        tmp: tempfile::TempDir,
        home: PathBuf,
        repo: PathBuf,
    }

    fn put(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    fn setup(manifest: &str) -> T {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = home.join(".files");
        put(&repo.join(MANIFEST), manifest);
        T { tmp, home, repo }
    }

    /// Every entry under `root` with link text / file content.
    fn snapshot(root: &Path) -> Vec<String> {
        fn rec(p: &Path, v: &mut Vec<String>) {
            let mut es: Vec<_> = fs::read_dir(p)
                .unwrap()
                .map(|e| e.unwrap().path())
                .collect();
            es.sort();
            for e in es {
                let md = fs::symlink_metadata(&e).unwrap();
                if md.file_type().is_symlink() {
                    v.push(format!(
                        "L {} -> {}",
                        e.display(),
                        fs::read_link(&e).unwrap().display()
                    ));
                } else if md.is_dir() {
                    v.push(format!("D {}", e.display()));
                    rec(&e, v);
                } else {
                    v.push(format!("F {} {:?}", e.display(), fs::read(&e).unwrap()));
                }
            }
        }
        let mut v = Vec::new();
        rec(root, &mut v);
        v
    }

    impl T {
        fn run(
            &self,
            profiles: &[&str],
            opts: LinkOpts,
            input: &str,
            interactive: bool,
        ) -> (Result<Counts>, String) {
            let m = self.manifest();
            let active = self.active(&m, profiles);
            let l = Linker::new(&self.home, &self.repo, &m, &active);
            let mut out = Vec::new();
            let mut inp = input.as_bytes();
            let mut err = Vec::new();
            let mut io = Io {
                interactive,
                input: &mut inp,
                out: &mut out,
                err: &mut err,
            };
            let r = l.link(opts, &mut io).map(|res| res.counts);
            out.extend(err);
            (r, String::from_utf8(out).unwrap())
        }

        fn link(&self) -> Counts {
            let (r, out) = self.run(&["full"], LinkOpts::default(), "", false);
            r.unwrap_or_else(|e| panic!("{e:#}\n{out}"))
        }

        fn add(&self, path: &str, module: &str, force: bool) -> Result<String> {
            let m = self.manifest();
            let active = self.active(&m, &["full"]);
            let l = Linker::new(&self.home, &self.repo, &m, &active);
            let mut out = Vec::new();
            let mut inp: &[u8] = b"";
            let mut err = Vec::new();
            let mut io = Io {
                interactive: false,
                input: &mut inp,
                out: &mut out,
                err: &mut err,
            };
            l.add(&self.home.join(path), module, force, &mut io)?;
            out.extend(err);
            Ok(String::from_utf8(out).unwrap())
        }

        fn state(&self) -> State {
            State::load(&self.home).unwrap()
        }

        fn manifest(&self) -> Manifest {
            Manifest::parse(&fs::read_to_string(self.repo.join(MANIFEST)).unwrap()).unwrap()
        }

        fn active(&self, m: &Manifest, profiles: &[&str]) -> Vec<String> {
            let p: Vec<String> = profiles.iter().map(|s| s.to_string()).collect();
            m.select(&p).unwrap().modules
        }
    }

    const BASIC: &str = "[profiles.min]\nmodules = [\"base\"]\n[profiles.full]\nmodules = [\"base\", \"extended\"]\n";

    #[test]
    fn creates_absolute_links_then_is_idempotent() {
        let t = setup(BASIC);
        put(&t.repo.join("modules/base/.zshrc"), "z");
        put(&t.repo.join("modules/base/.config/fish/config.fish"), "f");
        let c = t.link();
        assert_eq!(c.create, 2);
        let l = fs::read_link(t.home.join(".config/fish/config.fish")).unwrap();
        assert!(l.is_absolute());
        assert_eq!(l, t.repo.join("modules/base/.config/fish/config.fish"));
        assert_eq!(t.state().managed_links.len(), 2);
        let c = t.link();
        assert_eq!((c.ok, c.create), (2, 0));
    }

    #[test]
    fn normalizes_relative_stow_links() {
        let t = setup(BASIC);
        put(&t.repo.join("modules/base/.config/tmux/tmux.conf"), "t");
        fs::create_dir_all(t.home.join(".config/tmux")).unwrap();
        symlink(
            "../../.files/modules/base/.config/tmux/tmux.conf",
            t.home.join(".config/tmux/tmux.conf"),
        )
        .unwrap();
        assert_eq!(t.link().normalize, 1);
        assert_eq!(
            fs::read_link(t.home.join(".config/tmux/tmux.conf")).unwrap(),
            t.repo.join("modules/base/.config/tmux/tmux.conf")
        );
    }

    #[test]
    fn heals_identical_files_noninteractively() {
        let t = setup(BASIC);
        put(&t.repo.join("modules/base/.gitconfig"), "same");
        put(&t.home.join(".gitconfig"), "same");
        assert_eq!(t.link().heal, 1);
        assert!(
            fs::symlink_metadata(t.home.join(".gitconfig"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    #[test]
    fn hard_errors_abort_before_any_mutation() {
        type Arrange = fn(&T);
        let cases: Vec<(&str, Arrange)> = vec![
            ("foreign symlink", |t: &T| {
                put(&t.repo.join("modules/base/.b"), "b");
                symlink("/etc/hosts", t.home.join(".b")).unwrap();
            }),
            ("provided by both", |t: &T| {
                put(&t.repo.join("modules/base/.dup"), "1");
                put(&t.repo.join("modules/extended/.dup"), "2");
            }),
            ("is a directory", |t: &T| {
                put(&t.repo.join("modules/base/.d"), "x");
                fs::create_dir_all(t.home.join(".d")).unwrap();
            }),
            ("not a directory", |t: &T| {
                put(&t.repo.join("modules/base/.n/inner"), "x");
                put(&t.home.join(".n"), "file");
            }),
            ("folded directory", |t: &T| {
                put(&t.repo.join("modules/base/.config/nvim/init.lua"), "x");
                fs::create_dir_all(t.home.join(".config")).unwrap();
                symlink(
                    t.repo.join("modules/base/.config/nvim"),
                    t.home.join(".config/nvim"),
                )
                .unwrap();
            }),
            ("inside the repo", |t: &T| {
                put(&t.repo.join("modules/base/.files/x"), "x")
            }),
        ];
        for (needle, arrange) in cases {
            let t = setup(BASIC);
            put(&t.repo.join("modules/base/.a"), "a"); // would be created
            arrange(&t);
            let before = snapshot(t.tmp.path());
            let (r, _) = t.run(&["full"], LinkOpts::default(), "", false);
            let e = format!("{:#}", r.expect_err(needle));
            assert!(e.contains(needle), "{needle}: {e}");
            assert_eq!(snapshot(t.tmp.path()), before, "{needle}: disk mutated");
        }
    }

    fn conflicts(t: &T, names: &[&str]) {
        for n in names {
            put(&t.repo.join(format!("modules/base/{n}")), "repo\n");
            put(&t.home.join(n), "home\n");
        }
        put(&t.repo.join("modules/base/.new"), "n"); // would be created
    }

    #[test]
    fn conflict_abort_paths_leave_disk_untouched() {
        for (mode, input, interactive) in [
            (OnConflict::Prompt, "", false), // non-TTY
            (OnConflict::Prompt, "", true),  // EOF
            (OnConflict::Prompt, "a\nq\n", true),
            (OnConflict::Abort, "", true),
        ] {
            let t = setup(BASIC);
            conflicts(&t, &[".c1", ".c2"]);
            let before = snapshot(t.tmp.path());
            let opts = LinkOpts {
                dry: false,
                on_conflict: mode,
            };
            let (r, _) = t.run(&["full"], opts, input, interactive);
            assert!(r.is_err(), "{mode:?} {input:?}");
            assert_eq!(snapshot(t.tmp.path()), before, "{mode:?} {input:?}");
        }
    }

    #[test]
    fn adopt_restore_skip() {
        let t = setup(BASIC);
        conflicts(&t, &[".a", ".r", ".s"]);
        let (r, out) = t.run(&["full"], LinkOpts::default(), "x\na\nr\ns\n", true);
        r.unwrap();
        assert!(out.contains("-repo") && out.contains("+home"), "{out}");
        // adopt: repo takes home content, target is a link
        assert_eq!(
            fs::read_to_string(t.repo.join("modules/base/.a")).unwrap(),
            "home\n"
        );
        assert!(t.home.join(".a").is_symlink());
        // restore: backup holds home content, target links to repo content
        assert_eq!(fs::read_to_string(t.home.join(".r")).unwrap(), "repo\n");
        let backups: Vec<_> = fs::read_dir(util::backups_dir(&t.home)).unwrap().collect();
        assert_eq!(backups.len(), 1);
        let b = backups[0].as_ref().unwrap().path().join(".r");
        assert_eq!(fs::read_to_string(b).unwrap(), "home\n");
        // skip: untouched, not managed
        assert!(!t.home.join(".s").is_symlink());
        assert_eq!(fs::read_to_string(t.home.join(".s")).unwrap(), "home\n");
        let st = t.state();
        assert!(!st.managed_links.contains(Path::new(".s")));
        assert!(st.managed_links.contains(Path::new(".a")));
    }

    #[test]
    fn uppercase_applies_to_all() {
        let t = setup(BASIC);
        conflicts(&t, &[".x", ".y", ".z"]);
        let (r, _) = t.run(&["full"], LinkOpts::default(), "R\n", true);
        r.unwrap();
        for n in [".x", ".y", ".z"] {
            assert_eq!(fs::read_to_string(t.home.join(n)).unwrap(), "repo\n");
        }
    }

    #[test]
    fn on_conflict_adopt_noninteractive() {
        let t = setup(BASIC);
        conflicts(&t, &[".q"]);
        let opts = LinkOpts {
            dry: false,
            on_conflict: OnConflict::Adopt,
        };
        t.run(&["full"], opts, "", false).0.unwrap();
        assert_eq!(
            fs::read_to_string(t.repo.join("modules/base/.q")).unwrap(),
            "home\n"
        );
    }

    #[test]
    fn dry_run_is_read_only() {
        let t = setup(BASIC);
        conflicts(&t, &[".c"]);
        put(&t.repo.join("modules/base/.same"), "s");
        put(&t.home.join(".same"), "s");
        put(&t.repo.join("modules/extended/.ext"), "e");
        t.link_with_input("full", "s\n");
        // now make `.ext` stale and add a relative link to normalize
        put(&t.repo.join("modules/base/.rel"), "r");
        symlink(".files/modules/base/.rel", t.home.join(".rel")).unwrap();
        let before = snapshot(t.tmp.path());
        let opts = LinkOpts {
            dry: true,
            on_conflict: OnConflict::Adopt,
        };
        let (r, out) = t.run(&["min"], opts, "", false);
        let c = r.unwrap();
        assert_eq!((c.unlink, c.normalize, c.conflict), (1, 1, 1), "{out}");
        assert_eq!(snapshot(t.tmp.path()), before);
    }

    impl T {
        fn link_with_input(&self, profile: &str, input: &str) {
            let (r, out) = self.run(&[profile], LinkOpts::default(), input, true);
            r.unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        }
    }

    #[test]
    fn stale_unlink_prunes_but_keeps_config() {
        let t = setup(BASIC);
        put(&t.repo.join("modules/extended/.config/a/b/f"), "f");
        put(&t.repo.join("modules/extended/.config/other/keep"), "k");
        put(&t.home.join(".config/other/mine"), "m");
        t.link();
        assert!(t.home.join(".config/a/b/f").is_symlink());
        let (r, _) = t.run(&["min"], LinkOpts::default(), "", false);
        assert_eq!(r.unwrap().unlink, 2);
        assert!(!t.home.join(".config/a").exists());
        assert!(t.home.join(".config").is_dir());
        assert!(t.home.join(".config/other/mine").exists());
        assert!(t.state().managed_links.is_empty());
    }

    #[test]
    fn never_deletes_foreign_links() {
        let t = setup(BASIC);
        put(&t.repo.join("modules/base/.ok"), "o");
        t.link();
        // a tracked path that has since become a foreign link / regular file
        let mut st = t.state();
        st.managed_links.insert(".foreign".into());
        st.managed_links.insert(".plain".into());
        st.save(&t.home).unwrap();
        symlink("/etc/hosts", t.home.join(".foreign")).unwrap();
        put(&t.home.join(".plain"), "p");
        t.link();
        assert!(t.home.join(".foreign").is_symlink());
        assert!(t.home.join(".plain").is_file());
        assert!(!t.state().managed_links.contains(Path::new(".foreign")));

        // `dots unlink` also only touches owned links
        let m = t.manifest();
        let active = t.active(&m, &["full"]);
        let l = Linker::new(&t.home, &t.repo, &m, &active);
        assert_eq!(l.unlink_all(false, false).unwrap().len(), 1);
        assert!(!t.home.join(".ok").exists());
        assert!(t.home.join(".foreign").is_symlink());
        assert!(t.home.join(".plain").is_file());
    }

    #[test]
    fn first_run_unlinks_inactive_modules() {
        let t =
            setup("[profiles.full]\nmodules = [\"base\"]\n[profiles.off]\nmodules = [\"off\"]\n");
        put(&t.repo.join("modules/off/.offrc"), "x");
        symlink(".files/modules/off/.offrc", t.home.join(".offrc")).unwrap();
        assert_eq!(t.link().unlink, 1);
        assert!(!t.home.join(".offrc").exists());
    }

    #[test]
    fn ignore_globs_are_respected() {
        let t =
            setup("ignore = [\"README.md\", \"skip\"]\n[profiles.full]\nmodules = [\"base\"]\n");
        put(&t.repo.join("modules/base/README.md"), "r");
        put(&t.repo.join("modules/base/.DS_Store"), "d");
        put(&t.repo.join("modules/base/.config/skip/x"), "x");
        put(&t.repo.join("modules/base/.keep"), "k");
        assert_eq!(t.link().create, 1);
    }

    #[test]
    fn add_moves_into_active_module_only() {
        let t = setup(
            "[profiles.full]\nmodules = [\"base\", \"shell\"]\n[profiles.off]\nmodules = [\"work\"]\n",
        );
        put(&t.home.join(".config/fish/config.fish"), "fish");
        put(&t.home.join(".config/fish/functions/f.fish"), "fn");
        let before = snapshot(t.tmp.path());
        let e = t
            .add(".config/fish", "work", false)
            .unwrap_err()
            .to_string();
        assert!(e.contains("not active"), "{e}");
        assert_eq!(snapshot(t.tmp.path()), before);
        t.add(".config/fish", "shell", false).unwrap();
        let link = t.home.join(".config/fish/functions/f.fish");
        assert!(link.is_symlink());
        assert_eq!(fs::read_to_string(&link).unwrap(), "fn");
        assert_eq!(
            fs::read_link(&link).unwrap(),
            t.repo.join("modules/shell/.config/fish/functions/f.fish")
        );
        assert_eq!(t.state().managed_links.len(), 2);
        // a subsequent link run sees everything as ok
        assert_eq!(t.link().ok, 2);
    }

    #[test]
    fn add_refusals() {
        let t = setup("[profiles.full]\nmodules = [\"base\"]\n");
        put(&t.tmp.path().join("outside"), "o");
        assert!(t.add("../outside", "base", false).is_err());

        put(&t.repo.join("modules/base/.managed"), "m");
        t.link();
        let e = t.add(".managed", "base", false).unwrap_err();
        assert!(e.to_string().contains("already managed"));

        symlink("/etc/hosts", t.home.join(".ext")).unwrap();
        assert!(t.add(".ext", "base", false).is_err());

        put(&t.home.join(".dup"), "home");
        put(&t.repo.join("modules/base/.dup"), "repo");
        let e = t.add(".dup", "base", false).unwrap_err();
        assert!(format!("{e:#}").contains("already present"));
        assert_eq!(fs::read_to_string(t.home.join(".dup")).unwrap(), "home");

        put(&t.home.join(".env.local"), "SECRET=1");
        let before = snapshot(t.tmp.path());
        assert!(t.add(".env.local", "base", false).is_err());
        assert_eq!(snapshot(t.tmp.path()), before);
        t.add(".env.local", "base", true).unwrap();
        assert!(t.home.join(".env.local").is_symlink());

        assert!(t.add(".x", "bad name", false).is_err());
    }

    #[test]
    fn binary_diff_is_safe() {
        let d = render_diff(b"a\0b", b"c", "repo/x", "~/x");
        assert!(d.starts_with("Binary files"));
        let d = render_diff(b"one\ntwo\n", b"one\nthree\n", "repo/x", "~/x");
        assert!(d.contains("-two") && d.contains("+three"));
    }
}
