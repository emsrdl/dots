//! `dots install`: packages, then setup scripts.

use anyhow::Result;

use super::App;
use crate::ui;

pub fn cmd_install(app: &App, dry: bool) -> Result<()> {
    if !app.cfg.installs {
        eprintln!(
            "{}",
            ui::warn("installs = false on this machine; running because you asked")
        );
    }
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    app.install(&m, &sel, dry)
}
