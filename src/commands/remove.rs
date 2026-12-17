//! `dots remove <path>`: take a file out of the repo again.

use std::path::Path;

use anyhow::{Context, Result};

use super::{App, with_terminal};
use crate::linker::RemoveOpts;
use crate::util;

pub fn cmd_remove(app: &App, path: &Path, opts: RemoveOpts) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let abs = util::expand_path(path, &app.home).context("resolving path")?;
    with_terminal(|io| app.linker(&m, &sel).remove(&abs, opts, io))
}
