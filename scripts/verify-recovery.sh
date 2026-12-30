#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
# No installed app, no pkill, no login, no protected audio, no network calls
# from tests. Download locked Rust dependencies beforehand if required.
python3 -B -m unittest discover -s tests -p 'test_memory_profile.py' -v
python3 -B -m unittest discover -s tests -p 'test_browser_launcher.py' -v
python3 -B -m unittest discover -s tests -p 'test_preview_install.py' -v
node --test tests/test-rpc-router.cjs tests/test-fft-idle.cjs tests/test-provider-contract.cjs tests/test-backend-state.cjs
node --check shell/worker.js
cargo test --locked --offline -p am-core -p apple-music-daemon -p amctl
