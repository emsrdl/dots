//! `dots config`: edit this machine's config, then validate it.

use std::fs;
use std::process::Command;

use anyhow::{Context, Result, bail};

use super::{App, no_config};
use crate::{config, ui, util};

pub fn cmd_config() -> Result<()> {
    let home = util::home()?;
    let path = config::path(&home);
    if !path.exists() {
        return Err(no_config(&home));
    }
    if ui::stdin_is_tty() && ui::stdout_is_tty() {
        let editor = std::env::var("VISUAL")
            .or_else(|_| std::env::var("EDITOR"))
            .unwrap_or_else(|_| "vi".into());
        let st = Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(&path)
            .status()
            .with_context(|| format!("starting {editor}"))?;
        if !st.success() {
            bail!("{editor} exited with {st}");
        }
    } else {
        println!("{}", ui::dim(&format!("# {}", ui::tilde(&path, &home))));
        print!("{}", fs::read_to_string(&path)?);
    }
    let app = App::load(None)?;
    let m = app.manifest()?;
    let names = m.profile_names();
    println!("{}", ui::dim(&format!("# available profiles: {names}")));
    app.selection(&m)?;
    println!("{}", ui::done("Config is valid"));
    Ok(())
}
