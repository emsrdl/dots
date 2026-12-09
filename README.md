# dots

A small, transparent dotfiles CLI in Rust: real file-level symlinks from plain folders, profiles per machine, package installs, setup scripts, safe conflict handling, and one-command git sync.

See [SPEC.md](./SPEC.md) for architecture, invariants, and tasks.

## How it works

| What | Where | Purpose |
| --- | --- | --- |
| Modules | `<repo>/<name>/` | Folders mirroring `$HOME`; every file is symlinked |
| Manifest | `<repo>/dots.toml` | Profiles, packages per module/install |
| Setup scripts | `<repo>/setup/<name>.sh` | Anything packages can't do (`apply`, optional `check`) |
| Machine config | `~/.config/dots/config.toml` | Which profiles this machine uses, whether it installs |
| State | `~/.local/state/dots/` | Managed links and backups (tool-owned) |

```toml
# dots.toml
ignore = [".backup"]   # .git, .gitkeep, .DS_Store are always ignored

[profiles.base]
when = "always"                                  # suggested by `dots init`
modules = ["base"]

[profiles.mac]
when = { os = "macos" }
modules = ["mac"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
modules = ["linux", "linux-arch"]

[profiles.desktop]                               # no `when`: chosen by hand
installs = ["hyprland"]

[modules.mac]
brew = ["fish", "neovim", "cask:ghostty"]

[modules.linux-arch]
pacman = ["fish", "neovim"]
mise = ["carapace"]

[installs.hyprland]                              # packages only, no folder
pacman = ["ghostty"]
```

```bash
# setup/mac.sh
check() { [[ "$(dscl . -read ~ UserShell)" == *fish ]]; }
apply() { chsh -s "$(command -v fish)"; }
```

`check` passes → nothing to do. Otherwise `apply` runs, and `check` must pass afterwards.

`when` is only used by `dots init` to suggest profiles; afterwards the machine config decides. Edit it with `dots config`.

## Usage

One command per intent; flags only change how. To do two things, run two commands (`dots && dots install`).

```bash
dots init git@github.com:you/dotfiles.git   # once per machine: clone, pick profiles, link, install
dots init --no-install                      # e.g. work machine: link + sync only

dots                    # daily: pull, link, commit, ask to push (-y: push, --dry: preview)
dots install            # packages + setup scripts (after package changes)
dots link               # links only, no git
dots status [-v]        # what is active, what would change
dots add ~/.config/fish -m base
dots add-setup mac      # create setup/mac.sh
dots unlink [--copy]    # remove the links dots created (--copy: leave real files)
dots config             # edit this machine's config
```

Conflicts: identical files are healed silently; diverging files show a diff and ask `[a]dopt` / `[r]estore` (backup first) / `[s]kip` / `[q]uit` before anything changes.

## Install

Prebuilt binaries for macOS (`aarch64`) and Linux (`x86_64`, `aarch64`) are on the [Releases](https://github.com/emsrdl/dots/releases) page, or:

```bash
cargo install --path .
```

## Development

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
```

Release: `git tag v0.1.0 && git push origin v0.1.0`.

## License

MIT
