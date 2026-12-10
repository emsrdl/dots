//! `dots completions <shell>`: tab completion generated from the clap definition.

use std::io::{self, Write};

use anyhow::Result;
use clap::{Command, ValueEnum};
use clap_complete::Shell;

pub fn cmd_completions(shell: Shell, cli: &mut Command) -> Result<()> {
    let mut out = io::stdout();
    clap_complete::generate(shell, cli, "dots", &mut out);
    if shell == Shell::Fish {
        // clap's fish script offers no values for positional arguments.
        let shells: Vec<String> = Shell::value_variants()
            .iter()
            .filter_map(|s| s.to_possible_value().map(|v| v.get_name().to_string()))
            .collect();
        writeln!(
            out,
            "complete -c dots -n \"__fish_dots_using_subcommand completions\" -f -a \"{}\"",
            shells.join(" ")
        )?;
    }
    Ok(())
}
