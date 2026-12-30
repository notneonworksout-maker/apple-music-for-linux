#!/usr/bin/env bash
# Install a verified, precompiled Lumen preview without building, launching,
# changing system packages, enabling extensions, or touching user preferences.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
id="$(cat "$root/BUILD_ID")"
[[ "$id" =~ ^[0-9a-f]{40}$ ]] || { echo "Invalid release build ID" >&2; exit 1; }
(cd "$root" && sha256sum --strict -c SHA256SUMS)
base="${XDG_DATA_HOME:-$HOME/.local/share}/lumen-music"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
release="$base/releases/$id"
mkdir -p "$base/releases" "$base/backups" "$apps"
stage="$(mktemp -d "$base/releases/.staging.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
mkdir -p "$stage/bin" "$stage/assets"
for f in apple-music-daemon apple-music-ui amctl apple-music-linux; do
    install -m 755 "$root/bin/$f" "$stage/bin/$f"
done
install -m 644 "$root/assets/icon.svg" "$stage/assets/icon.svg"
install -m 644 "$root/BUILD_ID" "$root/SHA256SUMS" "$stage/"
(cd "$stage" && sha256sum --strict -c SHA256SUMS)
if [[ -e "$release" ]]; then
    (cd "$release" && sha256sum --strict -c "$root/SHA256SUMS")
else
    mv -T "$stage" "$release"
fi
desktop="$apps/com.applemusic.Linux.desktop"
legacy="$apps/apple-music-for-linux.desktop"
backup="$base/backups/$(date -u +%Y%m%dT%H%M%S)-$$"
mkdir -p "$backup"
if [[ -f "$desktop" ]]; then cp -a "$desktop" "$backup/"; fi
# Preserve an older app launcher without leaving duplicate menu entries.
retire_legacy=false
if [[ -f "$legacy" ]] && grep -Eq '^Exec=.*apple-music-' "$legacy"; then
    cp -a "$legacy" "$backup/"; retire_legacy=true
fi
linktmp="$base/.current-$$"
ln -s "releases/$id" "$linktmp"
mv -Tf "$linktmp" "$base/current"
desktop_tmp="$(mktemp "$apps/.lumen-desktop.XXXXXX")"
cat > "$desktop_tmp" <<ENTRY
[Desktop Entry]
Name=Lumen Music
GenericName=Music
Comment=Independent Lumen music interface with official Apple Music browser connection
Exec="$base/current/bin/apple-music-linux"
Icon=$base/current/assets/icon.svg
Terminal=false
Type=Application
Categories=AudioVideo;Audio;Player;Music;
Keywords=Lumen;Apple;Music;Audio;Player;
StartupWMClass=com.applemusic.Linux
ENTRY
chmod 644 "$desktop_tmp"
mv -f "$desktop_tmp" "$desktop"
if [[ "$retire_legacy" == true ]]; then mv "$legacy" "$backup/retired-apple-music-for-linux.desktop"; fi
echo "Installed Lumen $id"
echo "GNOME launcher: $desktop"
echo "Previous entries: $backup"
echo "No application or browser was launched."
