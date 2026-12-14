"""Check product outputs and reconstruct issue, dispatch and response from KTRACE."""

import argparse
from collections import defaultdict
from pathlib import Path
from statistics import median

from benchmark_common import load_neighbor, write_json

trace = load_neighbor("analyze-trace")
analysis = load_neighbor("analyze-benchmarks")
require = analysis.require


def rol32(value, count):
    return ((value << count) | (value >> (32 - count))) & 0xFFFFFFFF


def reference(first, count, passes):
    """Independent closed form of the per-record normalization recurrence."""
    result = 0
    for offset, index in enumerate(range(first, first + count)):
        timestamp = 1000 + 25 * index
        device = (17 * index + 3) % 32
        status = (index ^ (index >> 3)) % 4
        value = timestamp + device * 2**24 + status * 2**19
        normalized = (value + passes * (rol32(value, 7) | 1) * 31) % 2**32
        result += rol32(normalized, offset % 32)
    return result % 2**31


def capture_report(text, directory, expected_policy=None):
    captures = trace.read_captures(text)
    require(len(captures) == 1, "expected exactly one trace capture")
    capture = captures[0]
    status, errors, timeline = trace.assess(capture)
    trace.export(directory, capture, 1, None)
    require(status == "complete", "invalid trace: " + "; ".join(errors))
    require(expected_policy is None or capture.metadata["policy"] == expected_policy,
            "trace policy mismatch")
    return capture, timeline


