# Agent Guidelines

- `SPEC.md` is the source of truth for architecture, interfaces (`§I`), invariants (`§V`), and ordered tasks (`§T`).
- Keep dependencies minimal (no `libgit2`/`git2`; use system `git`, stdlib `IsTerminal`, `HOME` env var).
- Never weaken data-loss safety invariants (`V1`–`V7`, `V9`, `V11`).
- Verification oracle before marking any task done:
  ```bash
  cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
  ```
- Workflow: never commit to `main`; one branch per change (`feat/…`, `fix/…`, `docs/…`), pull request into `main`, CI must pass.
- Versioning: semver in `Cargo.toml`; bump it in the PR that should ship. Releases are tags `vX.Y.Z` on `main` (must equal `Cargo.toml`); `.github/workflows/release.yml` builds, publishes, and updates `emsrdl/homebrew-tap`.
- Real installs on Linux: `tests/container/run.sh` (Docker) before changing `src/install.rs`.
