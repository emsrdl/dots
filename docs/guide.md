# Guide

## How it fits together

- A **module** is a folder under `modules/` that mirrors `$HOME`. Every file in it is linked, and it can list packages to install.
- An **install** is packages and/or a setup script without a folder, e.g. system settings.
- A **profile** groups modules and installs, e.g. `base`, `mac`, `work`.
- Each machine picks its profiles, and whether it installs packages, in `dots init`; `dots config` changes that later. Everything else comes from `dots.toml` in your dotfiles repo.

## Getting started

**New machine, existing dotfiles repo**

```bash
dots init git@github.com:you/dotfiles.git
```

Clones to `~/.files` (`--dir` to change it) and keeps the URL as `origin`. dots suggests the profiles whose `when` matches this machine; type more names to add them. It asks whether this machine installs packages, then links and installs. Change the profiles later with `dots config`.

Without questions, e.g. in a script: `dots init <url> --profile base --profile mac -y [--no-install] [--on-conflict restore]`.

**From scratch**

```bash
dots init                                  # ~/.files: git, modules/base/, dots.toml, README.md
dots add config ~/.config/fish -m base     # move a config into ~/.files, link it back
git -C ~/.files remote add origin git@github.com:you/dotfiles.git
dots -y                                    # commit and push
```

**Coming from GNU Stow** (folders mirroring `$HOME`)

```bash
dots init git@github.com:you/dotfiles.git  # moves folders into modules/ (git mv), proposes dots.toml, stops
$EDITOR ~/.files/dots.toml                 # review, commit the move
dots init                                  # sets up the machine
```

Other machines still have stow's links. Remove them there while the old layout is still checked out, then switch:

```bash
cd ~/.files && stow -D --no-folding -t ~ <packages>
git pull && dots init
```

dots would take over stow's links to single files, but stow also links whole folders (`~/.config/fish → .files/base/.config/fish`). dots stops at those before changing anything and names them.

**Other layouts** (files at the top of the dotfiles repo, chezmoi, bare repos): move files into a module (`git mv .zshrc .config modules/base/`), or start from scratch and pull the real files in with `dots add config`.

## Commands

One command per intent; flags only change how it runs. `dots` syncs but never installs packages; to do both, run `dots && dots install`.

| Command | What it does |
| --- | --- |
| `dots` | Pull (`--autostash`) → link → commit → ask to push. `-y` push, `-m <msg>` message, `--dry` preview. Never installs. |
| `dots init [url]` | Set up this machine once. `--profile <p>`, `--no-install`, `-y`, `--on-conflict` |
| `dots install` | Packages, then setup scripts. `--dry` |
| `dots link` | Links only, no git. `--dry`, `--on-conflict` |
| `dots status` | Profiles, modules, setup scripts, links, git, available update. `-v` lists every link and uncommitted file |
| `dots check` | Check `dots.toml`, show which profile uses what, and whether linking works here (changes nothing) |
| `dots config` | Edit this machine's config, then validate it |
| `dots add config <path> -m <module>` | Move a file/folder from `$HOME` into a module and link it (warns about secrets, large files) |
| `dots add module <name> [--profile <p>]` | Create `modules/<name>/` and add it to a profile (default: new profile `<name>`) |
| `dots add setup <name>` | Create `setup/<name>.sh` from a template |
| `dots unlink [--copy]` | Remove dots' links; `--copy` leaves real files |
| `dots self-update` | Update dots to the latest release (installed with `install.sh` or from Releases) |
| `dots completions <shell>` | Tab completion script for fish, zsh, bash, elvish or powershell (Homebrew installs it) |

`-v` shows everything on any command (every file and link, and the output of git and package managers). `--dir <path>` points any command at another dotfiles repo. `--on-conflict prompt|abort|adopt|restore` decides differing files without asking.

## Changing dots.toml

There is no separate apply step: `dots` reads `dots.toml` on every run, links new files of active modules and removes links of modules no longer active, here and on every other machine at its next `dots`. Packages and setup scripts follow with `dots install`. Which profiles a machine uses lives in its own config (`dots config`).

A new module:

```bash
dots add module foo --profile base         # modules/foo/ + listed in profile base
dots add config ~/.config/foo -m foo       # move the config in, link it back
dots                                       # commit, push
```

`dots check` tells you whether `dots.toml` is valid and linking would work, before anything changes. dots warns about a module or install that no profile uses, a profile module without a folder (create `modules/foo/` or run `dots add module foo`), and a setup script whose name matches nothing.

## Per-machine settings

Configs are the same on every machine; differences go in a local file that the shared config includes and that never enters the dotfiles repo, e.g. `~/.gitconfig.local` (`[include] path = ~/.gitconfig.local`) or `~/.config/fish/local.fish` (`test -f …; and source …`). dots leaves such files alone, and `dots add config` keeps `local.*` / `*.local` files out of the repo.

## Shell completion

Homebrew sets it up. Otherwise:

```bash
mkdir -p ~/.config/fish/completions && dots completions fish > ~/.config/fish/completions/dots.fish
mkdir -p ~/.zfunc && dots completions zsh > ~/.zfunc/_dots   # and fpath=(~/.zfunc $fpath) before compinit
mkdir -p ~/.local/share/bash-completion/completions && dots completions bash > ~/.local/share/bash-completion/completions/dots
```

The bash line needs the `bash-completion` package; without it, add `eval "$(dots completions bash)"` to `~/.bashrc`.

## Updating

`dots self-update` downloads the latest release, checks it against `SHA256SUMS` and that it runs, then replaces the binary in one step; any failure leaves the old one in place. Installed with Homebrew or cargo, it only tells you the right command (`brew upgrade dots`). `dots status` shows `update  0.3.0 available · dots self-update` when a release is out; it asks GitHub at most once a day and stays silent offline (`DOTS_NO_UPDATE_CHECK=1` turns it off).

dots never updates itself on its own. To update a server automatically, run `dots self-update` from a daily systemd user timer:

```ini
# ~/.config/systemd/user/dots-update.service
[Service]
Type=oneshot
ExecStart=%h/.local/bin/dots self-update

# ~/.config/systemd/user/dots-update.timer
[Timer]
OnCalendar=daily
RandomizedDelaySec=1h
Persistent=true

[Install]
WantedBy=timers.target
```

```bash
systemctl --user enable --now dots-update.timer
loginctl enable-linger "$USER"     # keep user timers running without a login session
```

Or with cron: `0 4 * * * $HOME/.local/bin/dots self-update`. Both files can live in a module, so every server gets them from your dotfiles repo. Already using mise? `mise use -g github:emsrdl/dots` installs dots from the same releases and `mise upgrade` updates it.

## Leaving

`dots unlink --copy` turns every link into a real file, so configs keep working without dots. Coming back, `dots link` turns the identical copies into links again.
