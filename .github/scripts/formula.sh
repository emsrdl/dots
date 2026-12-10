#!/usr/bin/env bash
# Print the Homebrew formula for a release. Usage: formula.sh <version> <SHA256SUMS> [owner/repo]
set -euo pipefail

version=$1
sums=$2
repo=${3:-emsrdl/dots}
tag="v$version"
base="https://github.com/$repo/releases/download/$tag"

sha() {
    local s
    s=$(awk -v t="dots-$tag-$1.tar.gz" '$2 == t {print $1}' "$sums")
    [[ -n $s ]] || { echo "no checksum for $1 in $sums" >&2; exit 1; }
    echo "$s"
}

mac_arm=$(sha aarch64-apple-darwin)
mac_intel=$(sha x86_64-apple-darwin)
linux_arm=$(sha aarch64-unknown-linux-musl)
linux_intel=$(sha x86_64-unknown-linux-musl)

cat <<RUBY
class Dots < Formula
  desc "Dotfiles manager: file-level symlinks, profiles, packages and git sync"
  homepage "https://github.com/$repo"
  license "MIT"

  on_macos do
    on_arm do
      url "$base/dots-$tag-aarch64-apple-darwin.tar.gz"
      sha256 "$mac_arm"
    end
    on_intel do
      url "$base/dots-$tag-x86_64-apple-darwin.tar.gz"
      sha256 "$mac_intel"
    end
  end

  on_linux do
    on_arm do
      url "$base/dots-$tag-aarch64-unknown-linux-musl.tar.gz"
      sha256 "$linux_arm"
    end
    on_intel do
      url "$base/dots-$tag-x86_64-unknown-linux-musl.tar.gz"
      sha256 "$linux_intel"
    end
  end

  def install
    bin.install "dots"
    generate_completions_from_executable(bin/"dots", "completions")
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/dots --version")
    assert_match "complete -c dots", shell_output("#{bin}/dots completions fish")
  end
end
RUBY
