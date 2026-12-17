# Reference

## Dotfiles repo layout (your config files)

| Path              | Purpose                                                                      |
| ----------------- | ---------------------------------------------------------------------------- |
| `configs/<name>/` | Mirrors `$HOME`; every file is linked. Nothing outside `configs/` is linked. |
| `dots.toml`       | Profiles and package lists                                                   |
| `setup/<name>.sh` | Setup script; runs when an active profile lists `<name>` under `setup`       |

## dots.toml

```toml
#:schema https://raw.githubusercontent.com/emsrdl/dots/main/schema.json

ignore = [".backup"]                 # extra globs; .git, .gitkeep, .DS_Store always ignored

[profiles.base]
when = "always"                      # suggested on every machine
configs = ["base"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
configs = ["linux-arch"]             # configs/linux-arch/
packages = ["linux-arch"]            # [packages.linux-arch] below
setup = ["linux"]                    # setup/linux.sh

[profiles.full]                      # no `when`: picked by hand
configs = ["extended"]

[packages.linux-arch]
pacman = ["fish", "neovim"]
mise = ["carapace"]                  # GitHub-release tools, no root needed
```

- **Profiles** combine configs, packages and setup scripts; nothing else links them. `when` (`"always"`, or `os` and/or `has_cmd`) only pre-selects profiles during `dots init`; afterwards the machine config decides.
- **Packages**: `brew` (`cask:<name>` for casks, macOS only), `pacman`, `apt`, `mise`, each installed by exactly that manager. `apt-get update` runs first; a failed batch is retried per package and every failure reported; missing managers are skipped.
- **Names** are unique per kind. One name may be configs, packages and a setup script at once; the profile key says which.
- **Editor support**: the `#:schema` line (written by `dots init`) gives completion, hover docs and validation in editors using Taplo, e.g. VS Code with Even Better TOML, Zed, Helix or Neovim with `taplo` LSP.

## Machine config

`~/.config/dots/config.toml`, written once by `dots init`, edited with `dots config`:

```toml
repo = "~/.files"
profiles = ["base", "mac", "full"]
installs = true        # false: link and sync only
```

## Setup scripts

`setup/<name>.sh` runs when an active profile lists it under `setup`, on `dots install` and `dots init` after all packages, from the root of the dotfiles repo, with `DOTS_REPO` and `DOTS_OS` set:

```bash
check() { [[ "$(dscl . -read "$HOME" UserShell)" == *fish ]]; }   # optional: 0 = done
apply() { chsh -s "$(command -v fish)"; }
```

`check` passes → skip (`already set up`). Otherwise `apply` runs (stops at its first failing command) and `check` must pass after (`applied`). Without `check`, `apply` runs every time. A failing script is reported with the reason; one failure never stops the others. A listed script that doesn't exist is reported and fails on `dots install` (`dots new setup <name>` creates it); a script no profile lists is reported too.

## Safety

- Absolute, file-level links; every change is an atomic rename. Missing folders (`~/.config/zed/`) are created; folders in `$HOME` stay real folders, so other files in them are left alone.
- Plan → decide → apply: foreign symlinks, folders in the way, or duplicate files stop everything before the first change; all conflicts are decided before any is applied.
- `[a]dopt` takes the `$HOME` version into the dotfiles repo; `[r]estore` backs it up to `~/.local/state/dots/backups/` (never deleted by dots, see [Backups](guide.md#backups)) and links the repo version; `[s]kip` leaves both; `[q]uit` stops with nothing changed; uppercase applies to all remaining files.
- Identical copies (apps replacing links on save) silently become links again.
- Unneeded links are removed and empty folders pruned, never `~` or `~/.config`. `dots unlink` only touches links dots created.
- `dots remove` only takes files that are linked to the repo; if one is missing or was replaced, nothing changes until `dots link` has settled it. It also refuses a file that another link in `configs/` still points to. `--delete` also refuses files with uncommitted changes, so git can always bring them back.
