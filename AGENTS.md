# Agent Guidelines

- `SPEC.md` is the source of truth for architecture, interfaces (`§I`), invariants (`§V`), and ordered tasks (`§T`).
- Keep dependencies minimal (no `libgit2`/`git2`; use system `git`, stdlib `IsTerminal`, `HOME` env var).
- Never weaken data-loss safety invariants (`V1`–`V7`, `V9`, `V11`).
- Verification oracle before marking any task done:
  ```bash
  cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
  ```
- Workflow: never commit to `main`; one branch per change, pull request into `main`, squash merge. PR titles follow Conventional Commits (`feat:`, `fix:`, `feat!:`, `docs:`, `chore:`, `test:`, `ci:`, `refactor:`), checked in CI; the title becomes the commit message.
- Versioning/releases: release-please (`release-please-config.json`, `.release-please-manifest.json`) derives the semver bump from those commits and keeps a release PR open; the maintainer merges it when a release should ship, which tags `vX.Y.Z` and `.github/workflows/release.yml` builds, attaches binaries, and updates `emsrdl/homebrew-tap`. Never edit the version or `CHANGELOG.md` by hand.
- Real installs on Linux: `tests/container/run.sh` (Docker) before changing `src/install.rs`.
- Development, PR, and release details for humans: `CONTRIBUTING.md`. User docs: `README.md` (keep it focused on users).
