#!/bin/sh
# Install dots from GitHub releases: https://github.com/emsrdl/dots
#
#   curl -fsSL https://raw.githubusercontent.com/emsrdl/dots/main/install.sh | sh
#   curl -fsSL … | sh -s -- init git@github.com:you/dotfiles.git    # install, then run `dots init <url>`
#
# DOTS_VERSION      version to install (default: latest)
# DOTS_INSTALL_DIR  where to put the binary (default: ~/.local/bin)
#
# The archive is verified against the release's SHA256SUMS before anything is
# installed. Update later with `dots self-update`.

set -eu

say() { printf '%s\n' "$*"; }
fail() {
	printf '✗ %s\n' "$*" >&2
	exit 1
}
need() { command -v "$1" >/dev/null 2>&1 || fail "need $1"; }

# Everything runs inside main, so a partially downloaded script does nothing.
main() {
	repo=https://github.com/emsrdl/dots
	dir=${DOTS_INSTALL_DIR:-$HOME/.local/bin}

	case "$(uname -s)" in
	Darwin) os=apple-darwin ;;
	Linux) os=unknown-linux-musl ;;
	*) fail "no prebuilt dots for $(uname -s); build it with cargo" ;;
	esac
	case "$(uname -m)" in
	x86_64 | amd64) arch=x86_64 ;;
	arm64 | aarch64) arch=aarch64 ;;
	*) fail "no prebuilt dots for $(uname -m); build it with cargo" ;;
	esac
	need curl
	need tar
	if command -v sha256sum >/dev/null 2>&1; then
		sha() { sha256sum "$1" | cut -d' ' -f1; }
	elif command -v shasum >/dev/null 2>&1; then
		sha() { shasum -a 256 "$1" | cut -d' ' -f1; }
	else
		fail "need sha256sum or shasum"
	fi

	version=${DOTS_VERSION:-}
	if [ -z "$version" ]; then
		url=$(curl -fsSLI -o /dev/null -w '%{url_effective}' "$repo/releases/latest") ||
			fail "could not reach GitHub"
		version=${url##*/tag/}
	fi
	version=v${version#v}
	name=dots-$version-$arch-$os

	tmp=$(mktemp -d)
	staged=
	trap 'rm -rf "$tmp" ${staged:+"$staged"}' EXIT
	get() { curl -fsSL --proto '=https' --tlsv1.2 -o "$tmp/$1" "$repo/releases/download/$version/$1"; }
	get "$name.tar.gz" || fail "download of $name.tar.gz failed (does $version exist?)"
	get SHA256SUMS || fail "download of SHA256SUMS failed"

	want=$(awk -v f="$name.tar.gz" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
	[ -n "$want" ] || fail "$name.tar.gz is not in SHA256SUMS"
	[ "$(sha "$tmp/$name.tar.gz")" = "$want" ] || fail "checksum mismatch; nothing installed"

	tar -xzf "$tmp/$name.tar.gz" -C "$tmp"
	mkdir -p "$dir"
	# Stage a unique file next to the target, then rename: atomic, even over a
	# running dots, and safe against concurrent installs.
	staged=$(mktemp "$dir/.dots.XXXXXX")
	cp "$tmp/$name/dots" "$staged"
	chmod 755 "$staged"
	mv -f "$staged" "$dir/dots"
	staged=
	say "✓ Installed dots ${version#v} to $dir/dots"

	case ":$PATH:" in
	*":$dir:"*) ;;
	*) say "! $dir is not on your PATH; add it to your shell config" ;;
	esac

	rm -rf "$tmp"
	trap - EXIT
	if [ $# -gt 0 ]; then
		# stdin is this script when piped into sh: give dots the terminal back.
		if [ ! -t 0 ] && (: </dev/tty) 2>/dev/null; then
			exec "$dir/dots" "$@" </dev/tty
		fi
		exec "$dir/dots" "$@"
	fi
}

main "$@"
