//! `dots add <path> --to <configs>`: bring an existing file into the repo.

use std::path::Path;

use anyhow::{Context, Result};

use super::{App, with_terminal};
use crate::util;

pub fn cmd_add(app: &App, path: &Path, to: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    // Relative paths resolve against cwd (like any CLI), `~` against $HOME.
    let abs = util::expand_path(path, &app.home).context("resolving path")?;
    with_terminal(|io| app.linker(&m, &sel).add(&abs, to, force, io))
}
