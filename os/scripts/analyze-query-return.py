#!/usr/bin/env python3
"""Explain burst gateway query latency using v0.9.0 formal serial captures."""
import argparse
from collections import defaultdict
import csv
import hashlib
import io
import json
import math
from pathlib import Path
import re
from statistics import median
from zipfile import BadZipFile, ZipFile

from benchmark_common import load_neighbor, sha256

trace = load_neighbor("analyze-trace")
THRESHOLDS = ("100", "200")
ARRIVALS = (12, 4, 4, 4)
STATES = ("READY", "RUN", "BLOCK", "UNKNOWN")
STAGES = ("issue_to_dispatch", "dispatch_to_exit", "exit_to_reap", "reap_to_return",
          "issue_to_return", "exit_to_return")
METRICS = STAGES + tuple(f"coordinator_{state.lower()}" for state in STATES)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def partition(start, end, intervals):
    """Return disjoint clipped slices including any state not resolved by events."""
    require(end >= start, "exit-to-reap window is reversed")
    clipped = []
    for left, right, state in intervals:
        require(left <= right and state in STATES[:-1], "invalid coordinator interval")
        left, right = max(left, start), min(right, end)
        if right > left:
            clipped.append((left, right, state))
    pieces = []
    cursor = start
    for left, right, state in sorted(clipped):
        require(left >= cursor, "coordinator intervals overlap")
        if left > cursor:
            pieces.append((cursor, left, "UNKNOWN"))
        pieces.append((left, right, state))
        cursor = right
    if cursor < end:
        pieces.append((cursor, end, "UNKNOWN"))
    totals = {state: 0 for state in STATES}
    for left, right, state in pieces:
        totals[state] += right - left
    require(sum(totals.values()) == end - start, "state durations do not close")
    return totals, pieces


def unique(events, kind):
    result = {}
    for key, event in events:
        require(key not in result, f"duplicate {kind} for {key}")
        result[key] = event
    return result


def correlate(events, timeline, owner, arrivals=ARRIVALS, *, burst=True):
    """Join application markers to scheduler events by query and lifecycle ID."""
    begins = [e for e in events if e.kind == "MARK" and e.arg0 == 1]
    require(len(begins) == 1 and begins[0].arg1 == int(burst), "unexpected gateway coordinator marker")
    coordinator = begins[0].task
    require(timeline.tasks[coordinator].parent == owner, "coordinator parent does not match capture owner")
    grouped = defaultdict(list)
    wakes = []
    running = False
    cleanup = set()
    for event in events:
        if event.kind == "MARK":
            grouped[event.arg0].append((event.arg1, event))
        if event.task == coordinator:
            if event.kind == "DISPATCH":
                running = True
            elif event.kind in ("PREEMPT", "YIELD", "EXIT", "BLOCK"):
                running = False
            elif event.kind == "WAKEUP":
                wakes.append(event)
        if running and event.kind == "REAP" and event.arg0 == coordinator:
            cleanup.add(event.seq)
    issues, jobs, returns = (unique(grouped[code], f"MARK {code}") for code in (4, 5, 9))
    require(set(issues) == set(jobs) == set(returns) == set(range(sum(arrivals))),
            "query IDs do not match the arrival plan")
    require(len({e.task for e in jobs.values()}) == len(jobs), "query worker lifecycle reused")

    starts = {}
    for event in events:
        if event.kind == "DISPATCH":
            starts.setdefault(event.task, event)
    creates, exits, reaps = (unique(((e.task, e) for e in events if e.kind == key), key)
                             for key in ("CREATE", "EXIT", "REAP"))
    intervals = [(start, end, "BLOCK" if state == "BLOCKED" else state)
                 for start, end, task, _, state in timeline.intervals if task == coordinator]
    rows, slices, endpoints = [], [], {}
    offset = 0
    for phase, count in enumerate(arrivals, 1):
        earlier = [returns[q].seq for q in range(offset)]
        require(not earlier or max(earlier) < issues[offset].seq, "previous logical round has an outstanding query")
        for query in range(offset, offset + count):
            issue, marked, returned = issues[query], jobs[query], returns[query]
            task = timeline.tasks[marked.task]
            create, first, exit_event, reap = (index[task.task] for index in (creates, starts, exits, reaps))
            require(issue.task == returned.task == task.parent == reap.arg0 == coordinator,
                    f"query {query}: issuer, worker parent, reaper and receiver disagree")
            require(reap.seq in cleanup, f"query {query}: coordinator was not running at REAP")
            require(issue.seq < create.seq < first.seq < marked.seq < exit_event.seq < reap.seq < returned.seq,
                    f"query {query}: invalid event order")
            if query:
                require(issues[query - 1].seq < issue.seq, "query issue order is inconsistent")
            totals, pieces = partition(exit_event.time, reap.time, intervals)
            wake_window = [e for e in wakes if exit_event.seq < e.seq < reap.seq]
            own_wake = [e for e in wake_window if e.arg0 == task.task]
            require(len(own_wake) <= 1, f"query {query}: exit woke coordinator more than once")
            times = (issue.time, first.time, exit_event.time, reap.time, returned.time)
            point_names = ("issue", "dispatch", "exit", "reap", "return")
            durations = [end - start for start, end in zip(times, times[1:])]
            require(min(durations) >= 0 and sum(durations) == returned.time - issue.time,
                    f"query {query}: end-to-end durations do not close")
            row = dict(query=query, logical_round=phase, query_task=task.task, query_pid=task.pid,
                       coordinator_task=coordinator, coordinator_pid=timeline.tasks[coordinator].pid,
                       matching_wakeup_seq=own_wake[0].seq if own_wake else "",
                       other_wakeup_count=len(wake_window) - len(own_wake))
            row.update({f"{name}_ticks": time for name, time in zip(point_names, times)})
            row.update({f"{name}_seq": e.seq for name, e in zip(
                point_names, (issue, first, exit_event, reap, returned))})
            row.update({f"{name}_ticks": value for name, value in zip(STAGES, (
                *durations, returned.time - issue.time, returned.time - exit_event.time))})
            row.update({f"coordinator_{state.lower()}_ticks": duration for state, duration in totals.items()})
            rows.append(row)
            slices.extend(dict(query=query, logical_round=phase, coordinator_task=coordinator,
                               state=state, start_ticks=left, end_ticks=right, duration_ticks=right-left)
                          for left, right, state in pieces)
            endpoints[query] = (issue, returned)
        offset += count
    return rows, slices, endpoints


