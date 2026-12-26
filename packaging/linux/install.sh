#!/bin/sh
# Installs ZinRustin for the current user: the window (zinrustin) and
# the command line (zin) in ~/.local/bin,
# plus a menu entry and an icon. Run it from the unpacked folder.
set -e
here=$(cd "$(dirname "$0")" && pwd)
bin="${XDG_BIN_HOME:-$HOME/.local/bin}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/256x256/apps" "$data/icons/hicolor/512x512/apps"
install -m 755 "$here/zinrustin" "$bin/zinrustin"
install -m 755 "$here/zin" "$bin/zin"
install -m 644 "$here/zinrustin-256.png" "$data/icons/hicolor/256x256/apps/zinrustin.png"
install -m 644 "$here/zinrustin-512.png" "$data/icons/hicolor/512x512/apps/zinrustin.png"
sed "s|^Exec=zinrustin|Exec=$bin/zinrustin|" "$here/zinrustin.desktop" > "$data/applications/zinrustin.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" >/dev/null 2>&1 || true
echo "Installed ZinRustin to $bin/zinrustin. It is also in your applications menu."
