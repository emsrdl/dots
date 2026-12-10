//! `dots add config`: move files from `$HOME` into a module and link them
//! back (V11), refusing machine-local files and confirming likely secrets.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use super::{Linker, symlink_atomic, tilde, walk};
use crate::manifest::{Ignore, MODULES_DIR, module_dir};
use crate::state::{self, State};
use crate::ui::{self, Io, Mark};
use crate::util;

impl Linker<'_> {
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
        if abs.starts_with(state::dir(self.home)) {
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
                    ui::dim("kept out:"),
                    tilde(r),
                    ui::dim("(machine-local)")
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
            if !io.confirm("Add anyway?", false)? {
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
    let ig = Ignore::new(MACHINE_LOCAL)?;
    Ok(move |rel: &Path| rel.file_name().is_some_and(|n| ig.is_ignored(Path::new(n))))
}

fn suspicious(home: &Path, files: &[PathBuf]) -> Result<Vec<String>> {
    let ig = Ignore::new(SUSPICIOUS)?;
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
