//! `dots add <path> --to <configs>`: bring an existing file into the repo.

use std::path::Path;

use anyhow::Result;

use super::{App, with_terminal};

pub fn cmd_add(app: &App, path: &Path, to: &str, force: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    with_terminal(|io| app.linker(&m, &sel).add(path, to, force, io))
}
