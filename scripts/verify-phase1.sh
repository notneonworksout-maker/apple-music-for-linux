#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

# Clean any prior instance
pkill -f "apple-music-daemon" 2>/dev/null || true
pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
sleep 0.4

echo "[1/5] Starting apple-music-daemon + headless CastLabs Widevine worker..."
"$HOME/.local/bin/apple-music-linux" >/tmp/amfl-phase1.log 2>&1 &
DPID=$!

cleanup() {
    kill "$DPID" 2>/dev/null || true
    pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
}
trap cleanup EXIT

sleep 7

echo "[2/5] Startup Log:"
cat /tmp/amfl-phase1.log

echo ""
echo "[3/6] Daemon Status (over daemon.sock):"
"$ROOT_DIR/scripts/rpc.py" daemon.status || true

echo ""
echo "[4/6] Live MusicKit JS v3 Catalog Search Test (via worker.sock):"
"$ROOT_DIR/scripts/rpc.py" api.search '{"query":"Daft Punk Instant Crush","types":["songs"],"limit":1}' | head -n 25 || true

echo ""
echo "[5/6] MPRIS2 Bus Names (confirming NO duplicate Chromium player):"
busctl --user list --no-pager 2>/dev/null | grep -i mpris || echo "  (no mpris names found)"

echo ""
echo "[6/6] Live Memory Breakdown (PSS & RSS):"
"$ROOT_DIR/scripts/check-ram.sh"
