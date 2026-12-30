#!/usr/bin/env python3
"""Read-only Linux process-tree resource report. Never starts a player."""
import argparse
from dataclasses import dataclass, replace
import json
import os
from pathlib import Path
import time


@dataclass(frozen=True)
class Process:
    pid: int
    ppid: int
    start: int
    ticks: int
    uid: int
    argv: tuple[str, ...]
    rss_kib: int | None
    pss_kib: int | None


def stat_fields(text):
    # comm may contain spaces or parentheses; fields after the last ')' are stable.
    fields = text[text.rfind(")") + 2:].split()
    return int(fields[1]), int(fields[19]), int(fields[11]) + int(fields[12])


def kv_fields(text):
    return {line.split(":", 1)[0]: line.split(":", 1)[1].strip()
            for line in text.splitlines() if ":" in line}


def kib(fields, name):
    value = fields.get(name)
    if value is None:
        return None
    try:
        return int(value.split()[0])
    except (IndexError, ValueError):
        return None


def read_process(directory, user):
    try:
        ppid, start, ticks = stat_fields((directory / "stat").read_text())
        fields = kv_fields((directory / "status").read_text())
        uid = int(fields["Uid"].split()[0])
        if uid != user:
            return None
        argv = tuple(x.decode(errors="replace") for x in
                     (directory / "cmdline").read_bytes().split(b"\0") if x)
        rss = kib(fields, "VmRSS")
        # Process may have exited and PID may have been reused mid-snapshot.
        _, latest_start, latest_ticks = stat_fields((directory / "stat").read_text())
        if latest_start != start:
            return None
        return Process(int(directory.name), ppid, start, latest_ticks, uid, argv, rss, None)
    except (OSError, KeyError, ValueError, IndexError):
        return None


def snapshot(proc, uid):
    result = {}
    for path in proc.iterdir():
        if path.name.isdigit():
            process = read_process(path, uid)
            if process:
                result[process.pid] = process
    return result


def root_role(process, project):
    if not process.argv:
        return None
    binary = Path(process.argv[0]).name
    roles = {"apple-music-daemon": "daemon", "apple-music-ui": "GTK UI",
             "am-tui": "terminal UI", "apple-music-linux": "launcher"}
    if binary in roles:
        return roles[binary]
    worker = str(project / "shell" / "worker.js")
    if binary in {"electron", "node", "nodejs"} and worker in process.argv[1:]:
        return "audio worker"
    return None


BROWSER_BINARIES = {"chrome", "chromium", "chromium-browser", "google-chrome",
                    "firefox", "firefox-bin", "firefox-esr", "zen", "zen-bin",
                    "brave", "brave-browser", "vivaldi", "vivaldi-bin",
                    "msedge", "microsoft-edge", "librewolf", "waterfox", "floorp"}


def browser_root(processes, selected_pid):
    if selected_pid is None:
        return None
    current = processes.get(selected_pid)
    if not current or not current.argv or Path(current.argv[0]).name.lower() not in BROWSER_BINARIES:
        return None
    visited = set()
    root = current.pid
    while current.pid not in visited:
        visited.add(current.pid)
        parent = processes.get(current.ppid)
        if not parent or parent.uid != current.uid or parent.start > current.start:
            return root
        if parent.argv and Path(parent.argv[0]).name.lower() in BROWSER_BINARIES:
            root = parent.pid
        # A launcher/helper can be between the MPRIS owner and browser root.
        current = parent
    return None


def tree_roles(processes, project, browser_pid=None):
    selected = {p.pid: role for p in processes.values()
                if (role := root_role(p, project))}
    root_pid = browser_root(processes,browser_pid)
    if root_pid is not None:
        selected[root_pid] = "browser/root"
    children = {}
    for p in processes.values():
        children.setdefault(p.ppid, []).append(p)
    frontier = list(selected)
    while frontier:
        parent = frontier.pop()
        for p in children.get(parent, []):
            # A child born before the parent is stale PID lineage evidence.
            if p.pid in selected or p.start < processes[parent].start:
                continue
            kind = next((a.split("=", 1)[1] for a in p.argv
                         if a.startswith("--type=")), "")
            parent_role = selected[parent]
            if parent_role.startswith("browser/"):
                selected[p.pid] = f"browser/{kind}" if kind in {
                    "renderer", "utility", "gpu-process", "zygote"} else "browser/child"
            else:
                selected[p.pid] = f"worker/{kind}" if kind in {
                    "renderer", "utility", "gpu-process", "zygote"} else "child"
            frontier.append(p.pid)
    return selected


