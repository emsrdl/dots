# Agent Guidelines

- `SPEC.md` is the source of truth for architecture, interfaces (`§I`), invariants (`§V`), and ordered tasks (`§T`).
- Keep dependencies minimal (no `libgit2`/`git2`; use system `git`, stdlib `IsTerminal`, `HOME` env var).
- Never weaken data-loss safety invariants (`V1`–`V7`, `V9`, `V11`).
- Verification oracle before marking any task done:
  ```bash
  cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
  ```
