# Guide

## How it fits together

- Your **dotfiles repo** (default `~/.files`) is a git repo of your config files, separate from dots itself.
- **Configs** are a folder under `configs/` that mirrors `$HOME`. Every file in it is linked.
- **Packages** are lists per package manager (`brew`, `pacman`, `apt`, `mise`), in `[packages.<name>]`.
- A **setup script** (`setup/<name>.sh`) does what packages can't, e.g. change the login shell.
- A **profile** picks configs, packages and setup scripts, e.g. `base`, `mac`, `work`. Only profiles combine them, so one name can be all three.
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
dots init                                  # ~/.files: git, configs/base/, dots.toml, README.md
dots add ~/.config/fish --to base          # move a config into ~/.files, link it back
git -C ~/.files remote add origin git@github.com:you/dotfiles.git
dots -y                                    # commit and push
```

**Coming from GNU Stow** (folders mirroring `$HOME`)

```bash
dots init git@github.com:you/dotfiles.git  # moves folders into configs/ (git mv), proposes dots.toml, stops
$EDITOR ~/.files/dots.toml                 # review, commit the move
dots init                                  # sets up the machine
```

Other machines still have stow's links. Remove them there while the old layout is still checked out, then switch:

```bash
cd ~/.files && stow -D --no-folding -t ~ <packages>
git pull && dots init
```

dots would take over stow's links to single files, but stow also links whole folders (`~/.config/fish → .files/base/.config/fish`). dots stops at those before changing anything and names them.

**Other layouts** (files at the top of the dotfiles repo, chezmoi, bare repos): move files into configs (`git mv .zshrc .config configs/base/`), or start from scratch and pull the real files in with `dots add`.

## Commands

One command per intent; flags only change how it runs. `dots` syncs but never installs packages; to do both, run `dots && dots install`.

| Command                                    | What it does                                                                                               |
| ------------------------------------------ | ---------------------------------------------------------------------------------------------------------- |
| `dots`                                     | Pull (`--autostash`) → link → ask → commit and push. `-y` don't ask, `-m <msg>` message, `--dry` preview   |
| `dots init [url]`                          | Set up this machine once. `--profile <p>`, `--no-install`, `-y`, `--on-conflict`                           |
| `dots install`                             | Packages, then setup scripts. `--dry`                                                                      |
| `dots link`                                | Links only, no git. `--dry`, `--on-conflict`                                                               |
| `dots status`                              | Profiles, configs, setup scripts, links, git, available update. `-v` lists every link and uncommitted file |
| `dots check`                               | Check `dots.toml`, show which profile uses what, and whether linking works here                            |
| `dots config`                              | Edit this machine's config, then validate it                                                               |
| `dots add <path> --to <configs>`           | Move a file/folder from `$HOME` into configs and link it (warns about secrets, large files)                |
| `dots remove <path>` (`rm`)                | Move it back out of configs into `$HOME`. `--delete` from both, `--from <configs>`, `--dry`                |
| `dots new configs <name> [--profile <p>]`  | Create `configs/<name>/`; `--profile` lists it in that profile                                             |
| `dots new packages <name> [--profile <p>]` | Create `[packages.<name>]` in `dots.toml`; `--profile` lists it                                            |
| `dots new setup <name> [--profile <p>]`    | Create `setup/<name>.sh` from a template; `--profile` lists it                                             |
| `dots unlink [--copy]`                     | Remove dots' links; `--copy` leaves real files                                                             |
| `dots self-update`                         | Update dots to the latest release (installed with `install.sh` or from Releases)                           |
| `dots completions <shell>`                 | Tab completion script for fish, zsh, bash, elvish or powershell (Homebrew installs it)                     |

`-v` shows everything on any command (every file and link, and the output of git and package managers). `--dir <path>` points any command at another dotfiles repo. `--on-conflict prompt|abort|adopt|restore` decides differing files without asking.

## Changing dots.toml

No apply step: every `dots` reads `dots.toml`, links new files of active configs and removes links of inactive ones, on each machine at its next run. Packages and setup scripts follow with `dots install`.

New configs:

```bash
dots new configs foo --profile base        # configs/foo/ + listed in profile base
dots add ~/.config/foo --to foo            # move the config in, link it back
dots                                       # commit, push
```

Before committing, `dots` asks once: `y` commits and pushes, `d` shows the diff (new files included) and asks again, `n` commits nothing; pulled changes and links stay, so you can keep editing. Without a terminal it commits only with `-y`.

Taking something out again:

```bash
dots remove ~/.config/foo                  # real files in ~/.config/foo again, gone from configs/
dots remove ~/.config/foo --delete         # gone from $HOME too
```

`--delete` only takes files that are committed unchanged, so git still has them. Changed your mind before the next `dots`? `git -C ~/.files restore configs/foo/.config/foo && dots link`; later, get them from the git history.

A folder can hold files from several configs; dots then asks, or takes `--from <configs>`. Other machines drop their links to the removed files at their next `dots`; copy the files there first if you still need them.

`dots check` validates `dots.toml` and whether linking would work, without changing anything. Every command warns about configs, packages and setup scripts no profile uses, and about profile configs without a folder.

## Backups

If you answer `[r]estore` when a file differs, dots saves your version before linking the repo's: `~/.local/state/dots/backups/<date>-<time>/`, with the same path as under `$HOME`. dots prints the folder each time and never deletes it; remove old ones whenever you like.

To get a version back, copy it over the file. That path is a link, so the copy lands in the dotfiles repo and the next `dots` offers to commit it:

```bash
cp ~/.local/state/dots/backups/20260110-091500/.config/zed/settings.json ~/.config/zed/settings.json
```

## Per-machine settings

Configs are the same on every machine. Differences go in a local file that the shared config includes:

- `~/.gitconfig.local` via `[include] path = ~/.gitconfig.local`
- `~/.config/fish/local.fish` via `test -f …; and source …`

dots leaves them alone, and `dots add` keeps `local.*` / `*.local` files out of the dotfiles repo.

## Shell completion

Homebrew sets it up. Otherwise:

```bash
mkdir -p ~/.config/fish/completions && dots completions fish > ~/.config/fish/completions/dots.fish
mkdir -p ~/.zfunc && dots completions zsh > ~/.zfunc/_dots   # and fpath=(~/.zfunc $fpath) before compinit
mkdir -p ~/.local/share/bash-completion/completions && dots completions bash > ~/.local/share/bash-completion/completions/dots
```

The bash line needs the `bash-completion` package; without it, add `eval "$(dots completions bash)"` to `~/.bashrc`.

## Updating

`brew upgrade dots` with Homebrew.
`dots self-update` installs the latest release, checked against `SHA256SUMS`; on any failure the old binary stays. 

`dots status` mentions a new release, checked at most once a day (`DOTS_NO_UPDATE_CHECK=1` turns that off). dots never updates itself; on a server, run `dots self-update` daily from cron:

```
0 4 * * * $HOME/.local/bin/dots self-update
```

<details>
<summary>Or with a systemd user timer</summary>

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
loginctl enable-linger "$USER"     # keep the timer running without a login session
```

</details>

## Leaving

`dots unlink --copy` turns every link into a real file, so configs keep working without dots. Coming back, `dots link` turns the identical copies into links again.
