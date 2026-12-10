# dots

**Your dotfiles as plain folders. One command keeps every machine in sync.**

dots symlinks a git repo of ordinary config files into `$HOME`, file by file. Each machine picks its profiles (`mac`, `arch`, `work` …); dots installs their packages, runs their setup scripts, and a single `dots` pulls, relinks, commits, and pushes.

```console
$ dots
✓ Pulled 2 commits
✓ Linked 59 files (2 new, 1 healed)
  + ~/.config/atuin/config.toml
  + ~/.config/zed/keymap.json
  = ~/.config/zed/settings.json
✓ Committed 3 files (+12 −4)
? Push 1 commit to origin/main? [y]es [N]o [d]iff y
✓ Pushed to origin/main

$ dots
✓ Up to date · 59 links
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
brew install emsrdl/tap/dots                                              # macOS (or Linux with Homebrew)
curl -fsSL https://raw.githubusercontent.com/emsrdl/dots/main/install.sh | sh   # Linux, macOS: ~/.local/bin, no root
```

The script picks the release for your OS and CPU and checks it against the release's `SHA256SUMS` before installing. Set up a new machine in one line:

```bash
curl -fsSL https://raw.githubusercontent.com/emsrdl/dots/main/install.sh | sh -s -- init git@github.com:you/dotfiles.git
```

Or grab a binary from [Releases](https://github.com/emsrdl/dots/releases), or `cargo install --git https://github.com/emsrdl/dots`.

Tab completion: Homebrew sets it up. Otherwise:

```bash
mkdir -p ~/.config/fish/completions && dots completions fish > ~/.config/fish/completions/dots.fish
mkdir -p ~/.zfunc && dots completions zsh > ~/.zfunc/_dots   # and fpath=(~/.zfunc $fpath) before compinit
mkdir -p ~/.local/share/bash-completion/completions && dots completions bash > ~/.local/share/bash-completion/completions/dots
```

The bash line needs the `bash-completion` package; without it, add `eval "$(dots completions bash)"` to `~/.bashrc`.

### Updating

`dots self-update` (Homebrew: `brew upgrade dots`). `dots status` mentions a new release, checked at most once a day; `DOTS_NO_UPDATE_CHECK=1` turns that off. Automatic updates on a server: see the [guide](docs/guide.md#updating).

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
