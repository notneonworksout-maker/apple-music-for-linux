#!/usr/bin/env bash
# Default no-developer-account launcher. No process-table guessing or killing
# another daemon; the real daemon uses its own exclusive instance lock.
set -euo pipefail
bin_dir="${AMFL_BIN_DIR:-$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")}"
cli="$bin_dir/amctl"
daemon="$bin_dir/apple-music-daemon"
ui="$bin_dir/apple-music-ui"
for path in "$cli" "$daemon" "$ui"; do
    if [[ ! -x "$path" ]]; then
        printf 'Missing required installed binary: %s\n' "$path" >&2
        exit 1
    fi
done
probe() { "$cli" lumen check >/dev/null 2>&1; }
report() {
    printf '%s\n' "$1" >&2
    if command -v notify-send >/dev/null 2>&1 && [[ -n "${DBUS_SESSION_BUS_ADDRESS:-}" ]]; then
        notify-send "Lumen Music" "$1" || true
    fi
}
if ! probe; then
    if "$cli" status --json >/dev/null 2>&1; then
        report "Another Apple Music daemon mode or older build is active. Close it normally before starting Lumen."
        exit 1
    fi
    log=$(mktemp "${XDG_RUNTIME_DIR:-/tmp}/amfl-daemon.XXXXXX.log")
    "$daemon" --backend=browser >"$log" 2>&1 &
    child=$!
    ready=false
    for _ in {1..30}; do
        if probe; then ready=true; break; fi
        if ! kill -0 "$child" 2>/dev/null; then
            # Another simultaneous launcher could have won the instance lock.
            if probe; then ready=true; fi
            break
        fi
        sleep 0.1
    done
    if [[ "$ready" != true ]]; then
        report "Browser control daemon did not become ready. See $log"
        exit 1
    fi
fi
exec "$ui" "$@" --mode=lumen