def verify_capture(payload, manifest):
    require(hashlib.sha256(payload).hexdigest() == manifest["serial_sha256"], "serial SHA-256 mismatch")
    captures = trace.read_captures(payload.decode("utf-8", errors="replace"))
    require(len(captures) == 1, "expected exactly one KTRACE capture")
    capture, = captures
    status, problems, timeline = trace.assess(capture)
    require(status == "complete", "invalid capture: " + "; ".join(problems))
    require(capture.metadata["policy"] == "mlfq-aging", "unexpected trace policy")
    return capture, timeline


def experiment(archive):
    names = archive.namelist()
    require(len(names) == len(set(names)), "duplicate ZIP entries")
    plan = json.loads(archive.read("formal/plan.json"))
    require(plan["version"] == "0.9.0", "expected v0.9.0 experiment archive")
    with io.StringIO(archive.read("formal/runs.csv").decode("utf-8")) as stream:
        records = [row for row in csv.DictReader(stream)
                   if row["scenario"] == "burst" and row["aging_ms"] in THRESHOLDS]
    require(len(records) == 20 and {(r["aging_ms"], int(r["repeat"])) for r in records}
            == {(th, i) for th in THRESHOLDS for i in range(1, 11)}, "expected 10 burst runs per threshold")
    require(len({r["id"] for r in records}) == len(records), "duplicate run IDs")
    common = None
    kernels = {}
    for row in sorted(records, key=lambda r: (int(r["aging_ms"]), int(r["repeat"]))):
        run = row["id"]
        th, repeat = row["aging_ms"], int(row["repeat"])
        require(re.fullmatch(rf"\d{{3}}-burst-{th}-r{repeat}", run) and row["status"] == "success",
                f"invalid or unsuccessful formal run {run}")
        prefix = f"formal/raw/{run}/"
        manifest = json.loads(archive.read(prefix + "run.json"))
        require(all(str(manifest[key]) == row[key] for key in ("id", "scenario", "aging_ms", "repeat", "status"))
                and manifest["program"] == "gateway_burst" and manifest["policy"] == "mlfq-aging",
                f"{run}: metadata mismatch")
        require(manifest["source_sha256"] == plan["source_sha256"], f"{run}: unexpected source fingerprint")
        settings = manifest["build_parameters"]
        require(f"AGING_MS={th}" in settings and "TRACE=1" in settings, f"{run}: invalid build parameters")
        signature = (manifest["qemu_config"], manifest["filesystem_sha256"], manifest["versions"],
                     [option for option in settings if not option.startswith(("AGING_MS=", "TARGET_SUFFIX="))])
        if common is None:
            common = signature
        require(signature == common, f"{run}: non-threshold configuration changed")
        require(kernels.setdefault(th, manifest["kernel_sha256"]) == manifest["kernel_sha256"],
                f"{run}: kernel changed within threshold")
        capture, timeline = verify_capture(archive.read(prefix + "serial.log"), manifest)
        rows, slices, endpoints = correlate(capture.events, timeline, capture.metadata["owner"])
        hz = capture.metadata["hz"]
        metrics = {"query_return_median_ms": median(r["issue_to_return_ticks"] for r in rows),
                   "query_return_max_ms": max(r["issue_to_return_ticks"] for r in rows),
                   "query_dispatch_median_ms": median(r["issue_to_dispatch_ticks"] for r in rows)}
        for name, ticks in metrics.items():
            require(math.isclose(ticks * 1000 / hz, float(row[name]), abs_tol=1e-8),
                    f"{run}: reconstructed {name} differs from v0.9 archive")
        yield manifest, capture, rows, slices, endpoints


