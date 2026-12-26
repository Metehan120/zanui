#!/bin/sh
# Removes what linux/install.sh installed. Your library and settings are kept.
set -eu

data=${XDG_DATA_HOME:-"$HOME/.local/share"}

rm -f "$HOME/.local/bin/zanui" \
    "$data/applications/zanui.desktop" \
    "$data/icons/hicolor/scalable/apps/zanui.svg"
for size in 16 32 48 64 128 256 512; do
    rm -f "$data/icons/hicolor/${size}x$size/apps/zanui.png"
done

if command -v update-desktop-database >/dev/null && [ -d "$data/applications" ]; then
    update-desktop-database "$data/applications" || true
fi
echo "Removed ZanUI. Your library and settings are still in $data/zanui."