def with_pss(processes, project, proc, browser_pid=None):
    # Page-table walks for smaps_rollup are expensive: inspect only selected app
    # processes, never the rest of the user's desktop. Recheck PID identity.
    result = dict(processes)
    for pid in tree_roles(processes, project, browser_pid):
        p = processes[pid]
        directory = proc / str(pid)
        try:
            _, start, _ = stat_fields((directory / "stat").read_text())
            if start != p.start:
                continue
            rollup = kv_fields((directory / "smaps_rollup").read_text())
            _, latest_start, _ = stat_fields((directory / "stat").read_text())
            if latest_start == start:
                result[pid] = replace(p, pss_kib=kib(rollup, "Pss"))
        except (OSError, ValueError, IndexError):
            pass
    return result


def report(processes, project, earlier=None, seconds=None, ticks_per_sec=None, browser_pid=None):
    roles = tree_roles(processes, project, browser_pid)
    old_roles = tree_roles(earlier, project, browser_pid) if earlier is not None else {}
    rows = []
    for pid, role in sorted(roles.items()):
        p = processes[pid]
        cpu = None
        if earlier is not None and seconds and ticks_per_sec:
            old = earlier.get(pid)
            if old and pid in old_roles and old.start == p.start and old.ticks <= p.ticks:
                cpu = round(100 * (p.ticks - old.ticks) / ticks_per_sec / seconds, 2)
        rows.append({"pid": pid, "role": role, "rss_kib": p.rss_kib,
                     "pss_kib": p.pss_kib, "cpu_percent": cpu})
    pss_known = [r["pss_kib"] for r in rows if r["pss_kib"] is not None]
    rss_known = [r["rss_kib"] for r in rows if r["rss_kib"] is not None]
    cpu_known = [r["cpu_percent"] for r in rows if r["cpu_percent"] is not None]
    cpu_complete = earlier is not None and set(roles) == set(old_roles) and len(cpu_known) == len(rows)
    browser_rows = [row for row in rows if row["role"].startswith("browser/")]
    native_rows = [row for row in rows if not row["role"].startswith("browser/")]
    root_pid = browser_root(processes, browser_pid)
    old_root = browser_root(earlier,browser_pid) if earlier is not None else None
    browser_identity_stable = (browser_pid is None or earlier is None or
        (root_pid is not None and root_pid == old_root and
         processes[browser_pid].start == earlier[browser_pid].start and
         processes[root_pid].start == earlier[root_pid].start))
    scope_complete = bool(rows) and (browser_pid is None or (root_pid is not None and browser_identity_stable))
    return {"process_count": len(rows), "pss_known_kib": sum(pss_known),
            "browser_pid_requested": browser_pid, "browser_root_pid": root_pid,
            "browser_subtree_included": root_pid is not None,
            "browser_identity_stable": browser_identity_stable, "scope_complete": scope_complete,
            "native_pss_known_kib": sum(r["pss_kib"] for r in native_rows if r["pss_kib"] is not None),
            "browser_pss_known_kib": sum(r["pss_kib"] for r in browser_rows if r["pss_kib"] is not None),
            "scope_note": "Observed selected browser process subtree; includes other tabs. Not marginal Apple Music PSS." if root_pid is not None else ("Requested browser unavailable; total scope incomplete." if browser_pid is not None else "Native application scope only; external browser not included."),
            "pss_complete": scope_complete and len(pss_known) == len(rows),
            "rss_known_kib": sum(rss_known), "rss_complete": scope_complete and len(rss_known) == len(rows),
            "cpu_percent_known": round(sum(cpu_known), 2) if earlier is not None else None,
            "cpu_complete": scope_complete and cpu_complete, "processes": rows}


