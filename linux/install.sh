#!/bin/sh
# Installs ZanUI for the current user, with its icon and an entry in the app menu.
# Works from the release archive and from the source code.
# Usage: install.sh [path to the zanui binary]
set -eu

here=$(cd "$(dirname "$0")" && pwd)
if [ -d "$here/icons" ]; then
    binary="$here/zanui"
    icons="$here/icons"
else
    binary="$here/../target/release/zanui"
    icons="$here/../docs/icons"
fi
binary=${1:-"$binary"}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin="$HOME/.local/bin"

if [ ! -f "$binary" ]; then
    echo "No ZanUI at $binary. Build it first, or give the path to it." >&2
    exit 1
fi

install -Dm755 "$binary" "$bin/zanui"
install -Dm644 "$icons/zanui.svg" "$data/icons/hicolor/scalable/apps/zanui.svg"
for size in 16 32 48 64 128 256 512; do
    install -Dm644 "$icons/zanui-$size.png" "$data/icons/hicolor/${size}x$size/apps/zanui.png"
done

# The full path, as ~/.local/bin is not always in PATH.
mkdir -p "$data/applications"
while IFS= read -r line; do
    case $line in
    Exec=*) printf 'Exec="%s"\n' "$bin/zanui" ;;
    *) printf '%s\n' "$line" ;;
    esac
done <"$here/zanui.desktop" >"$data/applications/zanui.desktop"

if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$data/applications" || true
fi
echo "Installed ZanUI to $bin/zanui. It is in your app menu now."
