#!/usr/bin/env python3
"""Quick Phase 1 JSON-RPC tester against $XDG_RUNTIME_DIR/apple-music-for-linux/daemon.sock."""
import json
import os
import socket
import sys

xdg = os.environ.get("XDG_RUNTIME_DIR", "")
runtime = os.path.join(xdg, "apple-music-for-linux") if xdg.strip() else f"/tmp/apple-music-for-linux-{os.getuid()}"
sock_path = os.path.join(runtime, "daemon.sock")

if len(sys.argv) < 2:
    print("Usage: rpc.py <method> [json_params]")
    print("Example: rpc.py daemon.status")
    print("Example: rpc.py auth.login")
    print("Example: rpc.py api.search '{\"query\":\"Daft Punk\",\"types\":[\"songs\"],\"limit\":5}'")
    print("Example: rpc.py playback.play_id '{\"kind\":\"song\",\"id\":\"1440818890\"}'")
    sys.exit(1)

method = sys.argv[1]
params = json.loads(sys.argv[2]) if len(sys.argv) > 2 else {}

with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
    s.settimeout(30)
    s.connect(sock_path)
    payload = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}) + "\n"
    s.sendall(payload.encode())
    buf = b""
    while not buf.endswith(b"\n"):
        chunk = s.recv(65536)
        if not chunk:
            break
        buf += chunk
    print(json.dumps(json.loads(buf.decode()), indent=2))
