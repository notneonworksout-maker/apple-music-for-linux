import importlib.util
from pathlib import Path
import sys
import unittest
from tempfile import TemporaryDirectory
from unittest.mock import patch

path = Path(__file__).resolve().parents[1] / "scripts" / "memory-profile.py"
spec = importlib.util.spec_from_file_location("profile_memory", path)
m = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = m
spec.loader.exec_module(m)
root = Path("/example/music")
def proc(pid, ppid, argv, start=1, ticks=10, rss=1000, pss=500):
    return m.Process(pid, ppid, start, ticks, 1000, tuple(argv), rss, pss)

class TestProfile(unittest.TestCase):
    def test_full_tree_no_unrelated_apps(self):
        ps = {
            10: proc(10, 1, ["/bin/apple-music-daemon"]),
            11: proc(11, 10, ["/bin/electron", str(root / "shell/worker.js")]),
            12: proc(12, 11, ["/bin/electron", "--type=renderer"]),
            13: proc(13, 12, ["/bin/electron", "--type=utility"]),
            14: proc(14, 1, ["/bin/apple-music-ui"]),
            15: proc(15, 1, ["/bin/electron", "--type=renderer"]),
            16: proc(16, 1, ["/bin/node", "/some/other/shell/worker.js"]),
            17: proc(17, 1, ["python", "apple-music-daemon"]),
        }
        result = m.report(ps, root)
        self.assertEqual([x["pid"] for x in result["processes"]], [10, 11, 12, 13, 14])
        self.assertEqual(result["pss_known_kib"], 2500)
        self.assertTrue(result["pss_complete"])
    def test_selected_browser_tree_included_without_hiding_other_tabs(self):
        ps = {10: proc(10,1,["apple-music-daemon"],pss=200),
              20: proc(20,1,["/bin/firefox"],pss=1200),
              21: proc(21,20,["/bin/firefox","--type=renderer"],pss=500),
              22: proc(22,20,["/bin/firefox","--type=renderer"],pss=800),
              30: proc(30,1,["/bin/chrome"],pss=4000)}
        native = m.report(ps,root)
        self.assertFalse(native["browser_subtree_included"])
        self.assertEqual(native["native_pss_known_kib"],200)
        result = m.report(ps,root,browser_pid=21)
        self.assertEqual(result["browser_root_pid"],20)
        self.assertEqual(result["browser_pss_known_kib"],2500)
        self.assertEqual(result["pss_known_kib"],2700)
        self.assertNotIn(30,[x["pid"] for x in result["processes"]])
        self.assertIn("other tabs",result["scope_note"])

    def test_missing_requested_browser_does_not_certify_native_total(self):
        ps = {10: proc(10,1,["apple-music-daemon"])}
        result = m.report(ps,root,browser_pid=99)
        self.assertFalse(result["scope_complete"])
        self.assertFalse(result["pss_complete"])
        self.assertFalse(result["rss_complete"])
    def test_browser_pid_reuse_is_incomplete(self):
        old = {20: proc(20,1,["firefox"],start=1)}
        new = {20: proc(20,1,["firefox"],start=2)}
        result = m.report(new,root,old,1,100,browser_pid=20)
        self.assertFalse(result["browser_identity_stable"])
        self.assertFalse(result["pss_complete"])
    def test_browser_tree_follows_intermediate_helpers(self):
        ps = {20: proc(20,1,["firefox"]),21: proc(21,20,["helper"]),
              22: proc(22,21,["firefox"]),23: proc(23,20,["firefox"])}
        result = m.report(ps,root,browser_pid=22)
        self.assertEqual(result["browser_root_pid"],20)
        self.assertEqual(result["process_count"],4)
    def test_qualification_requires_daemon_ui_browser_and_complete_pss(self):
        ps={10:proc(10,1,["apple-music-daemon"],pss=5000),
            11:proc(11,1,["apple-music-ui"],pss=35000),
            20:proc(20,1,["firefox"],pss=95000)}
        report=m.report(ps,root,browser_pid=20)
        qualified=m.qualify_reports([report,report])
        self.assertTrue(qualified["within_budget"])
        self.assertEqual(qualified["peak_pss_bytes"],135000*1024)
        self.assertFalse(m.qualify_reports([report],budget_mb=120)["within_budget"])
        missing=m.report({pid:p for pid,p in ps.items() if pid!=11},root,browser_pid=20)
        self.assertFalse(m.qualify_reports([report,missing])["within_budget"])
        unknown=m.report({**ps,20:proc(20,1,["firefox"],pss=None)},root,browser_pid=20)
        self.assertFalse(m.qualify_reports([report,unknown])["within_budget"])
        self.assertFalse(m.qualify_reports([])["within_budget"])

    def test_missing_pss_not_replaced_by_rss(self):
        ps = {10: proc(10, 1, ["apple-music-daemon"], pss=None),
              11: proc(11, 10, ["electron", "--type=renderer"], pss=300)}
        result = m.report(ps, root)
        self.assertEqual(result["pss_known_kib"], 300)
        self.assertFalse(result["pss_complete"])
        self.assertEqual(result["rss_known_kib"], 2000)
    def test_churn_and_pid_reuse(self):
        old = {10: proc(10, 1, ["apple-music-daemon"], ticks=10),
               11: proc(11, 10, ["electron", "--type=renderer"], ticks=50)}
        new = {10: proc(10, 1, ["apple-music-daemon"], ticks=60),
               11: proc(11, 10, ["electron", "--type=renderer"], start=2, ticks=15)}
        r = m.report(new, root, old, 1, 100)
        self.assertEqual(r["cpu_percent_known"], 50)
        self.assertFalse(r["cpu_complete"])
        self.assertIsNone(r["processes"][1]["cpu_percent"])
    def test_child_predating_parent_not_counted(self):
        ps = {10: proc(10, 1, ["apple-music-daemon"], start=9),
              11: proc(11, 10, ["electron"], start=2)}
        self.assertEqual(m.report(ps, root)["process_count"], 1)
    def test_pss_reads_only_selected_tree(self):
        ps = {10: proc(10, 1, ["apple-music-daemon"]),
              11: proc(11, 10, ["electron", "--type=renderer"]),
              12: proc(12, 1, ["unrelated"])}
        with TemporaryDirectory() as tmp:
            base = Path(tmp)
            for pid in ps:
                directory = base / str(pid)
                directory.mkdir()
                fields = ["S", "1"] + ["0"] * 18
                fields[19] = "1"
                (directory / "stat").write_text(f"{pid} (test) " + " ".join(fields))
                (directory / "smaps_rollup").write_text("Pss: 321 kB\n")
            original = Path.read_text
            accessed = []
            def read_text(p, *a, **kw):
                if p.name == "smaps_rollup":
                    accessed.append(int(p.parent.name))
                return original(p, *a, **kw)
            with patch.object(Path, "read_text", read_text):
                result = m.with_pss(ps, root, base)
            self.assertEqual(sorted(accessed), [10, 11])
            self.assertEqual(result[10].pss_kib, 321)
            self.assertEqual(result[11].pss_kib, 321)

    def test_stat_names_with_parentheses(self):
        fields = ["S", "42"] + ["0"]*18
        fields[11] = "100"; fields[12] = "23"; fields[19] = "456"
        self.assertEqual(m.stat_fields("12 (weird ) name) " + " ".join(fields)), (42,456,123))

if __name__ == "__main__":
    unittest.main()
