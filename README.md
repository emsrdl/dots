# dots

**Your dotfiles as plain folders. One command keeps every machine in sync.**

dots symlinks your dotfiles repo, a git repo of ordinary config files, into `$HOME`, file by file. Each machine picks its profiles (`mac`, `arch`, `work` …); dots installs their packages, runs their setup scripts, and a single `dots` pulls, relinks, and, after asking, commits and pushes.

```console
$ dots
✓ Pulled 2 commits
✓ Linked 59 files (2 new, 1 healed)
  + ~/.config/atuin/config.toml
  + ~/.config/zed/keymap.json
  = ~/.config/zed/settings.json
  ↑ 3 files to commit
? Commit & push? [y/N/d] y
✓ Committed 3 files (+12 −4)
✓ Pushed to origin/main

$ dots
✓ Up to date · 59 links
```

## Why dots

- **Edit in place.** Configs are links into your dotfiles repo: editing `~/.config/fish/config.fish` edits the repo. No `apply`, no copies drifting apart.
- **Plain files.** No templates, no renamed files. The dotfiles repo reads like your `$HOME`.
- **Safe.** Plans first, changes nothing if anything is off, asks with a diff, backs up before replacing. Copies that apps write over your links quietly become links again.
- **Every machine, one dotfiles repo.** Profiles pick folders, packages (`brew`, `pacman`, `apt`, `mise`), and setup scripts per machine.
- **No lock-in.** `dots unlink --copy` leaves real files behind.
- **One static binary** for macOS and Linux.

When an app has replaced a link with a different file, dots shows the diff and asks, before touching anything:

```console
$ dots link
! ~/.config/zed/settings.json differs from the repo
  --- repo/configs/base/.config/zed/settings.json
  +++ ~/.config/zed/settings.json
  @@ -1,4 +1,4 @@
   {
  -  "theme": "One Dark",
  +  "theme": "Ayu Light",
     "vim_mode": true
   }
? Keep which? [a]dopt yours [r]estore repo's [s]kip [q]uit (uppercase = all) r
✓ Linked 1 file (1 restored)
  → ~/.config/zed/settings.json
  Your replaced version is saved in ~/.local/state/dots/backups/20260110-091500/ (dots never deletes it)
```

## Quick look

```
~/.files/
├── dots.toml                         profiles, packages
├── configs/base/.config/fish/…       → ~/.config/fish/…
├── configs/mac/.config/ghostty/…     → ~/.config/ghostty/…
└── setup/mac.sh                      apply() / check() for the rest
```

```toml
[profiles.mac]
when = { os = "macos" }
configs = ["mac"]         # configs/mac/ → $HOME
packages = ["mac"]        # [packages.mac] below
setup = ["mac"]           # setup/mac.sh

[packages.mac]
brew = ["fish", "neovim", "cask:ghostty"]
```

## Install

```bash
brew install emsrdl/tap/dots                                                    # macOS (or Linux with Homebrew)
curl -fsSL https://raw.githubusercontent.com/emsrdl/dots/main/install.sh | sh   # Linux, macOS: ~/.local/bin, no root
```

The script picks the release for your OS and CPU and checks it against the release's `SHA256SUMS` before installing. Set up a new machine in one line:

```bash
curl -fsSL https://raw.githubusercontent.com/emsrdl/dots/main/install.sh | sh -s -- init git@github.com:you/dotfiles.git
```

Or grab a binary from [Releases](https://github.com/emsrdl/dots/releases), `mise use -g github:emsrdl/dots`, or `cargo install --git https://github.com/emsrdl/dots`. Shell completion and updates: see the [guide](docs/guide.md#shell-completion).

## Getting started

```bash
dots init git@github.com:you/dotfiles.git   # new machine: clone, pick profiles, link, install
dots init                                   # or start a fresh ~/.files
dots add ~/.config/fish --to base           # bring a config in
dots remove ~/.config/fish                  # and back out again
dots                                        # daily sync
```

More in the [Guide](docs/guide.md) (how it fits together, moving from GNU Stow, all commands) and the [Reference](docs/reference.md) (configuration, setup scripts, safety).

## Compared to

|                  | dots                            | Stow     | chezmoi    | yadm          |
| ---------------- | ------------------------------- | -------- | ---------- | ------------- |
| Files in `$HOME` | symlinks                        | symlinks | copies     | repo itself   |
| Per machine      | profiles                        | by hand  | templates  | file suffixes |
| Packages & setup | built in                        | –        | scripts    | bootstrap     |
| Conflicts        | diff, adopt or restore + backup | abort    | diff/merge | git           |

No templating and no secret encryption, on purpose: give a machine its own configs or source a local file instead. If you need templates or encrypted secrets, use chezmoi.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) · design and invariants in [SPEC.md](SPEC.md) · MIT license
