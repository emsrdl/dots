//! `dots link` and `dots unlink`.

use anyhow::Result;

use super::{App, print_link, print_link_preview};
use crate::linker::LinkOpts;
use crate::ui;

pub fn cmd_link(app: &App, opts: LinkOpts) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let res = app.link(&m, &sel, opts)?;
    if opts.dry {
        println!("Dry run · nothing changed");
        print_link_preview(&res);
    } else {
        print_link(&res);
    }
    Ok(())
}

pub fn cmd_unlink(app: &App, dry: bool, copy: bool) -> Result<()> {
    let m = app.manifest()?;
    let sel = app.selection(&m)?;
    let done = app.linker(&m, &sel).unlink_all(dry, copy)?;
    let links = ui::count(done.len(), "link", "links");
    let msg = match (dry, copy) {
        (true, true) => format!("Dry run · would replace {links} with copies"),
        (true, false) => format!("Dry run · would remove {links}"),
        (false, true) => ui::done(&format!(
            "Replaced {links} with copies · configs keep working without dots"
        )),
        (false, false) => ui::done(&format!("Removed {links}")),
    };
    println!("{msg}");
    let lines: Vec<String> = done.iter().map(|(mk, w)| ui::item(*mk, w)).collect();
    for l in ui::capped(&lines) {
        println!("{l}");
    }
    Ok(())
}
