//! `dots remove <path>`: take a file out of the repo again.

use std::path::Path;

use anyhow::Result;

use super::{App, with_terminal};
use crate::linker::RemoveOpts;

pub fn cmd_remove(app: &App, path: &Path, opts: RemoveOpts) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    with_terminal(|io| app.linker(&m, &sel).remove(path, opts, io))
}
