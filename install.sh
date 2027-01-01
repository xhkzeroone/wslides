#!/bin/sh
# Install WSlides for the current user only (nothing outside $HOME):
#   ~/.local/bin/wslides, its .desktop file and icon.
# Usage: ./install.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
cd "$here"
cargo build --release
bin="${XDG_BIN_HOME:-$HOME/.local/bin}"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/scalable/apps" "$data/icons/hicolor/16x16/apps"
# a running service keeps the old binary: stop it, start the new one below
"$bin/wslides" --quit >/dev/null 2>&1 && restart=1 || restart=0
install -m 755 target/release/wslides "$bin/wslides"
# absolute Exec path: works even when ~/.local/bin is not in the PATH of Plasma
sed -e "s|^Exec=wslides|Exec=$bin/wslides|" -e "s|^X-W11-Tile=wslides|X-W11-Tile=$bin/wslides|" "$here/assets/wslides.desktop" > "$data/applications/wslides.desktop"
chmod 644 "$data/applications/wslides.desktop"
install -m 644 "$here/assets/wslides.svg" "$data/icons/hicolor/scalable/apps/wslides.svg"
# the 16 px drawing of the same icon (flat glyph, for the panel and small lists)
install -m 644 "$here/assets/wslides-16.svg" "$data/icons/hicolor/16x16/apps/wslides.svg"
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$data/icons/hicolor" 2>/dev/null || true
command -v update-desktop-database >/dev/null && update-desktop-database "$data/applications" || true
# refresh KDE's app cache so the launcher sees it at once
command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
# the autostart entry (if on) points at the installed binary
[ -f "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/wslides.desktop" ] && \
  sed -i "s|^Exec=.*|Exec=\"$bin/wslides\" --daemon|" "${XDG_CONFIG_HOME:-$HOME/.config}/autostart/wslides.desktop"
[ "$restart" = 1 ] && (setsid "$bin/wslides" --daemon >/dev/null 2>&1 &)
echo "Installed: $bin/wslides"
