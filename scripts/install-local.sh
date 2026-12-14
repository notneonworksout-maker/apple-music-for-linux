#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DAEMON_SRC="$ROOT_DIR/target/release/apple-music-daemon"
UI_SRC="$ROOT_DIR/target/release/apple-music-ui"
CLI_SRC="$ROOT_DIR/target/release/amctl"
TUI_SRC="$ROOT_DIR/target/release/am-tui"

mkdir -p "$HOME/.local/bin" \
         "$HOME/.local/share/applications" \
         "$HOME/.local/share/icons/hicolor/512x512/apps" \
         "$HOME/.config/apple-music-for-linux/themes" \
         "$HOME/.local/share/gnome-shell/extensions/apple-music-topbar@apple-music-for-linux.local"

install -m 755 "$DAEMON_SRC" "$HOME/.local/bin/apple-music-daemon"
[ -f "$UI_SRC" ] && install -m 755 "$UI_SRC" "$HOME/.local/bin/apple-music-ui"
[ -f "$CLI_SRC" ] && install -m 755 "$CLI_SRC" "$HOME/.local/bin/amctl"
[ -f "$TUI_SRC" ] && install -m 755 "$TUI_SRC" "$HOME/.local/bin/am-tui"
chmod +x "$ROOT_DIR/scripts/"*.sh "$ROOT_DIR/scripts/rpc.py" 2>/dev/null || true

# Launcher starts daemon + headless Widevine worker (and GTK4 UI once Phase 4 is built)
cat > "$HOME/.local/bin/apple-music-linux" <<EOF
#!/usr/bin/env bash
export AMFL_ROOT="$ROOT_DIR"
if ! pgrep -f "apple-music-daemon" >/dev/null 2>&1; then
    "$HOME/.local/bin/apple-music-daemon" --spawn-worker >/tmp/amfl-daemon.log 2>&1 &
    sleep 1
fi
if [ -x "$HOME/.local/bin/apple-music-ui" ]; then
    exec "$HOME/.local/bin/apple-music-ui" "\$@"
else
    wait
fi
EOF
chmod +x "$HOME/.local/bin/apple-music-linux"

# Remove stale desktop/icon files so GNOME never shows duplicate dock icons
rm -f "$HOME/.local/share/applications/apple-music-for-linux.desktop" \
      "$HOME/.local/share/icons/hicolor/scalable/apps/apple-music-for-linux.svg"

cp "$ROOT_DIR/assets/icons/apple-music-for-linux.png" \
   "$HOME/.local/share/icons/hicolor/512x512/apps/com.applemusic.Linux.png"
cp "$ROOT_DIR/assets/icons/apple-music-for-linux.png" \
   "$HOME/.local/share/icons/hicolor/512x512/apps/apple-music-for-linux.png"

sed "s|^Exec=apple-music-|Exec=$HOME/.local/bin/apple-music-|g" \
    "$ROOT_DIR/assets/com.applemusic.Linux.desktop" \
    > "$HOME/.local/share/applications/com.applemusic.Linux.desktop"

cp "$ROOT_DIR/gnome-extension/metadata.json" \
   "$ROOT_DIR/gnome-extension/extension.js" \
   "$ROOT_DIR/gnome-extension/stylesheet.css" \
   "$HOME/.local/share/gnome-shell/extensions/apple-music-topbar@apple-music-for-linux.local/"

if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
fi

echo "Installed Apple Music for Linux!"
echo " - Desktop Entry:   $HOME/.local/share/applications/com.applemusic.Linux.desktop"
echo " - Icon:            $HOME/.local/share/icons/hicolor/512x512/apps/com.applemusic.Linux.png"
echo " - Rust Daemon:     $HOME/.local/bin/apple-music-daemon"
echo " - GNOME Extension: apple-music-topbar@apple-music-for-linux.local"
