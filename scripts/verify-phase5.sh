#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

pkill -f "apple-music-ui" 2>/dev/null || true
pkill -f "apple-music-daemon" 2>/dev/null || true
pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
sleep 0.4

"$HOME/.local/bin/apple-music-daemon" >/tmp/amfl-p5.log 2>&1 &
DPID=$!
trap 'kill "$DPID" 2>/dev/null || true' EXIT
sleep 1.2

echo "[1/6] amctl status --json:"
"$HOME/.local/bin/amctl" status --json

echo ""
echo "[2/6] amctl waybar (Waybar / Eww JSON output):"
"$HOME/.local/bin/amctl" waybar

echo ""
echo "[3/6] amctl eq list & theme list:"
"$HOME/.local/bin/amctl" eq list | head -n 6
"$HOME/.local/bin/amctl" theme list

echo ""
echo "[4/6] Local SQLite Play History & Replay Stats (recording sample play -> amctl stats):"
"$ROOT_DIR/scripts/rpc.py" history.record '{"id":"verify-1","title":"Instant Crush","artist":"Daft Punk","album":"Random Access Memories","duration_secs":337.0,"status":"Playing"}' >/dev/null
"$HOME/.local/bin/amctl" stats

echo ""
echo "[5/6] Discord / Vesktop Rich Presence IPC status & am-tui binary check:"
"$ROOT_DIR/scripts/rpc.py" discord.status
"$HOME/.local/bin/am-tui" --version

echo ""
echo "[6/6] Headless Memory Check (GUI closed):"
"$ROOT_DIR/scripts/check-ram.sh"