def write_csv(path, rows):
    with path.open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)


def example(files, capture, rows, endpoints):
    # The slowest EXIT-to-REAP case in the first logical burst of experimental run 1.
    selected = max((r for r in rows if r["logical_round"] == 1),
                   key=lambda r: (r["exit_to_reap_ticks"], -r["query"]))
    issue, returned = endpoints[selected["query"]]
    coordinator, task = selected["coordinator_task"], selected["query_task"]
    window = [e for e in capture.events if issue.seq <= e.seq <= returned.seq]
    wakers = {e.arg0 for e in window if e.task == coordinator and e.kind == "WAKEUP"}
    hz = capture.metadata["hz"]
    result = [dict(seq=e.seq, since_issue_ms=(e.time-issue.time)*1000/hz, ticks=e.time,
                   task=e.task, pid=e.pid, role=("query" if e.task == task else "coordinator"
                                                if e.task == coordinator else "other"),
                   kind=e.kind, level=e.level, arg0=e.arg0, arg1=e.arg1)
              for e in window if e.task in (task, coordinator) or
              (e.kind == "EXIT" and e.task in wakers) or (e.kind == "REAP" and e.arg0 == coordinator)]
    write_csv(files / f"{selected['run']}-query-{selected['query']}.csv", result)
    return selected


def analyze(path, out):
    require(not out.exists() or out.is_dir() and not any(out.iterdir()), "choose an empty output directory")
    with ZipFile(path) as archive:
        runs = list(experiment(archive))
    for subdir in ("queries", "coordinator-states", "examples"):
        (out / subdir).mkdir(parents=True, exist_ok=True)
    per_run, all_queries, examples, inputs = [], [], [], []
    phases = ("first_burst", "logical_round_2", "logical_round_3", "logical_round_4")
    for manifest, capture, rows, slices, endpoints in runs:
        run, th, repeat = (manifest[key] for key in ("id", "aging_ms", "repeat"))
        hz = capture.metadata["hz"]
        common = dict(run=run, aging_ms=th, repeat=repeat, hz=hz)
        rows = [{**common, **row, **{f"{name}_ms": row[f"{name}_ticks"] * 1000 / hz for name in METRICS}}
                for row in rows]
        groups = [("all", rows), *((name, [r for r in rows if r["logical_round"] == phase])
                                   for phase, name in enumerate(phases, 1))]
        for scope, group in groups:
            totals = dict(**common, scope=scope, n=len(group),
                          matching_wakeups=sum(r["matching_wakeup_seq"] != "" for r in group),
                          queries_with_unknown=sum(r["coordinator_unknown_ticks"] > 0 for r in group))
            for metric in METRICS:
                values = [r[f"{metric}_ms"] for r in group]
                totals[f"{metric}_median_ms"] = median(values)
                totals[f"{metric}_max_ms"] = max(values)
            per_run.append(totals)
        write_csv(out / "queries" / f"{run}.csv", rows)
        write_csv(out / "coordinator-states" / f"{run}.csv", [{**common, **part} for part in slices])
        all_queries.extend(rows)
        inputs.append({**common, "serial_sha256": manifest["serial_sha256"], "kernel_sha256": manifest["kernel_sha256"],
                       "serial_entry": f"formal/raw/{run}/serial.log", "events": len(capture.events)})
        if repeat == 1:
            examples.append(example(out / "examples", capture, rows, endpoints))
    summary = []
    for scope in ("all", *phases, "repeat_1_all", "repeat_1_first_burst"):
        for th in THRESHOLDS:
            group = [r for r in per_run if r["aging_ms"] == th and r["scope"] == scope.removeprefix("repeat_1_")
                     and (not scope.startswith("repeat_1_") or r["repeat"] == 1)]
            for metric in METRICS:
                medians = [r[f"{metric}_median_ms"] for r in group]
                maxima = [r[f"{metric}_max_ms"] for r in group]
                summary.append(dict(scope=scope, aging_ms=th, metric=metric, n_runs=len(group),
                                    n_queries=sum(r["n"] for r in group),
                                    median_of_run_medians_ms=median(medians),
                                    median_of_run_maxima_ms=median(maxima), max_ms=max(maxima)))
    write_csv(out / "all-queries.csv", all_queries)
    write_csv(out / "per-run.csv", per_run)
    write_csv(out / "summary.csv", summary)
    write_csv(out / "examples" / "selected.csv", examples)
    metadata = dict(input_archive=path.name, archive_sha256=sha256(path), data_version="0.9.0",
                    queries=len(all_queries), inputs=inputs)
    (out / "inputs.json").write_text(json.dumps(metadata, indent=2) + "\n", encoding="utf-8", newline="\n")
    return len(runs), len(all_queries)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("benchmark_zip", type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    try:
        runs, queries = analyze(args.benchmark_zip, args.out)
    except (ValueError, OSError, BadZipFile, KeyError) as error:
        parser.exit(1, f"Analysis failed: {error}\n")
    print(f"{runs} validated captures; {queries} query lifecycles; output: {args.out}")
