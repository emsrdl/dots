#!/usr/bin/env bash
set -euo pipefail

case "$1" in
  debian) apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq git curl ca-certificates >/dev/null ;;
  arch)
    # pacman's syscall sandbox fails under amd64 emulation
    sed -i 's/^#DisableSandbox/DisableSandbox/' /etc/pacman.conf
    grep -q '^DisableSandbox' /etc/pacman.conf || sed -i '/^\[options\]/a DisableSandbox' /etc/pacman.conf
    pacman -Sy --noconfirm --needed git curl >/dev/null
    ;;
esac
curl -fsSL https://mise.run | sh >/dev/null
git config --global user.name t
git config --global user.email t@example.invalid
git config --global init.defaultBranch main

cp -r /t/fixture /tmp/fixture
git -C /tmp/fixture init -q
git -C /tmp/fixture add -A
git -C /tmp/fixture commit -qm init
cd ~

fail() { echo "FAIL: $*"; exit 1; }

set +e
dots init /tmp/fixture -y 2>&1 | tee /tmp/out1
rc=${PIPESTATUS[0]}
set -e
[ "$rc" -ne 0 ] || fail "bogus package must make init exit non-zero"
grep -q "bogus-pkg-dots-test" /tmp/out1 || fail "bogus package not reported"
for p in base "$1"; do
  grep -q "^profiles = .*\"$p\"" ~/.config/dots/config.toml || fail "profile $p not suggested"
done
command -v tmux >/dev/null || fail "tmux missing (per-package retry)"
~/.local/share/mise/shims/fzf --version >/dev/null || fail "fzf missing (mise)"
[ -L ~/.config/dots-test/hello.txt ] || fail "link missing"
[ -f ~/setup-ran ] || fail "setup script did not run"

dots install 2>&1 | tee /tmp/out2 || true
grep -q "ok (already set up)" /tmp/out2 || fail "setup script not idempotent"
echo "PASS $1"
