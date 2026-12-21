#!/usr/bin/env python3
"""Validate QEMU functional sleep traces and timer boundary coverage."""
import argparse
from collections import defaultdict
from pathlib import Path
import re

from benchmark_common import load_neighbor
trace = load_neighbor("analyze-trace")


def check(path, tie):
    text = path.read_text(encoding="utf-8", errors="replace")
    capture, = trace.read_captures(text)
    status, errors, timeline = trace.assess(capture)
    if status != "complete" or capture.metadata["v"] != 2:
        raise ValueError(f"incomplete v2 trace: {errors}")
    match, = [re.fullmatch(
        r"GWSLEEP session=(\d+) sleep=(\d+) sleep_only=(\d+) triple=(\d+) idle=(\d+) idle_ticks=(\d+) idle_fires=(\d+)",
        line) for line in text.splitlines() if line.startswith("GWSLEEP ")]
    session, sleeps, only, triple, idle, idle_ticks, idle_fires = map(int, match.groups())
    assert session == capture.metadata["session"] and sleeps >= 1
    assert 0 <= triple <= sleeps and 0 <= only <= sleeps and 0 <= idle_fires <= idle
    by_task = defaultdict(list)
    for event in capture.events:
        by_task[event.task].append(event)
    intervals = timeline.intervals
    attempts = []
    for task, events in by_task.items():
        for i, beg in enumerate(events):
            if beg.kind != "SLEEP":
                continue
            wake, *mid = events[i+1:]
            assert wake.kind == "SLEEP_WAKE" and wake.arg0 == beg.arg0 and wake.arg1 == beg.arg1
            assert wake.time >= beg.arg0
            assert next(e for e in mid if e.kind in ("SLEEP_RETURN", "SLEEP")).kind == "SLEEP_RETURN"
            assert all(t != task or state != "RUN" or b <= beg.time or a >= wake.time
                       for a, b, t, _, state in intervals)
            attempts.append((beg, wake))
    assert attempts
    if tie:
        assert len(attempts) == 1 and triple == 1
        wake = attempts[0][1]
        assert any(e.kind == "PREEMPT" and e.arg0 == 2 and e.task != wake.task
                   and wake.time <= e.time <= wake.time + 3000 for e in capture.events)
    else:
        assert len(attempts) == 25 and only > 0 and idle > 0 and idle_ticks > 0 and idle_fires > 0
        times = defaultdict(list)
        for beg,wake in attempts:
            times[beg.arg0].append(wake)
        assert [len(w) for w in times.values() if len(w) > 1] == [2]
        equal, = [w for w in times.values() if len(w) > 1]
        assert equal[0].time == equal[1].time
        assert max(w.time - b.time for b,w in attempts) > 200_000
        if capture.metadata["policy"] in ("mlfq-runtime", "mlfq-aging"):
            worker, = [e.task for e in capture.events if e.kind == "MARK" and e.arg0 == 92]
            assert sum(b.task == worker for b,w in attempts) == 18
            assert any(e.kind == "DEMOTE" and e.task == worker for e in capture.events)
    print(f"{path.name}: {len(attempts)} waits, idle WFI returns={idle}, isolated wake events={only}, triple={triple}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--tie", action="store_true")
    args = parser.parse_args()
    check(args.log, args.tie)
