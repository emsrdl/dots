# SPEC — `dots`

## §G
Standalone Rust CLI managing dotfiles via file-level symlinks, declarative `dots.toml` profiles → modules (config folders) + installs (packages, setup scripts), atomic-write conflict healing, and 1-command git sync.

## §C
- Rust (edition 2024), single static-friendly binary named `dots`, minimal deps (`clap` + `clap_complete`, `serde`, `toml`, `globset`, `anyhow`; `tempfile` dev-only). Diffs come from system `git diff --no-index`.
- Targets: macOS (`arm64`), Linux (`x86_64`, `arm64`).
- Git operations via system `git` binary (`std::process::Command`), never `libgit2`/`git2` (preserves SSH agent, `gh` credential helper, `--autostash`, clean cross-compile).
- Default dotfiles repo dir: `~/.files` (overridable via `--dir` or machine config).
- Machine config (user-edited) at `~/.config/dots/config.toml`; tool-managed state at `~/.local/state/dots/` (`state.toml`, `backups/<timestamp>/`). Neither is ever inside the repo.
- Resolve `$HOME` from `HOME` env var (keeps integration tests deterministic and isolated).
- Symlinks always file-level (no directory folding) and absolute paths.
- Daily `dots` never installs. Installs run on `dots init` and `dots install`.
- Package managers: `brew` (+ `cask:` entries), `pacman`, `apt`, `mise` (GitHub-release tools, no root). No automatic cross-manager fallback: each tool is listed under the manager that installs it.
- Everything user-facing (code, output, generated files, docs) in English; minimal comments.
- Code layout: flat `src/` with one module per concept (`manifest`, `config`, `state`, `linker`, `install`, `git`, `update`, `ui` for all terminal output, `util` for generic helpers); `src/commands/` holds one file per command intent plus their shared plumbing (`mod.rs`); `main.rs` only parses arguments and dispatches.
- Distribution: GitHub releases (macOS arm64/x86_64, Linux x86_64/arm64 as static musl binaries) and Homebrew tap `emsrdl/homebrew-tap` (`brew install emsrdl/tap/dots`).
- Workflow: branches + squash-merged pull requests into `main` with Conventional Commit titles (CI + title check required); release-please derives semver, `CHANGELOG.md`, tag and release; the maintainer merges the release PR to ship.
- Non-goals (v1): Windows symlinking, template rendering, interactive greenfield `~/.config` picker (parked post-v1), custom package-name cross-distro mapping table, built-in macOS `defaults` / login-shell handling (belongs in setup scripts).

## §I

### I.manifest (`<repo>/dots.toml`)
- `ignore?: [str]` — extra globs (matched against full relative path or any component); built-in always: `.git`, `.gitkeep`, `.DS_Store`.
- `[profiles.<name>]`: `when?: "always" | { os?: str|[str], has_cmd?: str|[str] }`, `modules?: [str]`, `installs?: [str]`. `when` only pre-selects profiles during `dots init`.
- Modules live in `<repo>/modules/<name>/`; nothing outside `modules/` is ever linked.
- `[modules.<name>]` (optional; folder `modules/<name>/` is the module): `brew?`, `pacman?`, `apt?`, `mise?: [str]`. `brew` entry `cask:<x>` = cask `<x>`.
- `schema.json` (repo root, JSON Schema draft-07) mirrors this shape for editors; generated manifests start with `#:schema https://raw.githubusercontent.com/emsrdl/dots/main/schema.json`. Change both together.
- `[installs.<name>]`: same package keys; no folder.
- Names: `[A-Za-z0-9_-]+`; a name is either a module or an install, never both.

### I.setup (`<repo>/setup/<name>.sh`, optional per module/install)
- Bash, defines `apply()` (required) and `check()` (optional, exit 0 = already set up). Sourced with `cwd = <repo>`, env `DOTS_REPO`, `DOTS_OS`, inherited stdio.
- Template via `dots add setup <name>`.
- A `setup/*.sh` whose name is neither a module nor an install is reported by `dots status` and `dots install` (it would never run).

