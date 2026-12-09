# Contributing

## Develop

```bash
cargo run -- status                 # run from source (args after `--` go to dots)
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
tests/container/run.sh              # real package installs on Debian and Arch (needs Docker)
```

dots reads `$HOME` from the environment, so `HOME=$(mktemp -d) cargo run -- init` tries anything without touching your real machine. Design, interfaces, and invariants live in [SPEC.md](SPEC.md); every change keeps its `§V` invariants and their tests green.

## Pull requests

- One branch per change, pull request into `main`, squash merge.
- The PR title becomes the commit and must follow [Conventional Commits](https://www.conventionalcommits.org): `fix:` (patch release), `feat:` (minor), `feat!:` (breaking), or `docs:` `chore:` `test:` `ci:` `refactor:` (no release).
- Required checks: `Check (ubuntu-latest)`, `Check (macos-latest)`, `Conventional PR title`, CodeQL.

## Releases

Releases are automatic ([release-please](https://github.com/googleapis/release-please)):

1. After a `feat:` or `fix:` merge, the release bot opens a release PR with the next version in `Cargo.toml` and new `CHANGELOG.md` entries (never edit either by hand), and turns on auto-merge.
2. Once its checks pass, the release PR merges itself: that tags `vX.Y.Z` and creates the GitHub release; `.github/workflows/release.yml` builds macOS (arm64, x86_64) and static Linux (x86_64, arm64) binaries, attests their provenance, attaches them with `SHA256SUMS`, and updates the formula in [emsrdl/homebrew-tap](https://github.com/emsrdl/homebrew-tap).

Requires the repository setting *Allow auto-merge*. To release by hand instead, set the repository variable `RELEASE_AUTO_MERGE=false` (`gh variable set RELEASE_AUTO_MERGE --body false`) and merge release PRs yourself. Repository secrets for the release workflow:

| Secret | Token scope |
| --- | --- |
| `RELEASE_PLEASE_TOKEN` | fine-grained, `emsrdl/dots`: Contents + Pull requests read/write (release PRs must trigger CI) |
| `HOMEBREW_TAP_TOKEN` | fine-grained, `emsrdl/homebrew-tap`: Contents read/write |

Dependabot opens grouped weekly updates for GitHub Actions (`ci:`) and crates (`fix:`, so dependency fixes ship as patch releases). Actions are pinned to commit SHAs; Dependabot keeps them current.
