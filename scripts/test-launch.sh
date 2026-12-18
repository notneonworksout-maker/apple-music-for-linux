#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
cleanup() {
    if [[ -f "$tmp/pid" ]]; then kill "$(cat "$tmp/pid")" || true; fi
    rm -rf "$tmp"
}
trap cleanup EXIT
export HOME="$tmp" XDG_RUNTIME_DIR="$tmp" XDG_STATE_HOME="$tmp/state"
mkdir -p "$tmp/target/release"
cp -r scripts assets gnome-extension "$tmp/"
cat > "$tmp/target/release/apple-music-daemon" <<'PY'
#!/usr/bin/env python3
import socket, sys, time, os
from pathlib import Path
assert sys.argv[1:] == ["--spawn-worker"]
home = Path.home()
with (home / "starts").open("a") as f:
    print("start", file=f)
(home / "pid").write_text(str(os.getpid()))
time.sleep(0.2)
runtime = home / "apple-music-for-linux"
runtime.mkdir(exist_ok=True)
sock = socket.socket(socket.AF_UNIX)
sock.bind(str(runtime / "daemon.sock"))
sock.listen()
sock.settimeout(15)
while True:
    sock.accept()[0].close()
PY
cat > "$tmp/target/release/apple-music-ui" <<'UI'
#!/usr/bin/env bash
test -S "$HOME/apple-music-for-linux/daemon.sock" || exit 1
echo "$*"
UI
"$tmp/scripts/install-local.sh" >/dev/null
mapfile -t commands < <(sed -n 's/^Exec=//p' "$tmp/.local/share/applications/com.applemusic.Linux.desktop")
${commands[1]} > "$tmp/mini" &
first=$!
${commands[2]} > "$tmp/island" &
second=$!
wait "$first"
wait "$second"
grep -qx -- '--mode=mini' "$tmp/mini"
grep -qx -- '--mode=island' "$tmp/island"
${commands[0]}
test "$(wc -l < "$tmp/starts")" -eq 1
