# SPEC — `dots`

## §G
Standalone Rust CLI managing dotfiles via file-level symlinks, declarative `dots.toml` OS/profile modules + optional installs, atomic-write conflict healing, and 1-command git sync.

## §C
- Rust (edition 2024), single static-friendly binary named `dots`, minimal deps (`clap`, `serde`, `toml`, `globset`, `similar`, `anyhow`; `tempfile` dev-only).
- Targets: macOS (`arm64`), Linux (`x86_64`, `arm64`).
- Git operations via system `git` binary (`std::process::Command`), never `libgit2`/`git2` (preserves SSH agent, `gh` credential helper, `--autostash`, clean cross-compile).
- Default dotfiles repo dir: `~/.files` (overridable via `--dir` or machine config).
- Machine config & state live outside `~/.config` at `~/.local/state/dots/` (`config.toml`, `state.toml`, `backups/<timestamp>/`) so machine-local state is never synced into repo.
- Resolve `$HOME` from `HOME` env var (keeps integration tests deterministic and isolated).
- Symlinks always file-level (no directory folding) and absolute paths.
- Daily `dots` / `dots sync` skips installs by default; installs run only via `dots install`, `--install`, or machine config `sync_install = true`.
- Non-goals (v1): Windows symlinking, template rendering, interactive greenfield `~/.config` picker (parked post-v1), custom package-name cross-distro mapping table.

## §I

### I.manifest (`<repo>/dots.toml`)
- `ignore: Vec<String>` — global glob patterns (matched against full relative path or any path component).
- `[modules.<name>]`:
  - `path?: String` — relative dir inside repo (default `<name>`).
  - `when?: { os?: str|[str], has_cmd?: str|[str], profile?: str|[str] }` — `os` accepts `macos`/`mac`/`darwin`, `linux`, `windows`; `has_cmd` requires all listed executables on `PATH` (plus macOS brew fallback `/opt/homebrew/bin/brew`, `/usr/local/bin/brew`); `profile` matches if any listed profile is active on machine.
  - `ignore?: Vec<String>` — module-specific globs merged with global `ignore`.
  - `[modules.<name>.install]`: `brew: [str]`, `cask: [str]`, `pacman: [str]`, `apt: [str]`, `run: [str]`.

### I.state (`~/.local/state/dots/`)
- `config.toml`: `{ repo: PathBuf, profiles: Vec<String>, sync_install: bool }` (defaults: `~/.files`, `["full"]`, `false`).
- `state.toml`: `{ managed_links: BTreeSet<PathBuf> }` (relative paths under `$HOME`).
- `backups/<YYYYMMDD-HHMMSS>/<rel_path>`: automatic copy before `[r]estore` replaces a diverging regular file.

### I.cli (`dots`)
- Global optional override: `--dir <path>`.
- `dots` / `dots sync [--dry|--dry-run] [-y|--yes] [--install|--no-install] [-m|--message <msg>] [--on-conflict prompt|abort|adopt|restore]` — `git pull --autostash` → reconcile links → optional install → `git add -A` + commit (`update: <YYYY-MM-DD HH:MM UTC> from <host>` or `-m`) → show changed files summary + push prompt (`[y/N]`, skipped with `-y`). Repos without remote skip pull/push cleanly.
- `dots link [--dry|--dry-run] [--on-conflict prompt|abort|adopt|restore]` — reconcile symlinks only (no git).
- `dots install [--dry|--dry-run]` — run active modules' install blocks (`brew`+`cask` piped to `brew bundle --file=-`; `pacman -S --noconfirm --needed`; `apt-get install -y`; `sh -c` for `run` with `cwd = <repo>`).
- `dots status` — read-only overview: repo path, OS, active profiles, active/inactive modules, link plan summary (ok/create/normalize/heal/conflicts/unlinks/hard errors), git status.
- `dots init [url] [--dir <path>] [--profile <p>]... [--sync-install] [--install]` — 3 modes:
  1. `url` given: clone to dir, write machine config, reconcile links (+ install if `--install`).
  2. Existing local dir without `dots.toml`: infer modules from existing dirs, write `dots.toml` + machine config.
  3. Greenfield (dir absent): create dir, `git init -b main`, `base/`, default `dots.toml`, starter `README.md`, write machine config.
- `dots config [show | set-profiles <csv> | set-sync-install <bool> | set-repo <path>]` — view/update `~/.local/state/dots/config.toml`.
- `dots add <path> --module <name> [--force]` — move existing file/dir under `$HOME` into `<repo>/<module>/<rel>`, create atomic symlink(s), update `state.toml`. Undeclared `<name>` → append empty `[modules.<name>]` to `dots.toml` + report. Warns + confirms (or requires `--force` non-interactively) on files > 1 MB or secret/cache patterns (`.env*`, `hosts.yml`, `*.db`, `*.sqlite`, `id_rsa*`, `id_ed25519*`, `cache/`).
- `dots unlink [--dry|--dry-run]` — remove all dots-managed symlinks and prune empty parent dirs, clear `state.toml`.

