# dots

**Your dotfiles as plain folders. One command to keep every machine in sync.**

dots links a git repo of ordinary config files into `$HOME`, one symlink per file. Each machine picks the profiles it needs (`mac`, `arch`, `work` …), dots installs their packages and runs their setup scripts, and a single `dots` pulls, relinks, commits, and pushes.

```console
$ dots
==> pull
==> link
  + link ~/.config/atuin/config.toml
  = heal ~/.config/zed/settings.json
ok 57 · create 1 · normalize 0 · heal 1 · conflicts 0 · unlink 0 · hard errors 0
==> commit
  committed: update: 2026-12-09 21:40 UTC from macbook
==> push (1 commit(s))
 modules/base/.config/fish/config.fish | 2 ++
Push? [y/N] y
```

## Why dots

- **Edit in place.** Your configs are symlinks into the repo, so changing `~/.config/fish/config.fish` *is* changing the repo. No `apply`, no `re-add`, no source/target copies drifting apart.
- **Plain files, no magic.** No templates, no `dot_` renaming, no generated files. A module is a folder that mirrors `$HOME`; you can read the repo on GitHub and know exactly what lands where.
- **Safe by default.** dots plans everything first and changes nothing if anything is off. Differing files show a diff and wait for your decision; restoring keeps a backup; `--dry` never writes. When an app replaces a link with an identical copy (many do on save), dots quietly turns it back into a link.
- **One repo, every machine.** Profiles decide which folders and packages a machine gets. A work laptop can take the same configs without installing anything.
- **Packages and setup included.** `brew` (and casks), `pacman`, `apt`, and `mise` in one manifest, plus small `setup/<name>.sh` scripts with an `apply`/`check` contract for everything else: login shell, macOS defaults, installers.
- **Easy to leave.** `dots unlink --copy` turns every link into a real file. Nothing about your setup is locked in.
- **One static binary.** No Python, Ruby, or Node; macOS and Linux, Apple silicon and Intel.

## How it looks

```
~/.files/
├── dots.toml              profiles, packages
├── modules/               everything in here is linked into $HOME
│   ├── base/.config/fish/config.fish      → ~/.config/fish/config.fish
│   ├── mac/.config/ghostty/config         → ~/.config/ghostty/config
│   └── linux-arch/.config/hypr/…
└── setup/
    └── mac.sh             apply() / check() for things packages can't do
```

```toml
# dots.toml
[profiles.base]
when = "always"
modules = ["base"]

[profiles.mac]
when = { os = "macos" }
modules = ["mac"]

[modules.mac]
brew = ["fish", "neovim", "cask:ghostty"]
```

A new Mac is then one command: `dots init git@github.com:you/dotfiles.git` clones the repo, suggests `base` and `mac`, links everything, and installs the packages.

## Install

```bash
brew install emsrdl/tap/dots
```

