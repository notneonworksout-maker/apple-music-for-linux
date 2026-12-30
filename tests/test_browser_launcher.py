import os
import pathlib
import subprocess
import tempfile
import unittest

LAUNCHER = pathlib.Path(__file__).resolve().parents[1] / "scripts/launch-browser.sh"

class BrowserLauncherTest(unittest.TestCase):
    def run_launcher(self, initial):
        with tempfile.TemporaryDirectory() as tmp:
            base = pathlib.Path(tmp)
            state = base / "state"
            state.write_text(initial)
            invoked = base / "invoked"
            scripts = {
                "amctl": """#!/bin/sh
s=$(cat "$FIXTURE/state")
case "$1 $2" in
  "lumen check") [ "$s" = browser ];;
  "status --json") [ "$s" != missing ];;
  *) exit 2;;
esac
""",
                "apple-music-daemon": """#!/bin/sh
printf '%s\n' "$*" >> "$FIXTURE/invoked"
printf browser > "$FIXTURE/state"
""",
                "apple-music-ui": """#!/bin/sh
printf 'ui %s\n' "$*" >> "$FIXTURE/invoked"
""",
            }
            for name, body in scripts.items():
                path = base / name
                path.write_text(body)
                path.chmod(0o755)
            env = dict(os.environ, AMFL_BIN_DIR=tmp, XDG_RUNTIME_DIR=tmp, FIXTURE=tmp)
            result = subprocess.run([str(LAUNCHER)],env=env,capture_output=True,text=True,timeout=10)
            return result, invoked.read_text() if invoked.exists() else ""

    def test_ready_daemon_reused(self):
        result, calls = self.run_launcher("browser")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, "ui --mode=lumen\n")

    def test_missing_daemon_started_and_ui_waits(self):
        result, calls = self.run_launcher("missing")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(calls, "--backend=browser\nui --mode=lumen\n")

    def test_other_daemon_mode_never_replaced(self):
        result, calls = self.run_launcher("provider")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Another Apple Music daemon mode", result.stderr)
        self.assertEqual(calls, "")

    def test_older_browser_daemon_is_not_reused_or_killed(self):
        result, calls = self.run_launcher("old")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("older build", result.stderr)
        self.assertEqual(calls, "")
