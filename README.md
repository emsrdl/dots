# dots

A small, transparent dotfiles CLI in Rust. Plain folders in a git repo are symlinked into `$HOME` file by file; profiles decide what each machine gets; packages and setup scripts install the rest; one command keeps every machine in sync.

- **Plain files.** No templates, no renaming. A module folder mirrors `$HOME`.
- **Safe.** Nothing changes until every conflict is decided; restores make a backup first; `--dry` never writes.
- **One repo, many machines.** Profiles per machine (`base`, `mac`, `arch`, `full` …), stored outside the repo.
- **Packages included.** `brew` (+ casks), `pacman`, `apt`, `mise`, plus your own setup scripts.

Architecture, invariants, and tasks: [SPEC.md](./SPEC.md).

## Install

```bash
brew install emsrdl/tap/dots        # macOS and Linux (Homebrew)
```

Or download a binary for macOS (Apple silicon, Intel) or Linux (`x86_64`, `aarch64`) from [Releases](https://github.com/emsrdl/dots/releases), or build from source: `cargo install --git https://github.com/emsrdl/dots`. Every release binary has a build provenance attestation: `gh attestation verify dots-*.tar.gz --repo emsrdl/dots`.

## Concepts

| Thing | Where | What it does |
| --- | --- | --- |
| Module | `<repo>/modules/<name>/` | A folder mirroring `$HOME`; every file in it is linked (`modules/base/.config/fish/config.fish` → `~/.config/fish/config.fish`). Nothing outside `modules/` is linked |
| Install | `[installs.<name>]` in `dots.toml` | Packages without a folder (e.g. a desktop environment) |
| Profile | `[profiles.<name>]` in `dots.toml` | A named set of modules and installs |
| Setup script | `<repo>/setup/<name>.sh` | Anything packages can't do, for a module or install of the same name |
| Machine config | `~/.config/dots/config.toml` | Which profiles this machine uses and whether it installs; not in the repo |
| State | `~/.local/state/dots/` | Links dots created, backups; managed by dots |

## Getting started

### Existing dots repo, new machine

```bash
dots init git@github.com:you/dotfiles.git    # or https://github.com/you/dotfiles.git
```

Clones to `~/.files` (`--dir` to change), suggests profiles from each profile's `when`, asks you to confirm and whether this machine should install packages, then links and installs. The URL stays in git as `origin`; the machine config only stores the repo path and your choices.

Non-interactive: `dots init <url> --profile base --profile mac -y [--no-install] [--on-conflict restore]`.

### Start from scratch

```bash
dots init                                  # creates ~/.files: git, modules/base/, dots.toml, README.md
dots add config ~/.config/fish -m base     # move a config into the repo and link it back
git -C ~/.files remote add origin git@github.com:you/dotfiles.git
dots -y                                    # commit and push (sets the upstream)
```

### Repo from GNU Stow or similar (folders mirroring `$HOME`)

```bash
dots init git@github.com:you/dotfiles.git  # no dots.toml yet: moves folders into modules/ (git mv),
                                           # writes one profile per module and stops
$EDITOR ~/.files/dots.toml                 # review: profiles, `when`, packages; commit the move
dots init                                  # now sets up the machine
```

Existing stow links (pointing at the old folder paths) are recognised and rewritten to the new absolute paths; nothing is copied or lost. Remove stow-specific files (`.stow-local-ignore`) when you like.

### Other layouts (dotfiles at the repo root, chezmoi `dot_` names, bare repos)

dots needs module folders under `modules/`. Either move files into one (`mkdir -p ~/.files/modules/base && git -C ~/.files mv .zshrc .config modules/base/`), or start from scratch and take the real files from `$HOME` with `dots add config` (for chezmoi run `chezmoi apply` first). `dots init` explains this when it finds no module folders.

## Commands

One command per intent; flags only change how it works. For two things, run two commands: `dots && dots install`.

| Command | What it does |
| --- | --- |
| `dots` | Daily sync: `git pull --autostash` → link → commit → show changes → ask to push. `-y` push without asking, `-m <msg>` commit message, `--dry` preview. Never installs. |
| `dots init [url]` | Set up this machine once (see above). `--profile <p>` (repeatable), `--no-install`, `-y`, `--on-conflict` |
| `dots install` | Packages, then setup scripts, of this machine's profiles. `--dry` |
| `dots link` | Links only: no git, no commit. `--dry`, `--on-conflict` |
| `dots status` | Config, profiles, modules, installs, setup scripts, link counts, git. `-v` lists every pending change |
| `dots config` | Edit this machine's config in `$EDITOR`, then validate it |
| `dots add config <path> -m <module>` | Move a file/folder from `$HOME` into an active module and link it back. Warns about secrets/large files (`--force`) |
| `dots add module <name> [--profile <p>]` | Create `modules/<name>/` and add it to profile `<p>` (default: new profile `<name>`) |
| `dots add setup <name>` | Create `setup/<name>.sh` from a template |
| `dots unlink` | Remove the links dots created. `--copy` leaves real copies instead, `--dry` |

`--dir <path>` works with every command to use another repo. `--on-conflict prompt|abort|adopt|restore` decides differing files without asking.

## dots.toml

```toml
ignore = [".backup"]                 # extra globs; .git, .gitkeep, .DS_Store are always ignored

[profiles.base]
when = "always"                      # suggested on every machine
modules = ["base"]

[profiles.mac]
when = { os = "macos" }
modules = ["mac"]

[profiles.arch]
when = { os = "linux", has_cmd = "pacman" }
modules = ["linux-arch"]
installs = ["linux"]

[profiles.full]                      # no `when`: picked by hand
modules = ["extended"]

[modules.mac]
brew = ["fish", "neovim", "cask:ghostty"]

[modules.linux-arch]
pacman = ["fish", "neovim"]
mise = ["carapace"]                  # GitHub-release tools via mise, no root needed

[installs.linux]                     # no folder; here only setup/linux.sh
```

- `when` is only used by `dots init` to suggest profiles. Afterwards the machine config decides, so installing a tool later never changes what a machine gets.
- `os`: `macos`, `linux`, `windows`. `has_cmd`: command(s) on `PATH`. Both accept a list.
- Package keys: `brew` (`cask:<name>` for casks, macOS only), `pacman`, `apt`, `mise`. Each tool is installed by exactly the manager it is listed under.
- Packages run once per manager in profile order; a failed batch is retried package by package and each failure is reported. `apt-get update` runs first; missing managers are skipped with a note.
- A module folder that doesn't exist yet (git drops empty folders) only warns.

## Machine config

`~/.config/dots/config.toml`, written once by `dots init`, then yours:

```toml
repo = "~/.files"
profiles = ["base", "mac", "full"]
installs = true        # false: only link and sync (e.g. a work machine)
```

Unknown profiles are reported with the list of available ones.

## Setup scripts

`setup/<name>.sh` runs on `dots install` (and `init`) after all packages, for each active module/install named `<name>`, in profile order, from the repo root with `DOTS_REPO` and `DOTS_OS` set:

```bash
check() { [[ "$(dscl . -read "$HOME" UserShell)" == *fish ]]; }   # optional
apply() { chsh -s "$(command -v fish)"; }
```

- `check` passes → nothing to do.
- Otherwise `apply` runs (stopping at the first failing command), then `check` must pass.
- Without `check`, `apply` runs every time, so keep it safe to repeat.

Each script reports `ok`, `applied`, or `failed`; a failure never stops the others.

## Conflicts and safety

- Links are absolute and file-level; every change is an atomic rename.
- Identical files in `$HOME` (e.g. an app replaced a link with a copy) become links again silently.
- Differing files show a diff: `[a]dopt` (repo takes the `$HOME` version), `[r]estore` (backup to `~/.local/state/dots/backups/`, then link), `[s]kip`, `[q]uit`. Uppercase applies to all remaining. Nothing changes until all are decided.
- Foreign symlinks, folders in the way, or two modules providing the same file stop everything before any change.
- Links dots no longer needs (profile removed, file deleted) are removed and empty folders pruned; `~` and `~/.config` are never removed.

## Leaving or switching tools

```bash
dots unlink --copy     # every link becomes a real file; configs keep working without dots
```

Coming back later: `dots link` turns the identical copies into links again.

## Development

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
tests/container/run.sh            # real installs on Debian and Arch (needs Docker)
```

Releases are automatic ([release-please](https://github.com/googleapis/release-please)):

1. Work on a branch; open a pull request whose title follows [Conventional Commits](https://www.conventionalcommits.org): `fix: …` (patch), `feat: …` (minor), `feat!: …` (breaking), or `docs:`/`chore:`/`test:`/`ci:`/`refactor:` (no release). CI and the title check must pass; PRs are squash-merged, so the title becomes the commit.
2. After the merge, the release bot keeps a release PR open with the next version in `Cargo.toml` and the new `CHANGELOG.md` entries.
3. Merging the release PR tags `vX.Y.Z`, creates the GitHub release, attaches binaries for macOS (arm64, x86_64) and Linux (x86_64, arm64), and updates the Homebrew formula in [emsrdl/homebrew-tap](https://github.com/emsrdl/homebrew-tap).

Repository secrets used by the release workflow: `RELEASE_PLEASE_TOKEN` (fine-grained token for this repo, Contents + Pull requests read/write, so release PRs run CI) and `HOMEBREW_TAP_TOKEN` (fine-grained token for `emsrdl/homebrew-tap`, Contents read/write).

## License

MIT
