# dots

Fast, transparent dotfiles CLI written in Rust — as simple as GNU Stow (real file-level symlinks, plain folders, zero template magic), with OS/profile rules, package install hooks, atomic-write conflict healing, and 1-command git sync.

See [SPEC.md](./SPEC.md) for the full architecture, invariants, and task checklist.

## Features

- **Manifest-driven (`dots.toml`)**: Declarative modules with `when` conditions (`os`, `has_cmd`, `profile`), composable per-machine profiles, and global + per-module ignore globs.
- **Native atomic-write conflict handling**:
  - Byte-identical regular files (created when apps replace symlinks via atomic `rename`) are silently and atomically restored to symlinks.
  - Diverging regular files show a colored unified diff and collect all `[a]dopt` / `[r]estore` / `[s]kip` / `[q]uit` decisions before touching a single file (`[r]estore` saves a timestamped backup first).
  - Foreign symlinks, directory conflicts, and duplicate module targets abort before any mutation.
- **Clean state tracking**: Tracks managed symlinks in `~/.local/state/dots/state.toml` so switching profiles or deleting files from your repo cleanly unlinks stale symlinks and prunes empty directories.
- **Declarative installs**: Optional per-module `brew`, `cask` (piped directly to `brew bundle --file=-`), `pacman`, `apt`, and `run` hooks. Off by default during daily sync; opt in via `--install`, `dots install`, or `sync_install = true`.
- **1-command daily workflow**: `dots` pulls (`--autostash`), reconciles links, optionally installs, commits, shows changed files, and asks before pushing (`-y` skips prompt, `--dry` is strictly read-only).

## Install

### From GitHub Releases

Download the prebuilt tarball for macOS (`aarch64-apple-darwin`) or Linux (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`) from the [Releases](https://github.com/emsrdl/dots/releases) page, or build from source:

```bash
cargo install --path .
```

## Quick Start

### Existing dotfiles repo

```bash
dots init git@github.com:you/dotfiles.git
```

### Start fresh

```bash
dots init                              # creates ~/.files with dots.toml & README.md
dots add ~/.config/fish --module base  # move config into repo and link it
dots status
```

### Daily usage

```bash
dots                    # pull, reconcile, commit, ask to push
dots -y                 # same, push without prompt
dots --dry              # strictly read-only preview
dots --install          # sync + run active install blocks
dots link               # reconcile symlinks only (no git)
dots install            # run active install blocks only
dots status             # read-only overview of modules, links, and git
dots config             # view/edit local machine settings (~/.local/state/dots/config.toml)
dots add <path> -m base # adopt existing config into a module
dots unlink             # cleanly remove all dots-managed symlinks
```

## Development

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Cut a release by pushing a semantic version tag (`v0.1.0`):

```bash
git tag v0.1.0 && git push origin v0.1.0
```

## License

MIT
