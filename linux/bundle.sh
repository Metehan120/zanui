#!/bin/sh
# Builds ZanUI and packs it for a release, with its installer, icons and licenses.
# Usage: linux/bundle.sh [--local] [options for cargo build]
# Makes target/bundle/zanui-linux-<arch>.tar.gz
#
# A build needs the glibc of the system it was made on, or a newer one. So it is made on Ubuntu 22.04
# with Podman, to also run on older systems. With --local it is made on this one.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

if [ "${1:-}" = --local ]; then
    shift
else
    if ! command -v podman >/dev/null; then
        echo "Install Podman first, or use --local to build for systems as new as this one." >&2
        exit 1
    fi
    podman build -t zanui-build - <<'EOF'
FROM docker.io/library/ubuntu:22.04
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential ca-certificates curl git pkg-config && rm -rf /var/lib/apt/lists/*
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
ENV PATH="/root/.cargo/bin:$PATH"
EOF
    mkdir -p target/container target/bundle
    # Compiled files are kept apart, as those of another system don't mix with these.
    # --init makes Ctrl+C stop it.
    podman run --rm --init --security-opt label=disable \
        -v "$root:/src" -w /src \
        -v zanui-build-registry:/root/.cargo/registry \
        -e CARGO_TARGET_DIR=/src/target/container \
        zanui-build linux/bundle.sh --local "$@"
    cp target/container/bundle/zanui-linux-*.tar.gz target/bundle/
    echo "Copied to $root/target/bundle"
    exit
fi

target=${CARGO_TARGET_DIR:-"$root/target"}
version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
name="zanui-linux-$(uname -m | tr _ -)"
out="$target/bundle"
archive="$out/$name.tar.gz"

cargo build --release --locked --bin zanui "$@"

mkdir -p "$out"
work=$(mktemp -d "$out/work.XXXXXX")
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
stage="$work/$name"

install -Dm755 "$target/release/zanui" "$stage/zanui"
install -m755 linux/install.sh linux/uninstall.sh "$stage"
install -m644 linux/zanui.desktop LICENSE THIRD_PARTY_NOTICES.md "$stage"
install -Dm644 -t "$stage/icons" docs/icons/zanui.svg docs/icons/zanui-[0-9]*.png
# Where THIRD_PARTY_NOTICES.md links to them.
install -Dm644 -t "$stage/docs/licenses" docs/licenses/*.txt
install -Dm644 -t "$stage/font" font/ZanUIFallback-OFL.txt

cat >"$stage/README.txt" <<EOF
ZanUI $version

Run it:      ./zanui
Install it:  ./install.sh
Remove it:   ./uninstall.sh

install.sh copies ZanUI to ~/.local/bin and adds it to your app menu. It
doesn't need root. You can delete this folder afterwards, but keep
uninstall.sh in case you want to remove ZanUI later. Removing it keeps your
library and settings.

ZanUI is free software under the GNU GPL, version 3 or later. See LICENSE and
THIRD_PARTY_NOTICES.md. The source code of this version is at
https://github.com/Metehan120/zanui/tree/$version
EOF
chmod 644 "$stage/README.txt"

tar --sort=name --owner=0 --group=0 --numeric-owner -C "$work" -czf "$work/archive" "$name"
mv "$work/archive" "$archive"

echo
echo "Packed ZanUI $version: $archive ($(du -h "$archive" | cut -f1))"
sha256sum "$archive" | cut -d' ' -f1 | sed 's/^/SHA-256: /'
if command -v objdump >/dev/null; then
    glibc=$(objdump -T "$stage/zanui" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -n 1)
    [ -z "$glibc" ] || echo "Needs glibc ${glibc#GLIBC_} or newer."
fi
if [ -n "$(git status --porcelain 2>/dev/null)" ]; then
    echo "Warning: this includes changes that aren't committed." >&2
fi
