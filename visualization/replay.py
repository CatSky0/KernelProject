#!/usr/bin/env python3
"""Convert complete, validated KTRACE captures into browser replay JSON."""

import argparse
import hashlib
import json
import re
import runpy
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TRACE = runpy.run_path(str(ROOT / "os/scripts/analyze-trace.py"))


def build(data, source, gateway=False):
    serial = data.decode("utf-8", "replace")
    captures = TRACE["read_captures"](serial)
    if not captures:
        raise ValueError("日志没有 KTRACE 捕获")
    banner = re.search(r"\[kernel\] KernelProject v([^\s]+)", serial)
    result = {
        "source": source,
        "sha256": hashlib.sha256(data).hexdigest(),
        "kernelVersion": banner[1] if banner else None,
        "gateway": gateway,
        "captures": [],
        "resourceSnapshots": {},
    }
    if gateway:
        snapshots = re.findall(r"\[ipc-resources-(before|after)\] ([^\r\n]+)", serial)
        result["resourceSnapshots"] = dict(snapshots)
    first = None
    last_session = 0
    for capture in captures:
        meta = capture.metadata
        if meta and meta["session"] <= last_session:
            capture.problems.append("non-increasing session ID")
        status, errors, timeline = TRACE["assess"](capture, first)
        if meta:
            first = meta["first"] + meta["stored"] + meta["dropped"]
            last_session = meta["session"]
        events, tasks, intervals = [], [], []
        if status == "complete":
            start = meta["start"]
            events = [[event.seq, event.time - start, event.pid, event.task, event.kind,
                       event.level, event.arg0, event.arg1] for event in capture.events]
            tasks = [{"id": task.task, "pid": task.pid, "parent": task.parent}
                     for task in timeline.tasks.values()]
            intervals = [[begin - start, end - start, task, kind]
                         for begin, end, task, _, kind in sorted(timeline.intervals)]
        result["captures"].append(dict(metadata=meta, status=status, errors=errors,
                                       events=events, tasks=tasks, intervals=intervals))
    return result


def verify_demo(replay):
    if len(replay["captures"]) != 1 or replay["captures"][0]["status"] != "complete":
        raise ValueError("expected exactly one complete gateway demo capture")
    events = replay["captures"][0]["events"]
    marks = [(task, a, b) for _, _, _, task, kind, _, a, b in events if kind == "MARK"]
    roles = {a: [task for task, mark, _ in marks if mark == a] for a in (31, 32, 33, 34, 47)}
    if [len(roles[role]) for role in roles] != [1, 1, 1, 6, 1]:
        raise ValueError("gateway demo worker count mismatch")
    if len(set(sum(roles.values(), []))) != 10:
        raise ValueError("gateway demo roles must have distinct tasks")
    for tag, task, count in ((36, roles[31][0], 24), (42, roles[33][0], 24),
                             (48, roles[47][0], 8), (49, roles[47][0], 8)):
        if [b for owner, a, b in marks if a == tag and owner == task] != list(range(count)):
            raise ValueError(f"gateway demo mark {tag} is incomplete or out of order")
    if sum(event[4] == "PIPE_FREE" for event in events) != 2:
        raise ValueError("expected the release of both gateway pipes")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--source")
    parser.add_argument("--gateway", action="store_true", help="validate the v1.0.0 gateway demo")
    args = parser.parse_args()
    try:
        replay = build(args.log.read_bytes(), args.source or args.log.name, args.gateway)
        if args.gateway:
            verify_demo(replay)
        args.out.write_text(json.dumps(replay, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
        if not any(c["status"] == "complete" for c in replay["captures"]):
            parser.exit(1, "no complete KTRACE capture\n")
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