def human(result):
    def mb(kib_value):
        return "unknown" if kib_value is None else f"{kib_value / 1024:.1f}"
    print("PID       PSS MiB    RSS MiB      CPU %  ROLE")
    for row in result["processes"]:
        cpu = row["cpu_percent"]
        print(f'{row["pid"]:<8} {mb(row["pss_kib"]):>10} {mb(row["rss_kib"]):>10} '
              f'{str(cpu) if cpu is not None else "-":>10}  {row["role"]}')
    print(f'Processes: {result["process_count"]}')
    print(result["scope_note"])
    if result["browser_pid_requested"] is not None and not result["browser_subtree_included"]:
        print("Requested browser PID not recognized or not present; total incomplete.")
    if result["browser_subtree_included"]:
        print(f'Native PSS: {mb(result["native_pss_known_kib"])} MiB known')
        print(f'Full browser subtree PSS: {mb(result["browser_pss_known_kib"])} MiB known')
    print(f'PSS: {mb(result["pss_known_kib"])} MiB'
          + ("" if result["pss_complete"] else " known only (incomplete)"))
    print(f'RSS: {mb(result["rss_known_kib"])} MiB'
          + ("" if result["rss_complete"] else " known only (incomplete)"))
    if result["cpu_percent_known"] is not None:
        print(f'CPU: {result["cpu_percent_known"]:.2f}% of one logical CPU'
              + ("" if result["cpu_complete"] else " known only (process churn or incomplete)"))


def qualify_reports(reports, budget_mb=200):
    """Check the identified desktop+browser process tree, never playback quality."""
    budget_bytes = budget_mb * 1_000_000
    failures = []
    for i, result in enumerate(reports, 1):
        roles = {row["role"] for row in result["processes"]}
        if not {"daemon", "GTK UI", "browser/root"}.issubset(roles):
            failures.append(f"sample {i}: missing daemon, GTK UI or selected browser root")
        if "audio worker" in roles:
            failures.append(f"sample {i}: unexpected optional provider worker")
        if not result["browser_subtree_included"] or not result["pss_complete"]:
            failures.append(f"sample {i}: incomplete browser-inclusive PSS")
    peaks = [r["pss_known_kib"]*1024 for r in reports]
    if any(value > budget_bytes for value in peaks):
        failures.append(f"observed PSS exceeded {budget_mb} MB")
    return {
        "scope": "identified process tree only; not playback or visual qualification",
        "budget_mb_decimal": budget_mb,
        "samples": len(reports),
        "peak_pss_bytes": max(peaks, default=None),
        "peak_native_pss_bytes": max((r["native_pss_known_kib"]*1024 for r in reports),default=None),
        "peak_browser_pss_bytes": max((r["browser_pss_known_kib"]*1024 for r in reports),default=None),
        "within_budget": bool(reports) and not failures,
        "failures": failures,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--interval", type=float, default=0, help="Optional CPU sample seconds")
    parser.add_argument("--browser-pid", type=int, help="Explicitly selected browser owner PID from amctl browser status")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--qualify-samples", type=int, default=0,
                        help="Read-only sustained PSS check; 2–120 snapshots, requires browser PID and interval>=1")
    parser.add_argument("--budget-mb", type=int, default=200, help="Decimal MB budget for qualification (default 200)")
    args = parser.parse_args()
    if not 0 <= args.interval <= 60:
        parser.error("interval must be between 0 and 60 seconds")
    if args.qualify_samples and (not 2 <= args.qualify_samples <= 120 or args.browser_pid is None or args.interval < 1):
        parser.error("Qualification needs 2–120 samples, --browser-pid and --interval >= 1")
    if args.budget_mb <= 0:
        parser.error("Budget must be positive")
    uid = os.getuid()
    proc = Path("/proc")
    project = args.root.resolve()
    first = snapshot(proc, uid)
    if args.qualify_samples:
        reports=[]
        previous=first
        for index in range(args.qualify_samples):
            current=first if index==0 else snapshot(proc,uid)
            reports.append(report(with_pss(current,project,proc,args.browser_pid),project,
                                  previous if index else None, browser_pid=args.browser_pid))
            previous=current
            if index+1<args.qualify_samples:
                time.sleep(args.interval)
        result=qualify_reports(reports,args.budget_mb)
        if args.json:
            print(json.dumps({"qualification":result,"samples":reports},indent=2))
        else:
            print(json.dumps(result,indent=2))
        raise SystemExit(0 if result["within_budget"] else 1)
    if args.interval:
        t = time.monotonic()
        time.sleep(args.interval)
        second = snapshot(proc, uid)
        elapsed = time.monotonic() - t
        result = report(with_pss(second, project, proc, args.browser_pid), project, first, elapsed,
                        os.sysconf("SC_CLK_TCK"), args.browser_pid)
    else:
        result = report(with_pss(first, project, proc, args.browser_pid), project, browser_pid=args.browser_pid)
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        human(result)


if __name__ == "__main__":
    main()