Or download a binary from [Releases](https://github.com/emsrdl/dots/releases) (macOS arm64/x86_64, Linux x86_64/arm64, static), or build it: `cargo install --git https://github.com/emsrdl/dots`. Release binaries carry a build provenance attestation: `gh attestation verify dots-*.tar.gz --repo emsrdl/dots`.

## Getting started

**New machine, existing dots repo**

```bash
dots init git@github.com:you/dotfiles.git
```

Clones to `~/.files` (`--dir` to change), suggests profiles from each profile's `when`, asks you to confirm and whether this machine installs packages, then links and installs. Scripted: `dots init <url> --profile base --profile mac -y [--no-install] [--on-conflict restore]`.

**From scratch**

```bash
dots init                                  # ~/.files with git, modules/base/, dots.toml, README.md
dots add config ~/.config/fish -m base     # move a config into the repo and link it back
git -C ~/.files remote add origin git@github.com:you/dotfiles.git
dots -y                                    # commit and push
```

**Coming from GNU Stow** (folders that mirror `$HOME`)

```bash
dots init git@github.com:you/dotfiles.git  # moves the folders into modules/ (git mv), proposes dots.toml, stops
$EDITOR ~/.files/dots.toml                 # review, then commit the move
dots init                                  # sets up the machine; existing stow links are taken over
```

**Other layouts** (files at the repo root, chezmoi, bare repos): move them into a module (`git mv .zshrc .config modules/base/`), or start from scratch and pull the real files in with `dots add config`. `dots init` tells you when it finds no modules.

## Compared to

| | dots | GNU Stow | chezmoi | yadm | dotbot |
| --- | --- | --- | --- | --- | --- |
| Files in `$HOME` | symlinks | symlinks | copies | the repo itself | symlinks |
| Edit, then sync | edit + `dots` | edit + git | edit + `chezmoi re-add`/`apply` | edit + git | edit + git |
| Per-machine selection | profiles | by hand | templates | `##os` suffixes | separate configs |
| Packages / setup | built in | – | scripts | bootstrap script | shell commands |
| Conflict handling | diff + adopt/restore with backup | aborts | diff/merge | git | skips/overwrites |
| Runtime | single binary | Perl | single binary | Bash + git | Python |

dots is deliberately simple: **no templating and no secret encryption.** If one file needs different content per machine, give each machine its own module (`modules/mac/…`, `modules/work/…`) or source a machine-local file (`~/.config/fish/local.fish`). If you need templates or encrypted secrets inside configs, chezmoi is the better fit.

## Commands

One command per intent; flags only change how it runs. To do two things, run two commands: `dots && dots install`.

| Command | What it does |
| --- | --- |
| `dots` | Daily sync: `git pull --autostash` → link → commit → show changes → ask to push. `-y` push without asking, `-m <msg>` message, `--dry` preview. Never installs. |
| `dots init [url]` | Set up this machine once. `--profile <p>` (repeatable), `--no-install`, `-y`, `--on-conflict` |
| `dots install` | Packages, then setup scripts, for this machine's profiles. `--dry` |
| `dots link` | Links only, no git. `--dry`, `--on-conflict` |
| `dots status` | Profiles, modules, setup scripts, link counts, git. `-v` lists each pending change |
| `dots config` | Edit this machine's config in `$EDITOR`, then validate it |
| `dots add config <path> -m <module>` | Move a file or folder from `$HOME` into a module and link it back (warns about secrets and large files) |
| `dots add module <name> [--profile <p>]` | Create `modules/<name>/` and add it to a profile (default: a new profile `<name>`) |
| `dots add setup <name>` | Create `setup/<name>.sh` from a template |
| `dots unlink` | Remove the links dots created. `--copy` leaves real files instead |

`--dir <path>` points any command at another repo. `--on-conflict prompt|abort|adopt|restore` decides differing files without asking.

## Reference

### Repo layout

| Path | Purpose |
| --- | --- |
| `modules/<name>/` | Mirrors `$HOME`; every file is linked. Nothing outside `modules/` is ever linked. |
| `dots.toml` | Profiles, modules' packages, installs |
| `setup/<name>.sh` | Setup script for the module or install `<name>` |

### dots.toml

```toml
ignore = [".backup"]                 # extra globs; .git, .gitkeep, .DS_Store are always ignored

[profiles.base]
when = "always"                      # suggested on every machine
modules = ["base"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
modules = ["linux-arch"]
installs = ["linux"]

[profiles.full]                      # no `when`: picked by hand
modules = ["extended"]

[modules.linux-arch]
pacman = ["fish", "neovim"]
mise = ["carapace"]                  # GitHub-release tools via mise, no root needed

[installs.linux]                     # packages and/or setup/linux.sh, no folder
```

- **Profiles** list modules and installs. `when` (`"always"`, or `os` and/or `has_cmd`) only pre-selects profiles during `dots init`; afterwards the machine config decides, so installing a tool later never changes what a machine gets.
- **Packages**: `brew` (`cask:<name>` for casks, macOS only), `pacman`, `apt`, `mise`. Each tool is installed by exactly the manager it's listed under. `apt-get update` runs first; a failed batch is retried package by package and every failure is reported; missing managers are skipped with a note.
- **Names** are unique: a name is either a module or an install.

### Machine config

`~/.config/dots/config.toml`, written once by `dots init`, then yours (`dots config`):

```toml
repo = "~/.files"
profiles = ["base", "mac", "full"]
installs = true        # false: link and sync only, e.g. a work machine
```

### Setup scripts

`setup/<name>.sh` runs on `dots install` and `dots init`, after all packages, from the repo root, with `DOTS_REPO` and `DOTS_OS` set:

```bash
check() { [[ "$(dscl . -read "$HOME" UserShell)" == *fish ]]; }   # optional: 0 = already done
apply() { chsh -s "$(command -v fish)"; }
```

If `check` passes nothing runs. Otherwise `apply` runs (stopping at its first failing command) and `check` must pass afterwards. Without `check`, `apply` runs every time, so keep it repeatable. Each script reports `ok`, `applied`, or `failed`; one failure never stops the others. Scripts whose name matches no module or install are reported.

### Safety

- Links are absolute and file-level; every change is an atomic rename.
- Plan → decide → apply: foreign symlinks, folders in the way, or two modules providing the same file stop everything before the first change; conflicts are all decided before any is applied.
- `[a]dopt` takes the `$HOME` version into the repo, `[r]estore` backs it up to `~/.local/state/dots/backups/` and links the repo version, `[s]kip` leaves it; uppercase applies to all.
- Links dots no longer needs are removed and empty folders pruned, never `~` or `~/.config`. `dots unlink` only touches links dots created.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development, tests, and how releases work. Design and invariants: [SPEC.md](SPEC.md).

## License

MIT
