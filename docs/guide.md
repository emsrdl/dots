# Guide

## Getting started

**New machine, existing dots repo**

```bash
dots init git@github.com:you/dotfiles.git
```

Clones to `~/.files` (`--dir` to change), suggests profiles from each profile's `when` (type more to add them; `dots config` to remove one later), asks whether this machine installs packages, then links and installs. The URL stays in git as `origin`. Scripted: `dots init <url> --profile base --profile mac -y [--no-install] [--on-conflict restore]`.

**From scratch**

```bash
dots init                                  # ~/.files: git, modules/base/, dots.toml, README.md
dots add config ~/.config/fish -m base     # move a config into the repo, link it back
git -C ~/.files remote add origin git@github.com:you/dotfiles.git
dots -y                                    # commit and push
```

**Coming from GNU Stow** (folders mirroring `$HOME`)

```bash
dots init git@github.com:you/dotfiles.git  # moves folders into modules/ (git mv), proposes dots.toml, stops
$EDITOR ~/.files/dots.toml                 # review, commit the move
dots init                                  # sets up the machine; stow links are taken over
```

**Other layouts** (files at the repo root, chezmoi, bare repos): move files into a module (`git mv .zshrc .config modules/base/`), or start from scratch and pull the real files in with `dots add config`.

## Commands

One command per intent; flags only change how it runs. Two things, two commands: `dots && dots install`.

| Command | What it does |
| --- | --- |
| `dots` | Pull (`--autostash`) → link → commit → ask to push. `-y` push, `-m <msg>` message, `--dry` preview. Never installs. |
| `dots init [url]` | Set up this machine once. `--profile <p>`, `--no-install`, `-y`, `--on-conflict` |
| `dots install` | Packages, then setup scripts. `--dry` |
| `dots link` | Links only, no git. `--dry`, `--on-conflict` |
| `dots status` | Profiles, modules, setup scripts, links, git. `-v` lists pending changes |
| `dots config` | Edit this machine's config, then validate it |
| `dots add config <path> -m <module>` | Move a file/folder from `$HOME` into a module and link it (warns about secrets, large files) |
| `dots add module <name> [--profile <p>]` | Create `modules/<name>/` and add it to a profile (default: new profile `<name>`) |
| `dots add setup <name>` | Create `setup/<name>.sh` from a template |
| `dots unlink [--copy]` | Remove dots' links; `--copy` leaves real files |

`-v` shows everything on any command (every file and link, and the output of git and package managers). `--dir <path>` points any command at another repo. `--on-conflict prompt|abort|adopt|restore` decides differing files without asking.

## Per-machine settings

Configs are the same on every machine; differences go in a local file that the shared config includes and that never enters the repo, e.g. `~/.gitconfig.local` (`[include] path = ~/.gitconfig.local`) or `~/.config/fish/local.fish` (`test -f …; and source …`). dots leaves such files alone, and `dots add config` keeps `local.*` / `*.local` files out of the repo.

## Leaving

`dots unlink --copy` turns every link into a real file, so configs keep working without dots. Coming back, `dots link` turns the identical copies into links again.