def analyze(text, scenario, directory, expected_policy=None):
    capture, timeline = capture_report(text, directory, expected_policy)
    tasks = timeline.tasks
    marks = defaultdict(list)
    reaps = {}
    for event in capture.events:
        if event.kind == "MARK":
            marks[event.arg0].append(event)
        if event.kind == "REAP":
            reaps[event.task] = event
    require(set(marks) == set(range(1, 10)), "missing or unexpected gateway marker")
    for code in (1, 7, 8):
        require(len(marks[code]) == 1, "invalid gateway batch boundary")
    begin, checksum, end = (marks[n][0] for n in (1, 7, 8))
    coordinator = begin.task
    require((begin.arg1, end.arg1) == (int(scenario == "burst"), 24), "scenario or query count changed")
    require(begin.seq < checksum.seq < end.seq and checksum.task == end.task == coordinator,
            "invalid coordinator boundary")
    require(tasks[coordinator].parent == capture.metadata["owner"] and tasks[coordinator].exit_code == 0,
            "invalid coordinator")

    def ordered(code, count):
        entries = {e.arg1: e for e in marks[code]}
        require(len(entries) == len(marks[code]) == count and set(entries) == set(range(count)),
                f"missing or duplicate IDs for marker {code}")
        return [entries[i] for i in range(count)]

    bg = ordered(2, 6)
    issues = ordered(4, 24)
    queries = ordered(5, 24)
    batches = ordered(6, 4)
    returns = ordered(9, 24)
    workers = bg + queries + batches
    require(len({e.task for e in workers}) == len(workers)
            and set(tasks) == {coordinator, *(e.task for e in workers)}, "unexpected worker lifecycle")
    progress = defaultdict(list)
    for mark in marks[3]:
        progress[mark.task].append(mark)
    require(set(progress) == {e.task for e in bg}, "unexpected background progress marker")
    cutoff = issues[0].time + capture.metadata["hz"] * 3 // 10
    require(cutoff <= end.time, "workload ended before the 300 ms observation boundary")
    scale = 1000 / capture.metadata["hz"]
    rows = []
    for role, entries in (("background", bg), ("query", queries), ("batch", batches)):
        for event in entries:
            index = event.arg1
            task = tasks[event.task]
            if role == "background":
                expected = reference(index * 384, 384, 8192)
            elif role == "query":
                expected = reference(8192 + 7 * index, 16, 0)
            else:
                expected = reference(16384 + 192 * index, 192, 256)
            require(task.parent == coordinator and task.exit_code == expected
                    and reaps[task.task].arg0 == coordinator, f"{role} {index} checksum/reap mismatch")
            rows.append(dict(role=role, index=index, task=task.task, pid=task.pid, checksum=expected,
                             first_dispatch=task.first_dispatch, exit=task.exit, reap=task.reap,
                             ready_max_ms=task.ready_max * scale, promotions=task.promotions))
    history = sum(r["checksum"] for r in rows if r["role"] == "background")
    require(history == checksum.arg1, "historical aggregate mismatch")
    for worker in bg:
        checkpoints = progress[worker.task]
        require([e.arg1 for e in checkpoints] == list(range(16, 385, 16))
                and all(worker.seq < e.seq and e.time <= tasks[worker.task].exit for e in checkpoints),
                "invalid background checkpoint sequence")
    query_rows = []
    for issue, query, returned in zip(issues, queries, returns):
        task = tasks[query.task]
        require(issue.task == returned.task == coordinator and issue.time <= task.create
                <= task.first_dispatch <= query.time <= task.exit <= task.reap <= returned.time <= end.time
                and reaps[query.task].seq < returned.seq, "invalid query timing boundary")
        overlap = [worker.arg1 for worker in bg
                   if any(tid == query.task and kind == "RUN" and max(start, worker.time)
                          < min(stop, tasks[worker.task].exit)
                          for start, stop, tid, _, kind in timeline.intervals)]
        query_rows.append(dict(id=issue.arg1, issue_ticks=issue.time, issue_since_batch_ms=(issue.time - begin.time) * scale,
                               first_dispatch_ticks=task.first_dispatch, return_ticks=returned.time,
                               first_dispatch_ms=(task.first_dispatch - issue.time) * scale,
                               ready_to_dispatch_ms=(task.first_dispatch - task.first_ready) * scale,
                               return_ms=(returned.time - issue.time) * scale,
                               background_in_progress=",".join(map(str, overlap))))
    arrivals = (12, 4, 4, 4) if scenario == "burst" else (6, 6, 6, 6)
    start = 0
    for batch, count in zip(batches, arrivals):
        stop = start + count
        require(all(issues[i].seq < issues[i + 1].seq for i in range(start, stop - 1)),
                "queries were not issued in plan order")
        if stop < len(issues):
            require(max(reaps[batch.task].seq, *(e.seq for e in returns[start:stop])) < issues[stop].seq,
                    "next logical round started early")
        start = stop
    overlap_count = sum(bool(row["background_in_progress"]) for row in query_rows)
    require(overlap_count > 0, "queries did not overlap a background lifecycle")
    result = dict(elapsed_ms=(end.time - begin.time) * scale, overlap_queries=overlap_count,
                  query_return_median_ms=median(r["return_ms"] for r in query_rows),
                  query_return_max_ms=max(r["return_ms"] for r in query_rows),
                  query_dispatch_median_ms=median(r["first_dispatch_ms"] for r in query_rows),
                  bg_max_wait_ms=max(tasks[e.task].ready_max for e in bg) * scale,
                  bg_promotions=sum(tasks[e.task].promotions for e in bg),
                  bg_records_total=6 * 384, history_checksum=history)
    # A worker whose last checkpoint was before issue contributes zero.
    result["bg_progress_fixed"] = sum(
        max((e.arg1 for e in progress[w.task] if e.time <= cutoff), default=0)
        - max((e.arg1 for e in progress[w.task] if e.time < issues[0].time), default=0)
        for w in bg)
    analysis.write_csv(directory / "gateway-tasks.csv", rows)
    analysis.write_csv(directory / "queries.csv", query_rows)
    write_json(directory / "gateway.json", result)
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("scenario", choices=("normal", "burst"))
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    print(analyze(args.log.read_text(encoding="utf-8", errors="replace"), args.scenario, args.out))
