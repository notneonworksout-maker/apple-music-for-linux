#!/usr/bin/env bash
# Default no-developer-account launcher. No process-table guessing or killing
# another daemon; the real daemon uses its own exclusive instance lock.
set -euo pipefail
bin_dir="${AMFL_BIN_DIR:-$HOME/.local/bin}"
cli="$bin_dir/amctl"
daemon="$bin_dir/apple-music-daemon"
ui="$bin_dir/apple-music-ui"
for path in "$cli" "$daemon" "$ui"; do
    if [[ ! -x "$path" ]]; then
        printf 'Missing required installed binary: %s\n' "$path" >&2
        exit 1
    fi
done
probe() { "$cli" browser status >/dev/null 2>&1; }
if ! probe; then
    if "$cli" status --json >/dev/null 2>&1; then
        echo "Another Apple Music daemon mode is active. Close it normally before starting browser control." >&2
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
        printf 'Browser control daemon did not become ready. See %s\n' "$log" >&2
        exit 1
    fi
fi
exec "$ui" "$@" --mode=browser
