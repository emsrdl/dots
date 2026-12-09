# dots

**Your dotfiles as plain folders. One command keeps every machine in sync.**

dots symlinks a git repo of ordinary config files into `$HOME`, file by file. Each machine picks its profiles (`mac`, `arch`, `work` …); dots installs their packages, runs their setup scripts, and a single `dots` pulls, relinks, commits, and pushes.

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
Push? [y/N] y
```

## Why dots

- **Edit in place.** Configs are links into the repo: editing `~/.config/fish/config.fish` edits the repo. No `apply`, no copies drifting apart.
- **Plain files.** No templates, no renamed files. The repo reads like your `$HOME`.
- **Safe.** Plans first, changes nothing if anything is off, asks with a diff, backs up before replacing. Copies that apps write over your links quietly become links again.
- **Every machine, one repo.** Profiles pick folders, packages (`brew`, `pacman`, `apt`, `mise`), and setup scripts per machine.
- **No lock-in.** `dots unlink --copy` leaves real files behind.
- **One static binary** for macOS and Linux.

## Quick look

```
~/.files/
├── dots.toml                         profiles, packages
├── modules/base/.config/fish/…       → ~/.config/fish/…
├── modules/mac/.config/ghostty/…     → ~/.config/ghostty/…
└── setup/mac.sh                      apply() / check() for the rest
```

```toml
[profiles.mac]
when = { os = "macos" }
modules = ["mac"]

[modules.mac]
brew = ["fish", "neovim", "cask:ghostty"]
```

## Install

```bash
brew install emsrdl/tap/dots
```

Or grab a binary from [Releases](https://github.com/emsrdl/dots/releases), or `cargo install --git https://github.com/emsrdl/dots`.

## Start

```bash
dots init git@github.com:you/dotfiles.git   # new machine: clone, pick profiles, link, install
dots init                                   # or start a fresh ~/.files
dots add config ~/.config/fish -m base      # bring a config in
dots                                        # daily sync
```

Coming from GNU Stow or another tool, all commands and options: [Guide](docs/guide.md). Configuration, setup scripts, safety details: [Reference](docs/reference.md).

## Compared to

| | dots | Stow | chezmoi | yadm |
| --- | --- | --- | --- | --- |
| Files in `$HOME` | symlinks | symlinks | copies | repo itself |
| Per machine | profiles | by hand | templates | file suffixes |
| Packages & setup | built in | – | scripts | bootstrap |
| Conflicts | diff, adopt or restore + backup | abort | diff/merge | git |

No templating and no secret encryption, on purpose: give a machine its own module or source a local file instead. If you need templates or encrypted secrets, use chezmoi.

## Contributing

[CONTRIBUTING.md](CONTRIBUTING.md) · design and invariants in [SPEC.md](SPEC.md) · MIT license
