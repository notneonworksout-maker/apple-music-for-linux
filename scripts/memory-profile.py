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


def tree_roles(processes, project):
    selected = {p.pid: role for p in processes.values()
                if (role := root_role(p, project))}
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
            selected[p.pid] = f"worker/{kind}" if kind in {
                "renderer", "utility", "gpu-process", "zygote"} else "child"
            frontier.append(p.pid)
    return selected


def with_pss(processes, project, proc):
    # Page-table walks for smaps_rollup are expensive: inspect only selected app
    # processes, never the rest of the user's desktop. Recheck PID identity.
    result = dict(processes)
    for pid in tree_roles(processes, project):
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


def report(processes, project, earlier=None, seconds=None, ticks_per_sec=None):
    roles = tree_roles(processes, project)
    old_roles = tree_roles(earlier, project) if earlier is not None else {}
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
    return {"process_count": len(rows), "pss_known_kib": sum(pss_known),
            "pss_complete": len(pss_known) == len(rows),
            "rss_known_kib": sum(rss_known), "rss_complete": len(rss_known) == len(rows),
            "cpu_percent_known": round(sum(cpu_known), 2) if earlier is not None else None,
            "cpu_complete": cpu_complete, "processes": rows}


def human(result):
    def mb(kib_value):
        return "unknown" if kib_value is None else f"{kib_value / 1024:.1f}"
    print("PID       PSS MiB    RSS MiB      CPU %  ROLE")
    for row in result["processes"]:
        cpu = row["cpu_percent"]
        print(f'{row["pid"]:<8} {mb(row["pss_kib"]):>10} {mb(row["rss_kib"]):>10} '
              f'{str(cpu) if cpu is not None else "-":>10}  {row["role"]}')
    print(f'Processes: {result["process_count"]}')
    print(f'PSS: {mb(result["pss_known_kib"])} MiB'
          + ("" if result["pss_complete"] else " known only (incomplete)"))
    print(f'RSS: {mb(result["rss_known_kib"])} MiB'
          + ("" if result["rss_complete"] else " known only (incomplete)"))
    if result["cpu_percent_known"] is not None:
        print(f'CPU: {result["cpu_percent_known"]:.2f}% of one logical CPU'
              + ("" if result["cpu_complete"] else " known only (process churn or incomplete)"))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--interval", type=float, default=0, help="Optional CPU sample seconds")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    if not 0 <= args.interval <= 60:
        parser.error("interval must be between 0 and 60 seconds")
    uid = os.getuid()
    proc = Path("/proc")
    project = args.root.resolve()
    first = snapshot(proc, uid)
    if args.interval:
        t = time.monotonic()
        time.sleep(args.interval)
        second = snapshot(proc, uid)
        elapsed = time.monotonic() - t
        result = report(with_pss(second, project, proc), project, first, elapsed,
                        os.sysconf("SC_CLK_TCK"))
    else:
        result = report(with_pss(first, project, proc), project)
    if args.json:
        print(json.dumps(result, indent=2))
    else:
        human(result)


if __name__ == "__main__":
    main()
