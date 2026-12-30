import hashlib
import os
import pathlib
import subprocess
import tempfile
import unittest

INSTALLER = pathlib.Path(__file__).resolve().parents[1] / "scripts/install-preview.sh"

class PreviewInstallTest(unittest.TestCase):
    def package(self, root, build_id):
        root.mkdir()
        (root/"bin").mkdir()
        (root/"assets").mkdir()
        (root/"BUILD_ID").write_text(build_id+"\n")
        paths=["assets/icon.svg"]+["bin/"+n for n in ("apple-music-daemon","apple-music-ui","amctl","apple-music-linux")]
        for name in paths:
            (root/name).write_text("#!/bin/sh\nexit 99\n")  # would fail if launched
        (root/"SHA256SUMS").write_text("".join(hashlib.sha256((root/n).read_bytes()).hexdigest()+"  "+n+"\n" for n in paths+["BUILD_ID"]))
        (root/"install-preview.sh").write_bytes(INSTALLER.read_bytes())
        return root
    def test_install_updates_menu_and_preserves_prior_release_without_launch(self):
        with tempfile.TemporaryDirectory() as folder:
            p=pathlib.Path(folder)
            data=p/"data";apps=data/"applications";apps.mkdir(parents=True)
            original=apps/"com.applemusic.Linux.desktop";original.write_text("old desktop")
            legacy=apps/"apple-music-for-linux.desktop";legacy.write_text("Exec=apple-music-linux\n")
            env=dict(os.environ,HOME=str(p),XDG_DATA_HOME=str(data))
            a=self.package(p/"a","a"*40);b=self.package(p/"b","b"*40)
            for package in (a,b):
                r=subprocess.run(["bash",str(package/"install-preview.sh")],env=env,capture_output=True,text=True)
                self.assertEqual(r.returncode,0,r.stderr)
            base=data/"lumen-music"
            self.assertEqual((base/"current").resolve(),base/"releases"/("b"*40))
            self.assertTrue((base/"releases"/("a"*40)/"bin/apple-music-ui").is_file())
            self.assertIn("Name=Lumen Music",original.read_text())
            self.assertFalse(legacy.exists())
            self.assertTrue(any(x.read_text()=="old desktop" for x in (base/"backups").glob("*/com.applemusic.Linux.desktop")))
            self.assertIn("No application or browser was launched",r.stdout)
    def test_tampered_package_does_not_install(self):
        with tempfile.TemporaryDirectory() as folder:
            p=pathlib.Path(folder);package=self.package(p/"pkg","c"*40)
            (package/"bin/amctl").write_text("tampered")
            data=p/"data";env=dict(os.environ,HOME=str(p),XDG_DATA_HOME=str(data))
            r=subprocess.run(["bash",str(package/"install-preview.sh")],env=env,capture_output=True,text=True)
            self.assertNotEqual(r.returncode,0)
            self.assertFalse((data/"lumen-music").exists())
