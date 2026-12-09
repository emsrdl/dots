## What and why

<!-- One or two sentences. Title: `feat:`, `fix:`, `docs:`, `chore:`, `ci:`, `refactor:`, `test:` (see CONTRIBUTING.md). -->

## Checklist

- [ ] `cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test`
- [ ] Tests cover the change (named after the `§V` invariant where one applies)
- [ ] `tests/container/run.sh` if `src/install.rs` changed
- [ ] `SPEC.md` and docs updated if behaviour changed
