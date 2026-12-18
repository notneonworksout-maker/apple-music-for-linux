"""Serialize desktop launches until the daemon accepts connections."""
import fcntl
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

bin_dir = Path.home() / ".local/bin"
runtime = Path(os.getenv("XDG_RUNTIME_DIR") or "/tmp") / "apple-music-for-linux"
state = Path(os.getenv("XDG_STATE_HOME") or Path.home() / ".local/state") / "apple-music-for-linux"


def listening():
    with socket.socket(socket.AF_UNIX) as client:
        client.settimeout(1)
        try:
            client.connect(str(runtime / "daemon.sock"))
        except (FileNotFoundError, ConnectionRefusedError):
            return False
        return True


def ensure_daemon():
    state.mkdir(mode=0o700, parents=True, exist_ok=True)
    with (state / "startup.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if listening():
            return
        log = state / "daemon.log"
        with log.open("w") as output:
            daemon = subprocess.Popen(
                [bin_dir / "apple-music-daemon", "--spawn-worker"],
                stdout=output, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                start_new_session=True,
            )
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if daemon.poll() is not None:
                raise SystemExit(f"Daemon exited during startup. See {log}")
            if listening():
                return
            time.sleep(0.05)
        raise SystemExit(f"Timed out waiting for the daemon. See {log}")


if __name__ == "__main__":
    ensure_daemon()
    ui = bin_dir / "apple-music-ui"
    if ui.exists():
        os.execv(ui, [str(ui), *sys.argv[1:]])
