#!/usr/bin/env bash
set -euo pipefail

pkill -f "apple-music-daemon" 2>/dev/null || true
pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
sleep 0.3

"$HOME/.local/bin/apple-music-daemon" >/tmp/amfl-phase3.log 2>&1 &
DPID=$!
trap 'kill "$DPID" 2>/dev/null || true' EXIT
sleep 1.5

echo "[1/4] Verify DesktopEntry & StartupWMClass alignment:"
busctl --user get-property org.mpris.MediaPlayer2.apple_music_linux /org/mpris/MediaPlayer2 org.mpris.MediaPlayer2 DesktopEntry
grep -E "^(Name|Icon|StartupWMClass)=" "$HOME/.local/share/applications/com.applemusic.Linux.desktop"

echo ""
echo "[2/4] Verify org.applemusic.Linux.Daemon D-Bus properties for GNOME Popover:"
busctl --user get-property org.mpris.MediaPlayer2.apple_music_linux /org/mpris/MediaPlayer2 org.applemusic.Linux.Daemon ActiveEqPreset
busctl --user get-property org.mpris.MediaPlayer2.apple_music_linux /org/mpris/MediaPlayer2 org.applemusic.Linux.Daemon AccentColor

echo ""
echo "[3/4] Verify CycleEqPreset() over D-Bus:"
busctl --user call org.mpris.MediaPlayer2.apple_music_linux /org/mpris/MediaPlayer2 org.applemusic.Linux.Daemon CycleEqPreset
busctl --user get-property org.mpris.MediaPlayer2.apple_music_linux /org/mpris/MediaPlayer2 org.applemusic.Linux.Daemon ActiveEqPreset

echo ""
echo "[4/4] Verify GNOME Shell Extension files installed:"
ls -la "$HOME/.local/share/gnome-shell/extensions/apple-music-topbar@apple-music-for-linux.local/"
