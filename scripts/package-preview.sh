#!/usr/bin/env bash
# Package previously compiled release binaries. This does not build or launch.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
release="${1:-$root/target/release}"
out="${2:-$root/target}"
mkdir -p "$out"
out="$(realpath "$out")";release="$(realpath "$release")"
id="$(git -C "$root" rev-parse HEAD)"
git -C "$root" diff --quiet HEAD -- || { echo "Commit the tested source before packaging" >&2; exit 1; }
for bin in apple-music-daemon apple-music-ui amctl; do
    [[ -x "$release/$bin" ]] || { echo "Missing release binary: $bin" >&2; exit 1; }
done
stage="$(mktemp -d "$out/.lumen-package.XXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
name="Lumen-Music-linux-x86_64-${id:0:12}"
package="$stage/$name"
mkdir -p "$package/bin" "$package/assets"
for bin in apple-music-daemon apple-music-ui amctl; do
    install -m 755 "$release/$bin" "$package/bin/$bin"
done
install -m 755 "$root/scripts/launch-browser.sh" "$package/bin/apple-music-linux"
install -m 755 "$root/scripts/install-preview.sh" "$package/install-preview.sh"
install -m 644 "$root/assets/lumen-music.svg" "$package/assets/icon.svg"
printf '%s\n' "$id" > "$package/BUILD_ID"
cat > "$package/INSTALL.txt" <<'TEXT'
Lumen Music for Linux — native GTK preview

Install: ./install-preview.sh
No sudo, local compile or app launch is performed by the installer.
The previous version and desktop entries are kept in the Lumen data directory.
Open Lumen Music from GNOME. Use Apple Sign In to open the official website,
sign in there yourself, start music, then discover and explicitly confirm
the active browser session in Lumen's profile. The browser owns streaming.

This is an integration candidate, not a fully qualified streaming release.
The local reference collection is fictional. Local observed history is
separate from the Apple Music library. Catalog, queue, DSP and lyrics are
not native features of the current browser controller. Start with economy
motion on limited cooling. If the active daemon is incompatible, close it
normally before launching the candidate.
TEXT
(cd "$package" && sha256sum BUILD_ID assets/icon.svg bin/amctl bin/apple-music-daemon bin/apple-music-linux bin/apple-music-ui > SHA256SUMS)
epoch="$(git -C "$root" show -s --format=%ct HEAD)"
tar --sort=name --mtime="@$epoch" --owner=0 --group=0 --numeric-owner -czf "$out/$name.tar.gz" -C "$stage" "$name"
sha256sum "$out/$name.tar.gz"
