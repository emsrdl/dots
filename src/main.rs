// Modules are wired into the CLI in T7; until then most helpers are unused.
#[allow(dead_code)]
mod git;
#[allow(dead_code)]
mod install;
#[allow(dead_code)]
mod linker;
#[allow(dead_code)]
mod manifest;
#[allow(dead_code)]
mod state;
#[allow(dead_code)]
mod util;

fn main() {
    println!("dots — see SPEC.md");
}
