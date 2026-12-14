#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

pkill -f "apple-music-daemon" 2>/dev/null || true
pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
sleep 0.4

"$HOME/.local/bin/apple-music-linux" >/tmp/amfl-phase2.log 2>&1 &
DPID=$!
cleanup() {
    kill "$DPID" 2>/dev/null || true
    pkill -f "apple-music-for-linux/shell/worker.js" 2>/dev/null || true
}
trap cleanup EXIT

sleep 6

echo "[1/5] Worker Ping (checking dsp_ready):"
"$ROOT_DIR/scripts/rpc.py" worker.ping

echo ""
echo "[2/5] Listing Built-in & AutoEQ Presets:"
"$ROOT_DIR/scripts/rpc.py" dsp.list_presets | grep '"name"'

echo ""
echo "[3/5] Applying 'AutoEQ: AirPods Pro 2' preset live:"
"$ROOT_DIR/scripts/rpc.py" dsp.set_preset '{"name":"AutoEQ: AirPods Pro 2"}'

echo ""
echo "[4/5] Testing live band tweak + Sound Check + Spatializer + 4s Crossfade:"
"$ROOT_DIR/scripts/rpc.py" dsp.set_eq '{"band":0,"gain_db":4.5,"soundcheck":true,"spatializer":true,"crossfade_secs":4.0}'

echo ""
echo "[5/5] Testing AnalyserNode FFT Snapshot over IPC:"
"$ROOT_DIR/scripts/rpc.py" dsp.get_fft_snapshot '{"bars":16}'

# Reset cleanly to Flat
"$ROOT_DIR/scripts/rpc.py" dsp.set_preset '{"name":"Flat"}' >/dev/null
