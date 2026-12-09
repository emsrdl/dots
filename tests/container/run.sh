#!/usr/bin/env bash
# Real installs on Debian and Arch containers. Usage: tests/container/run.sh [debian|arch]...
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD

build() {
  local arch=$1
  docker run --rm --platform "linux/$arch" \
    -v "$root":/src -v "dots-cargo-$arch":/usr/local/cargo/registry -v "dots-target-$arch":/target \
    -w /src rust:1 \
    sh -c "cargo build -q --release --target-dir /target && cp /target/release/dots /src/target/dots-linux-$arch"
}

check() {
  local distro=$1 image=$2 arch=$3
  [ -x "target/dots-linux-$arch" ] || build "$arch"
  docker run --rm --platform "linux/$arch" \
    -v "$root/target/dots-linux-$arch":/usr/local/bin/dots:ro \
    -v "$root/tests/container":/t:ro \
    "$image" bash /t/inside.sh "$distro"
}

distros=("$@")
[ ${#distros[@]} -gt 0 ] || distros=(debian arch)
native=$(uname -m | sed 's/x86_64/amd64/;s/aarch64/arm64/')

mkdir -p target
rm -f target/dots-linux-*
for distro in "${distros[@]}"; do
  case $distro in
    debian) check debian debian:trixie "$native" ;;
    arch) check arch archlinux:latest amd64 ;;
    *) echo "unknown distro: $distro" >&2; exit 2 ;;
  esac
done
