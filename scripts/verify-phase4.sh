#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

pkill -f "apple-music-ui" 2>/dev/null || true
pkill -f "apple-music-daemon" 2>/dev/null || true
pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
sleep 0.4

"$HOME/.local/bin/apple-music-daemon" >/tmp/amfl-p4-daemon.log 2>&1 &
DPID=$!
sleep 1

"$HOME/.local/bin/apple-music-ui" >/tmp/amfl-p4-ui.log 2>&1 &
UPID=$!
sleep 3

echo "=== Phase 4 Native GTK4 UI Verification ==="
if kill -0 "$UPID" 2>/dev/null; then
    echo "  [OK] apple-music-ui is running cleanly (PID $UPID)"
else
    echo "  [FAIL] apple-music-ui exited early:"
    cat /tmp/amfl-p4-ui.log
    exit 1
fi

echo ""
"$ROOT_DIR/scripts/check-ram.sh"

kill "$UPID" "$DPID" 2>/dev/null || true