### I.config (`~/.config/dots/config.toml`, per machine)
- `repo: path` (default `~/.files`, `~` expanded), `profiles: [str]`, `installs: bool` (default `true`; `false` = only link + sync).
- Written once by `dots init` (with short comments), then only edited by the user.

### I.state (`~/.local/state/dots/`)
- `state.toml`: `{ managed_links: BTreeSet<PathBuf> }` (relative paths under `$HOME`).
- `backups/<YYYYMMDD-HHMMSS>/<rel_path>`: automatic copy before `[r]estore` replaces a diverging regular file.

### I.cli (`dots`)
- Rule: one command per intent; flags only change how/how much, never what.
- Global optional override: `--dir <path>`.
- `dots [--dry|--dry-run] [-y|--yes] [-m|--message <msg>] [--on-conflict prompt|abort|adopt|restore]` — daily sync: `git pull --autostash` → reconcile links → `git add -A` + commit (`update: <YYYY-MM-DD HH:MM UTC> from <host>` or `-m`) → changed files summary + push prompt (`[y]es [N]o [d]iff`, `d` pages the outgoing commits' stat + diff and asks again; skipped with `-y`). Never installs. Repos without remote skip pull/push cleanly.
- `dots init [url] [--profile <p>]... [--no-install] [-y|--yes] [--on-conflict prompt|abort|adopt|restore]` — set up this machine once:
  1. Machine config already exists → error (edit it instead).
  2. `url` → clone into repo dir (absent or empty).
  3. Repo dir absent → greenfield: `git init -b main`, `modules/base/`, `dots.toml`, `README.md`.
  4. Repo dir without `dots.toml` → modules from `modules/*`, or else top-level folders that mirror `$HOME` (V23; minus `scripts`, `assets`, `docs`, `setup`, hidden) moved into `modules/` (`git mv`); write inferred `dots.toml` (one profile per module) and stop for review; no module folders → error explaining the layout, nothing written.
  5. Otherwise: suggest profiles (`--profile` or matching `when`); interactively (unless `-y`/non-TTY) typed profiles are added to the suggestions (duplicates ignored), never replace them; empty selection → error; ask installs (unless `--no-install`), write config, link, install if `installs`.
- `dots install [--dry|--dry-run]` — packages of active modules + installs, then their setup scripts.
- `dots link [--dry|--dry-run] [--on-conflict …]` — reconcile symlinks only (no git, no commit).
- `dots status [-v|--verbose]` — read-only overview: config path, repo, OS, profiles, mode, active modules/installs, setup scripts, link counts, git status, available update (V21); `-v` adds the config path, every link (pending first) and the uncommitted files.
- `dots add config <path> -m|--module <name> [--force]` — move existing file/dir under `$HOME` into `<repo>/modules/<module>/<rel>`, create atomic symlink(s), update `state.toml`. Module must be active on this machine. Machine-local overrides (`local.*`, `*.local`) are left out when adding a folder and refused as a single file without `--force`. Warns + confirms (or requires `--force` non-interactively) on files > 1 MB or secret/cache patterns (`.env*`, `hosts.yml`, `*.db`, `*.sqlite`, `id_rsa*`, `id_ed25519*`, `cache/`).
- `dots add setup <name>` — create `setup/<name>.sh` template for a declared module/install; refuses if it exists.
- `dots add module <name> [--profile <p>]` — create `<repo>/modules/<name>/.gitkeep` (if the folder is missing) and append `<name>` to profile `<p>`'s `modules`; without `--profile` create `[profiles.<name>]` (no `when`); a module already listed in a profile but without folder only gets its folder. `dots.toml` is edited as text (comments/layout kept); the edit only counts if the result parses to exactly the old manifest plus the module, otherwise nothing is written and dots says what to add by hand. Atomic write.
- `dots unlink [--dry|--dry-run] [--copy]` — remove the links dots created (tracked in `state.toml`) and prune empty parent dirs, clear `state.toml`. `--copy` replaces each link with a regular copy of its repo file instead.
- `dots check` — read-only, works without machine config: validate `dots.toml` (V14), list each profile's modules/installs and `when` (● = this machine), V22 warnings; if this machine is set up, plan its links (V2) without applying: conflicts warn, hard errors → exit ≠ 0.
- `dots config` — open the machine config in `$VISUAL`/`$EDITOR`/`vi` (non-TTY: print it), then validate it.
- `dots completions <fish|zsh|bash|elvish|powershell>` — completion script on stdout, generated from the clap definition (subcommands, flags, value lists, help texts, file/dir hints); the Homebrew formula installs them via `generate_completions_from_executable`.
- `dots self-update` — replace this binary with the latest GitHub release (system `curl`, `sha256sum`/`shasum`, `tar`; latest = `/releases/latest` redirect). Homebrew/cargo installs: only print `brew upgrade dots` / `cargo install … --force`.
- `install.sh` (repo root): `curl … | sh [-s -- <dots args>]` — release for `uname -s`/`-m`, verified against `SHA256SUMS`, atomically installed to `$DOTS_INSTALL_DIR` (default `~/.local/bin`); `DOTS_VERSION` pins; trailing args run `dots <args>` with the terminal as stdin.

### I.output (terminal)
- One line per result; details only when something changed, conflicts, or fails. Global `-v/--verbose` shows everything (every file, every link, tool output).
- Prefixes: `✓` done (past tense: "Pushed", "Linked"), `!` warning, `?` question, `✗` error. Changed links are listed under their summary: `+` new, `=` healed, `~` relinked, `−` removed, `←` adopted, `→` restored, `·` skipped; at most 10 lines unless `-v`.
- Nothing to do → a single line (`✓ Up to date · 57 links`).
- git and package managers run quietly; their output is shown on failure or with `-v`. Setup scripts keep the terminal (they may prompt).
- Questions: `? <question> <keys>`. Two choices `[y/N]` / `[Y/n]` (uppercase = Enter's default); more choices as words `[y]es [N]o [d]iff`; free text ends in `›` and needs Enter. Key questions take one keypress on a TTY (raw mode via system `stty`, always restored), echo the answer (Enter shows the default), ignore other keys; Ctrl-C / Ctrl-D abort. Without a TTY they read a line.
- Durations only for steps of 1s or more (`12s`, `1m 12s`). Paths under `$HOME` as `~/…`.
- Errors, warnings and questions go to stderr (results to stdout); colours only on a TTY and never with `NO_COLOR`.

## §V
- V1: `--dry` / `--dry-run` is strictly read-only across all subcommands — zero filesystem writes, zero git mutations (no pull/commit/push), zero package installs.
- V2: 3-phase link pipeline (Plan → Decide → Apply) guarantees zero mutations if any hard error exists (duplicate target across simultaneously active modules, foreign symlink, file-vs-dir conflict, non-dir ancestor, ancestor = dir symlink into `<repo>` (folded dir), target path inside `<repo>`).
- V3: Decision collection completes for all regular-file conflicts before Apply begins — aborting (`[q]`, EOF, non-TTY without `--on-conflict`) leaves every file on disk untouched.
- V4: Byte-identical regular files at target path are always silently healed to symlinks (even non-interactively) via atomic temp-symlink + `rename` in target dir.
- V5: Diverging regular files show a unified diff (`git diff --no-index`, colored on TTY, binary-safe); `[a]dopt` atomically updates repo file then atomically replaces target with symlink; `[r]estore` backs up target to `~/.local/state/dots/backups/<ts>/<rel>` before atomic symlink replacement; `[s]kip` leaves target untouched and excludes it from `managed_links`. Uppercase `A`/`R`/`S` apply adopt/restore/skip to all remaining conflicts.
- V6: Ownership check resolves symlink targets lexically (handling dangling links and macOS `/var` → `/private/var` canonicalization) so `dots` detects and normalizes existing relative Stow symlinks into `<repo>` and never deletes foreign symlinks or non-owned regular files during unlink.
- V7: Unlinking (module deactivation, profile switch, deleted repo file) removes stale owned symlinks tracked in `state.toml` (plus files of every inactive module referenced by any profile on first migration run when `state.toml` is empty) and prunes empty parent directories up to — never removing — `$HOME` or `$HOME/.config`. `dots unlink` only touches links tracked in `state.toml` (never links dots did not create).
- V8: Ignore matching skips files/dirs matching either full relative path or any path component from built-in (`.git`, `.gitkeep`, `.DS_Store`) or manifest `ignore` globs without descending into ignored directories.
- V9: `config.toml` and `state.toml` writes are atomic (temp file in same dir + `rename`); dots writes `config.toml` only during `init`.
- V10: `dots install` deduplicates packages in profile order; skips missing managers with a note; `brew` + `cask:` → `brew bundle --file=-` (casks macOS-only); `apt-get update` precedes apt installs; failed `pacman`/`apt`/`mise` batch → retry per package, report each failure; a failed step never stops later steps, overall exit ≠ 0.
- V11: `dots add` refuses paths outside `$HOME`, already-managed links, external symlinks, existing repo collisions, and non-interactive suspicious files without `--force`.
- V12: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` exit 0.
- V13: Read-only paths (`dots status`, every `--dry`) leave `<repo>/.git` byte-identical; ∀ `git` invocation from `src/git.rs` ! env `GIT_OPTIONAL_LOCKS=0` (⊥ index refresh writes).
- V14: `Manifest::load` rejects before any action: profile `installs` entry without `[installs.<name>]`, `[installs.<name>]` with a `modules/<name>/` dir, a repo without `modules/` whose profile modules exist as top-level folders (old layout → `git mv` hint), reserved/invalid names, unknown `os`, unknown keys, bad globs. A missing module folder is only a link warning (git drops empty dirs).
- V15: Only `dots init` evaluates `when`. Every other command uses `config.toml` profiles verbatim; unknown profile → error listing available profiles; missing config → error pointing to `dots init`.
- V16: Setup script protocol: `check` passes → skip (`ok`); else `apply`; with `check`, `check` must pass after `apply` (`applied`) or the script is `failed`; no `apply` → `failed`. Scripts run after all packages, in profile order. `--dry` executes nothing (not even `check`).
- V17: `installs = false` → `init` skips packages + setup scripts; explicit `dots install` still runs, with a notice. `dots` (sync) never installs.
- V18: `dots unlink --copy` replaces every owned link atomically (temp copy in target dir + `rename`) with the repo file's bytes and mode; repo files untouched; dangling owned links are removed; foreign entries untouched (V6).
- V19: (retired with T26.)
- V20: `self-update` replaces the binary only after the archive's SHA-256 matches `SHA256SUMS` and the unpacked binary reports the expected `--version`; unpacked next to the binary, then one `rename`; any failure leaves the old binary byte-identical.
- V21: `dots status` asks GitHub for the latest release once per 24 h (3 s timeout, silent on failure; the check is stamped before the request, so only runs started at the same moment can both ask), caching `checked`/`latest` in `~/.local/state/dots/update-check` — its only write; `DOTS_NO_UPDATE_CHECK` skips the check. dots never updates itself unasked.
- V22: `Manifest::lint` warns (stderr, never fails) on: a module folder or `[modules.<name>]` in no profile, an `[installs.<name>]` in no profile, a profile module without `modules/<name>/` (hint: create it or `dots add module <name>`; only this machine's modules, every profile's in `check`/`init`), `setup/*.sh` naming no unit. Shown once by every command that loads `dots.toml` (one loader). A profile not used by this machine never warns.
- V23: `dots init` on a repo without `dots.toml` and `modules/` treats a top-level folder as a module only if a dotfile or dot-folder sits at its top (`.config`, `.zshrc`; not `.git`/`.gitkeep`/`.DS_Store`); other folders are left in place and named; none → error naming them, nothing changed (a clone made by this `init <url>` is removed again).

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
| T9 | x | Read-only smoke test against real `~/.files` (`dots --dir ~/.files status`, `dots --dir ~/.files link --dry`) | V1, V6, V8 |
| T10 | x | Manifest v2 in `src/manifest.rs`: profiles/modules/installs schema, `when` suggestion, repo validation, built-in ignores, greenfield + inferred templates | I.manifest, V8, V14 |
| T11 | x | Machine config at `~/.config/dots/config.toml` in `src/state.rs`: load/validate/render-once, `select` profiles → active modules/installs | I.config, V9, V15 |
| T12 | x | Linker on selected modules (no `when`), `add` requires active module | I.cli, V2, V6, V7, V8, V11 |
| T13 | x | `src/install.rs` v2: `cask:`, `apt-get update`, per-package retry, `mise`, setup-script protocol, injectable runner | I.manifest, I.setup, V1, V10, V16, V17 |
| T14 | x | CLI v2 in `src/main.rs`: init flow, `config`/`config edit`, `add-setup`, `sync --install`, status | I.cli, V1, V15, V17 |
| T15 | x | Update unit + integration tests for v2 (V14–V17 named tests) | V1–V17 |
| T16 | x | Container e2e: Debian + Arch (`tests/container/`), real installs incl. mise + setup scripts | V10, V16 |
| T17 | . | Migrate `~/.files` to v2 (`dots.toml`, `setup/*.sh`), remove stow scripts, read-only verification first | V1, V6 |
| T18 | x | `dots unlink --copy` (materialize links as regular files) | I.cli, V1, V6, V18 |
| T19 | x | `~/.files` (stow world, branch `main`): `scripts/unstow.sh [--dry] [--copy]`, tool-agnostic (any link into the repo) | V6, V18 |
| T20 | x | CLI cleanup: drop `sync` subcommand + `--install`, `dots config` opens editor, `status -v`, `unlink` only tracked links | I.cli, V1, V7, V17 |
| T21 | x | `dots add config` / `setup` / `module` sub-commands; `add module` edits `dots.toml` via `toml_edit` | I.cli, I.manifest, V9, V11, V14 |
| T22 | x | `init`: write `DOTS.md` if missing; no-module-folders hint | I.cli |
| T23 | x | Full README (concepts, commands, format, fresh/stow/other-layout starts) + `DOTS.md` text | I.cli |
| T24 | x | Modules under `<repo>/modules/`; init moves top-level folders of stow-style repos; old-layout hint; old links normalized to new paths | I.manifest, I.cli, V6, V14 |
| T25 | x | `DOTS.md` kept in sync with the running dots version (marker, sync + init, dry/status report) | I.cli, V1, V19 |
| T26 | x | Remove `DOTS.md` (docs live in the dots README) | I.cli |
| T27 | x | One job per file: `main.rs` CLI + dispatch, `commands.rs` command logic, `config.rs` machine config, `state.rs` link state + backups, `util::write_atomic`, `Git::mv`, setup template beside the setup protocol in `install.rs` | V12 |
| T28 | x | Warn about setup scripts without a module/install of that name | I.setup |
| T29 | x | Release pipeline: release-please (Conventional Commits → release PR → tag + GitHub release), 4 targets attached, Homebrew formula pushed to `emsrdl/homebrew-tap` (`.github/scripts/formula.sh`, rendered in CI), PR title check | I.cli |
| T30 | . | Repo settings (owner): `HOMEBREW_TAP_TOKEN` secret (fine-grained, `emsrdl/homebrew-tap` contents read/write); squash commit title = PR title; `protect-main` requires PR + `Check (ubuntu-latest)`, `Check (macos-latest)`, `Conventional PR title`; required `RELEASE_PLEASE_TOKEN` (fine-grained, `emsrdl/dots` contents + pull requests read/write) so release PRs trigger CI; the release workflow fails without it | — |
| T31 | . | First release `v0.1.0` (merge the first release PR) | — |
| T32 | x | Workflow hardening: actions pinned to commit SHAs, least-privilege `permissions` per job, no persisted checkout credentials where unneeded, build provenance attestations, Dependabot (actions + cargo, grouped, conventional prefixes) | — |
| T33 | x | `add config` keeps machine-local overrides (`local.*`, `*.local`) out of the repo | I.cli, V11 |
| T34 | x | Release PR auto-merges (squash) when checks pass; requires repo setting *Allow auto-merge*; repo variable `RELEASE_AUTO_MERGE=false` switches to manual | — |
| T35 | x | Revert T34: release PRs are merged by hand (overview, batching, fewer moving parts) | — |
| T36 | x | Immutable-release-safe pipeline: release-please creates a draft; builds use the release `sha`; binaries + `SHA256SUMS` attached before publishing | — |
| T37 | x | Release job: release-please creates the release only (`skip-github-pull-request`), the workflow tags the release commit, then release-please plans the next PR (`skip-github-release`); action v5 (Node 24) | — |
| T38 | x | `schema.json` for `dots.toml` (Taplo / Even Better TOML); `dots init` writes the `#:schema` line | I.manifest |
| T39 | x | Minimal output for every command (I.output): `ui` module, quiet git and package managers, global `-v` | I.output, I.cli, V1 |
| T40 | x | `install.sh` one-liner (+ bootstrap `-s -- init <url>`), `dots self-update`, daily update hint in `dots status`; docs: Updating, systemd timer, mise | I.cli, V20, V21 |
| T41 | x | `dots check` (manifest + link plan, read-only), V22 lint warnings, `dots add module` creates a listed module's missing folder | I.cli, V2, V14, V22 |
| T42 | x | Structure: `src/commands/` one file per intent, `src/linker/add.rs` for `dots add config`; public items limited to what other modules use; terminal colors/TTY in `ui`, own paths in `config`/`state`; shared `replace_atomic`, `Linker::preview`, git `exec`, `with_terminal`/`repo_dir`; `OnConflict` as clap value; dead `Plan.warnings` removed | V12 |
| T43 | x | Lean pass: diffs via `git diff --no-index` (drop `similar`), update check without lock file, `Selection::units` inlined; §C deps corrected | V5, V21 |
| T44 | x | Drop `toml_edit`: `add module` edits `dots.toml` as text, verified by re-parsing | I.cli, V14 |
| T45 | x | Shell completions (`dots completions <shell>`, `clap_complete`), help texts for every argument and value, Homebrew formula installs them | I.cli |

## §B
| id | date | cause | fix |
| --- | --- | --- | --- |
| B1 | 2026-12-09 | `git status` during `--dry`/`status` rewrote racily-clean `.git/index` (timing-dependent) → V1 broken | V13 |
| B2 | 2026-12-09 | clap `args_conflicts_with_subcommands` also rejected global `--dir` before a subcommand (`dots --dir X status`) → I.cli broken | I.cli (test `global_dir_flag_works_with_subcommands`) |
| B3 | 2026-12-09 | V14 rejected a manifest whose module folder was missing; git drops empty dirs, so a fresh clone of a valid repo failed `dots init` | V14 (missing module folder → warning; test `sync_pushes_and_second_machine_clones`, `v14_invalid_manifest_is_rejected_before_any_action`) |
| B4 | 2026-12-09 | fresh machine already had `~/.gitconfig` (e.g. from `gh auth login`); non-TTY `dots init` aborted with a hint to pass `--on-conflict`, which `init` did not accept | I.cli (`init --on-conflict`; test `init_conflict_hint_is_actionable`) |
| B5 | 2026-12-09 | release workflow read the release PR number from release-please's `pr` output, which is empty when the PR is only updated → `fromJSON('')` failed the job | T34 (find the PR by its `autorelease: pending` label) |
| B6 | 2026-12-10 | release-please published v0.1.0 before binaries were attached; with immutable releases the upload was rejected (HTTP 422), leaving v0.1.0 without assets | T36 (draft release, build from `sha`, attach, then publish) |
| B7 | 2026-12-10 | with draft releases, release-please planned the next release PR in the same run as the untagged 0.1.1 draft, fell back to `bootstrap-sha` and opened a spurious 0.2.0 PR re-listing released commits (flagged by Copilot on #7, missed before merge) | T37 (release, tag, then plan the PR in a separate step) |
| B8 | 2026-12-10 | `dots init <url>` with the wrong URL cloned a code repo (the dots source), took every top-level folder for a stow package and moved `src`, `tests` into `modules/` | V23 (test `v23_init_only_moves_folders_that_mirror_home`) |