## §V
- V1: `--dry` / `--dry-run` is strictly read-only across all subcommands — zero filesystem writes, zero git mutations (no pull/commit/push), zero package installs.
- V2: 3-phase link pipeline (Plan → Decide → Apply) guarantees zero mutations if any hard error exists (duplicate target across simultaneously active modules, foreign symlink, file-vs-dir conflict, non-dir ancestor, ancestor = dir symlink into `<repo>` (folded dir), target path inside `<repo>`).
- V3: Decision collection completes for all regular-file conflicts before Apply begins — aborting (`[q]`, EOF, non-TTY without `--on-conflict`) leaves every file on disk untouched.
- V4: Byte-identical regular files at target path are always silently healed to symlinks (even non-interactively) via atomic temp-symlink + `rename` in target dir.
- V5: Diverging regular files show native unified diff (`similar`, colored on TTY, binary-safe); `[a]dopt` atomically updates repo file then atomically replaces target with symlink; `[r]estore` backs up target to `~/.local/state/dots/backups/<ts>/<rel>` before atomic symlink replacement; `[s]kip` leaves target untouched and excludes it from `managed_links`. Uppercase `A`/`R`/`S` apply adopt/restore/skip to all remaining conflicts.
- V6: Ownership check resolves symlink targets lexically (handling dangling links and macOS `/var` → `/private/var` canonicalization) so `dots` detects and normalizes existing relative Stow symlinks into `<repo>` and never deletes foreign symlinks or non-owned regular files during unlink.
- V7: Unlinking (module deactivation, profile switch, deleted repo file, `dots unlink`) removes stale owned symlinks tracked in `state.toml` (plus inactive modules on first migration run when `state.toml` is empty) and prunes empty parent directories up to — never removing — `$HOME` or `$HOME/.config`.
- V8: Ignore matching skips files/dirs matching either full relative path or any path component from global or module `ignore` globs without descending into ignored directories.
- V9: `config.toml` and `state.toml` writes are atomic (temp file in same dir + `rename`).
- V10: `dots install` deduplicates packages preserving module order, skips unavailable package managers cleanly, pipes `brew` + `cask` to `brew bundle --file=-`, and runs `run` hooks with `cwd = <repo>`.
- V11: `dots add` refuses paths outside `$HOME`, already-managed links, external symlinks, existing repo collisions, and non-interactive suspicious files without `--force`.
- V12: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` exit 0.
- V13: Read-only paths (`dots status`, every `--dry`) leave `<repo>/.git` byte-identical; ∀ `git` invocation from `src/git.rs` ! env `GIT_OPTIONAL_LOCKS=0` (⊥ index refresh writes).

## §T
| id | status | task | cites |
| --- | --- | --- | --- |
| T1 | x | Implement `src/util.rs` (home/state/default paths, OS/cmd detection, lexical normalize, UTC timestamps, ANSI TTY helpers) | I.state, V6, V12 |
| T2 | x | Implement `src/manifest.rs` (`dots.toml` schema, `when` matcher, glob ignore matcher, greenfield/existing-dir templates + README) | I.manifest, V8, V12 |
| T3 | x | Implement `src/state.rs` (atomic `config.toml` & `state.toml` load/save, timestamped backup helper) | I.state, V5, V9, V12 |
| T4 | x | Implement `src/linker.rs` (Plan→Decide→Apply engine, lexical ownership, atomic symlink/copy, `similar` diff + prompts, empty-parent pruning, `add` + `unlink`) | I.cli, V1, V2, V3, V4, V5, V6, V7, V8, V11, V12 |
| T5 | x | Implement `src/install.rs` (Brewfile stdin pipe, `pacman`, `apt`, `run` hooks, `--dry` plan) | I.manifest, I.cli, V1, V10, V12 |
| T6 | x | Implement `src/git.rs` (system `git` wrapper: clone, init, pull `--autostash`, status, add/commit, ahead count, diffstat summary, push, no-remote handling) | I.cli, V1, V12 |
| T7 | x | Wire `src/main.rs` (`clap` CLI for default sync, `sync`, `link`, `install`, `status`, `init`, `config`, `add`, `unlink`) | I.cli, V1, V12 |
| T8 | x | Add unit & integration test suite (`tests/` with `tempfile` isolated `HOME`) covering V1–V11 | V1, V2, V3, V4, V5, V6, V7, V8, V9, V10, V11, V12 |
| T9 | ~ | Read-only smoke test against real `~/.files` (`dots --dir ~/.files status`, `dots --dir ~/.files link --dry`) | V1, V6, V8 |

## §B
| id | date | cause | fix |
| --- | --- | --- | --- |
| B1 | 2026-12-09 | `git status` during `--dry`/`status` rewrote racily-clean `.git/index` (timing-dependent) → V1 broken | V13 |
| B2 | 2026-12-09 | clap `args_conflicts_with_subcommands` also rejected global `--dir` before a subcommand (`dots --dir X status`) → I.cli broken | I.cli (test `global_dir_flag_works_with_subcommands`) |
