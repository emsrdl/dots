# Using dots

This repo is managed with [dots](https://github.com/emsrdl/dots). Files in module folders are symlinked into `$HOME`; `dots.toml` says which modules and packages each machine gets.

## Layout

| Path | What it is |
| --- | --- |
| `modules/<name>/` | A folder mirroring `$HOME`: `modules/base/.config/fish/config.fish` → `~/.config/fish/config.fish`. Every file is linked. |
| `dots.toml` | Profiles (which modules/installs a machine gets) and packages per module/install |
| `setup/<name>.sh` | Optional setup script for a module or install |
| `~/.config/dots/config.toml` | This machine's profiles (not in the repo) |

Nothing outside `modules/` is ever linked (`assets/`, `docs/` …).

## Commands

```bash
dots init <repo-url>        # once per machine: clone, pick profiles, link, install
dots                        # daily: pull, link, commit, ask to push (-y: push, --dry: preview)
dots install                # packages + setup scripts (after package changes)
dots link                   # links only, no git
dots status [-v]            # what is active, what would change
dots config                 # edit this machine's profiles

dots add config ~/.config/fish -m base   # move a config into a module and link it
dots add module work --profile mac       # new modules/work/, added to a profile
dots add setup mac                       # create setup/mac.sh

dots unlink [--copy]        # remove dots' links (--copy: leave real files)
```

Flags only change how a command works (`--dry`, `-y`, `-v`). For two things, run two commands: `dots && dots install`.

## dots.toml

```toml
ignore = [".backup"]          # extra globs; .git, .gitkeep, .DS_Store are always ignored

[profiles.base]
when = "always"               # `when` only pre-selects profiles during `dots init`
modules = ["base"]

[profiles.mac]
when = { os = "macos" }       # os: macos | linux | windows; has_cmd: command on PATH
modules = ["mac"]

[profiles.desktop]            # no `when`: chosen by hand
installs = ["hyprland"]

[modules.mac]                 # packages for modules/mac/
brew = ["fish", "cask:ghostty"]

[installs.hyprland]           # packages only, no folder
pacman = ["ghostty"]
```

Package keys: `brew` (`cask:<name>` for casks), `pacman`, `apt`, `mise`. Each tool is installed exactly by the manager it is listed under.

## Setup scripts

`setup/<name>.sh` runs on `dots install` after all packages, for each active module/install with that name:

```bash
check() { [[ "$SHELL" == *fish ]]; }    # optional: exit 0 = already set up, apply is skipped
apply() { chsh -s "$(command -v fish)"; }
```

Without `check`, `apply` runs every time and must be safe to repeat. With `check`, it must pass after `apply`.

## Conflicts

Identical files in `$HOME` are replaced by links silently. Differing files show a diff and ask: `[a]dopt` (take the `$HOME` version into the repo), `[r]estore` (back it up, use the repo version), `[s]kip`, `[q]uit`. Nothing changes until every conflict is decided. Backups go to `~/.local/state/dots/backups/`.
