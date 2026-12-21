#!/usr/bin/env python3
"""Validate benchmark provenance and aggregate independent QEMU boots."""

import argparse
from collections import Counter, defaultdict
import csv
from functools import lru_cache
import hashlib
from pathlib import Path
import re
import statistics

from benchmark_common import MODES, SHELL_RESULT, checksum, expected_steps, load_neighbor, read_json, write_json

trace = load_neighbor("analyze-trace")
expected_checksum = lru_cache(maxsize=64)(checksum)
TASK_TIMES = ("response", "turnaround", "ready_total", "ready_max", "cpu")
RUN_METRICS = (
    "elapsed_ms", "throughput_per_s", "dispatches", "context_switches", "preemptions", "yields",
    "outside_dispatches", "outside_preemptions", "response_p50_ms", "turnaround_p50_ms",
    "ready_total_p50_ms", "ready_max_ms", "cpu_ms", "jain_15ms", "promotions", "demotions",
    "bg_progress", "bg_cpu_ms", "bg_ready_ms", "bg_max_wait_ms", "bg_promotions", "bg_dispatches",
    "front_response_mean_ms", "front_response_max_ms",
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def checked_serial(raw, expected_hash):
    """Check the exact recorded bytes before decoding any guest output."""
    require(hashlib.sha256(raw).hexdigest() == expected_hash, "raw serial SHA-256 mismatch")
    result = SHELL_RESULT.search(raw)
    require(result is not None, "guest completion not recorded")
    require(result[1] == b"0", "non-zero guest exit status")
    return raw.decode("utf-8", "replace")


def values(line):
    fields = re.findall(r"(\w+)=([\da-f]+)", line)
    return {key: int(value, 16 if key == "order" else 10) for key, value in fields}


def one_line(text, prefix):
    found = [line for line in text.splitlines() if line.startswith(prefix)]
    require(len(found) == 1, f"expected exactly one {prefix.strip()} line")
    return found[0]


def describe(numbers):
    numbers = sorted(numbers)
    if not numbers:
        return None
    quantiles = statistics.quantiles(numbers, n=4, method="inclusive") if len(numbers) >= 4 else None
    return {
        "n": len(numbers), "mean": statistics.fmean(numbers), "median": statistics.median(numbers),
        "min": numbers[0], "max": numbers[-1],
        "sd": statistics.stdev(numbers) if len(numbers) > 1 else None,
        "p25": quantiles[0] if quantiles else None, "p75": quantiles[2] if quantiles else None,
        "p95": statistics.quantiles(numbers, n=20, method="inclusive")[18] if len(numbers) >= 20 else None,
    }


def within_window(intervals, tids, begin, end):
    totals = dict.fromkeys(tids, 0)
    for start, stop, task, _, kind in intervals:
        if task in totals and kind == "RUN":
            totals[task] += max(0, min(stop, end) - max(start, begin))
    return totals


def jain(values):
    values = list(values)
    if len(values) < 2 or sum(values) == 0:
        return None
    return sum(values) ** 2 / (len(values) * sum(value ** 2 for value in values))


def verify_manifest(planned, observed, plan):
    require(all(observed.get(key) == val for key, val in planned.items()), "manifest differs from plan")
    require(observed["versions"] == plan["versions"] and
            observed["source_sha256"] == plan["source_sha256"], "source or toolchain identity mismatch")
    require(all(re.fullmatch(r"[\da-f]{64}", observed[key])
                for key in ("kernel_sha256", "filesystem_sha256", "serial_sha256")), "invalid artifact hash")
    command = observed["boot_command"]
    normalized = command.copy()
    normalized[normalized.index("-kernel") + 1] = "<kernel>"
    drive = normalized.index("-drive") + 1
    normalized[drive] = "file=<fs-image>," + normalized[drive].split(",", 1)[1]
    require(normalized == observed["qemu_config"] and "-snapshot" in command
            and command[command.index("-icount") + 1] == "shift=3,align=off,sleep=off",
            "QEMU command differs from declared fixed configuration")


def pressure(text, expected):
    measurement = values(one_line(text, "[starvation] hz="))
    front = values(one_line(text, "[starvation] spawned="))
    config = values(one_line(text, "[starvation] front_tasks="))
    require(all(config[key] == expected[key] for key in ("front_tasks", "front_steps"))
            and config["bg_steps"] == expected["bg_steps_per_batch"], "pressure workload changed")
    require(all(front[key] == expected["front_tasks"] for key in
                ("spawned", "exited", "reaped", "first_q0")) and
            all(front[key] == 0 for key in ("failed", "lower_dispatches", "gaps")),
            "foreground pressure or reap checks failed")
    require(measurement["hz"] > 0 and measurement["duration"] > 0
            and 0 <= measurement["bg_max_wait"] <= measurement["bg_ready"] <= measurement["duration"]
            and 0 <= measurement["bg_cpu"] <= measurement["duration"], "invalid pressure clock or counters")
    scale = 1000 / measurement["hz"]
    elapsed = measurement["duration"] * scale
    return {
        "elapsed_ms": elapsed, "throughput_per_s": front["reaped"] * 1000 / elapsed,
        "bg_progress": measurement["bg_progress"], "bg_cpu_ms": measurement["bg_cpu"] * scale,
        "bg_ready_ms": measurement["bg_ready"] * scale,
        "bg_max_wait_ms": measurement["bg_max_wait"] * scale,
        "bg_promotions": measurement["bg_boosts"], "bg_dispatches": measurement["bg_dispatches"],
        "front_response_mean_ms": front["response_total"] * scale / front["spawned"],
        "front_response_max_ms": front["response_max"] * scale,
    }


def role(scene, ordinal):
    if scene == "mixed":
        return "short" if ordinal % 2 else "long"
    if scene == "yield":
        return "continuous" if ordinal == 1 else "yielding"
    return "worker"


def benchmark(text, record, capture_dir):
    config = record["workload"]
    mode = MODES.index(record["mode"])
    expected = {key: config[key] for key in ("scene", "count", "steps", "chunk")}
    expected["mode"] = mode
    require(values(one_line(text, "[benchmark] INPUT ")) == expected, "guest used different workload")
    measured = values(one_line(text, "[benchmark] MEASURE "))
    require(measured["mode"] == mode and measured["created"] == measured["reaped"] == config["count"]
            and 0 <= measured["begin"] < measured["end"] and measured["hz"] > 0,
            "invalid measured clock, trace mode or process counts")
    workers = [values(line) for line in text.splitlines() if line.startswith("[benchmark] WORKER ")]
    require(len(workers) == config["count"], "missing worker results")
    for ordinal, worker in enumerate(workers, 1):
        count = expected_steps(config, ordinal)
        require(worker["ordinal"] == ordinal and worker["pid"] > 0 and worker["steps"] == count
                and worker["checksum"] == expected_checksum(count), "worker output or checksum mismatch")
    require(record["scene"] not in ("churn", "overhead") or
            len({worker["pid"] for worker in workers}) < len(workers), "expected PID reuse absent")
    prefix = [int(token) for token in one_line(text, "[benchmark] ORDER").split()[2:]]
    require(len(prefix) == min(32, measured["dispatches"]) and
            all(1 <= item <= len(workers) for item in prefix), "dispatch order sample inconsistent")
    require(measured["dispatches"] >= len(workers) and
            measured["dispatches"] == len(workers) + measured["preemptions"] + measured["yields"],
            "closed dispatch or stop counters inconsistent")
    scale = 1000 / measured["hz"]
    elapsed = (measured["end"] - measured["begin"]) * scale
    result = {
        "elapsed_ms": elapsed, "throughput_per_s": config["count"] * 1000 / elapsed,
        "dispatches": measured["dispatches"], "context_switches": 2 * measured["dispatches"],
        "preemptions": measured["preemptions"], "yields": measured["yields"],
        "outside_dispatches": measured["outside_dispatches"],
        "outside_preemptions": measured["outside_preemptions"],
        "dispatch_hash": f"{measured['order']:016x}", "dispatch_prefix": prefix,
    }
    captures = trace.read_captures(text)
    require(len(captures) == int(mode != 0), "unexpected number of captures")
    if mode == 0:
        return result, [], []
    capture = captures[0]
    status, problems, timeline = trace.assess(capture)
    trace.export(capture_dir, capture, 1, None)
    require(status == ("complete" if mode == 2 else "disabled"), "; ".join(problems) or "trace mode mismatch")
    meta = capture.metadata
    require(meta["policy"] == record["policy"] and meta["hz"] == measured["hz"]
            and meta["start"] <= measured["begin"] < measured["end"] <= meta["end"], "trace clock mismatch")
    if mode == 1:
        return result, [], []
    tasks = list(timeline.tasks.values())
    require(len(tasks) == len(workers), "trace and measured worker counts differ")
    ordinals = {task.task: index for index, task in enumerate(tasks, 1)}
    order = [ordinals[event.task] for event in capture.events if event.kind == "DISPATCH"]
    digest = 0xcbf29ce484222325
    for worker in order:
        digest = ((digest ^ worker) * 0x100000001b3) & ((1 << 64) - 1)
    require(order[:32] == prefix and digest == measured["order"], "dispatch order differs from events")
    require(all(measured[key] == sum(getattr(task, key) for task in tasks)
                for key in ("dispatches", "preemptions", "yields")), "event counters disagree with observer")
    require(all(measured["begin"] <= event.time <= measured["end"] for event in capture.events),
            "captured event outside measured workload")
    task_rows = []
    for worker, task in zip(workers, tasks):
        require(worker["pid"] == task.pid and worker["checksum"] == task.exit_code, "trace identity mismatch")
        row = {"run": record["id"], "policy": record["policy"], "scenario": record["scene"],
               "mode": record["mode"], **worker, "task": task.task,
               "role": role(record["scene"], worker["ordinal"])}
        actual = task.metrics()
        for key in TASK_TIMES:
            row[f"{key}_ms"] = actual[key] * scale
        for key in ("dispatches", "preemptions", "yields", "promotions", "demotions",
                    "context_switch_in", "context_switch_out", "task_changes_in"):
            row[key] = actual[key]
        task_rows.append(row)
    intervals = [{"run": record["id"], "ordinal": ordinals[task], "pid": pid, "kind": kind,
                  "start_ms": (start - measured["begin"]) * scale,
                  "end_ms": (end - measured["begin"]) * scale}
                 for start, end, task, pid, kind in sorted(timeline.intervals)]
    result.update({f"{key}_p50_ms": statistics.median(task[key + "_ms"] for task in task_rows)
                   for key in ("response", "turnaround", "ready_total")})
    result.update(ready_max_ms=max(task["ready_max_ms"] for task in task_rows),
                  cpu_ms=sum(task["cpu_ms"] for task in task_rows),
                  promotions=sum(task["promotions"] for task in task_rows),
                  demotions=sum(task["demotions"] for task in task_rows))
    if record["scene"] == "equal":
        begin = max(task.first_ready for task in tasks)
        end = begin + (measured["hz"] * 15 + 999) // 1000
        result["jain_15ms"] = (
            jain(within_window(timeline.intervals, ordinals, begin, end).values())
            if end <= min(task.exit for task in tasks) else None
        )
    return result, task_rows, intervals


def write_csv(path, rows, default_fields=()):
    fields = list(dict.fromkeys([*default_fields, *(key for row in rows for key in row)]))
    with path.open("w", newline="", encoding="utf-8") as output:
        writer = csv.DictWriter(output, fieldnames=fields)
        writer.writeheader()
        writer.writerows(rows)


def run_groups(rows):
    groups = defaultdict(list)
    for row in rows:
        if row["status"] == "success":
            groups[row["scene"], row["policy"], row["mode"]].append(row)
    result = []
    for (scene, policy, mode), group in sorted(groups.items()):
        for metric in RUN_METRICS:
            stats = describe([row[metric] for row in group if row.get(metric) is not None])
            if stats:
                result.append({"scene": scene, "policy": policy, "mode": mode, "metric": metric, **stats})
    return result


def task_groups(tasks):
    per_boot = defaultdict(list)
    for row in tasks:
        per_boot[row["scenario"], row["policy"], row["mode"], row["role"], row["run"]].append(row)
    cohorts = defaultdict(list)
    for (*key, _), boot in per_boot.items():
        for metric in TASK_TIMES:
            cohorts[*key, metric + "_ms"].append(statistics.median(row[metric + "_ms"] for row in boot))
    return [{"scene": scene, "policy": policy, "mode": mode, "role": group, "metric": metric,
             **describe(boot_values)}
            for (scene, policy, mode, group, metric), boot_values in sorted(cohorts.items())]


def contrasts(rows):
    good = {(r["scene"], r["repeat"], r["policy"], r["mode"]): r for r in rows if r["status"] == "success"}
    pairs = []
    for (scene, repeat, policy, mode), current in sorted(good.items()):
        if scene == "overhead":
            baseline = {"trace-off": "no-trace", "trace-on": "trace-off"}.get(mode)
            reference = good.get((scene, repeat, policy, baseline))
        else:
            baseline = {"mlfq": "rr", "mlfq-runtime": "mlfq", "mlfq-aging": "mlfq-runtime"}.get(policy)
            reference = good.get((scene, repeat, baseline, mode))
        if not reference:
            continue
        for metric in RUN_METRICS:
            a, b = reference.get(metric), current.get(metric)
            if a is not None and b is not None:
                pairs.append({"scene": scene, "repeat": repeat, "policy": policy, "mode": mode,
                              "reference_policy": reference["policy"], "reference_mode": reference["mode"],
                              "metric": metric, "before": a, "after": b, "delta": b - a,
                              "relative_pct": None if a == 0 else 100 * (b - a) / a,
                              "dispatch_order_equal": (current["dispatch_hash"] == reference["dispatch_hash"])
                              if "dispatch_hash" in current and "dispatch_hash" in reference else None})
    return pairs


def analyze(directory):
    plan = read_json(directory / "plan.json")
    require(bool(plan.get("runs")), "missing experiment plan")
    require(len({r["id"] for r in plan["runs"]}) == len(plan["runs"]), "duplicate planned run ID")
    processed = directory / "processed"
    reports = directory / "reports"
    processed.mkdir(exist_ok=True)
    reports.mkdir(exist_ok=True)
    observed = []
    for planned in plan["runs"]:
        try:
            meta = read_json(directory / "raw" / planned["id"] / "run.json")
            require(isinstance(meta, dict), "metadata must be an object")
        except (ValueError, OSError) as error:
            meta = {"status": "incomplete", "reason": f"invalid run metadata: {error}"}
        observed.append((planned, meta))
    signatures = defaultdict(set)
    for planned, meta in observed:
        if meta.get("status") == "success":
            signatures["machine"].add((tuple(meta.get("qemu_config", [])), meta.get("filesystem_sha256")))
            signatures["workload", planned["scene"]].add(tuple(sorted(planned["workload"].items())))
            signatures["kernel", planned["policy"], planned["mode"] != "no-trace",
                       planned["scene"] == "pressure"].add(meta.get("kernel_sha256"))
    rows, tasks, intervals = [], [], []
    for planned, meta in observed:
        state = meta.get("status", "not_run")
        row = {"id": planned["id"], "scene": planned["scene"], "policy": planned["policy"],
               "mode": planned["mode"], "repeat": planned["repeat"], "status": state,
               "reason": meta.get("reason", "missing raw metadata"), "host_elapsed_seconds": meta.get("host_elapsed_seconds")}
        rows.append(row)
        if state == "running":
            row.update(status="failed", reason="interrupted execution")
        if state != "success":
            continue
        try:
            verify_manifest(planned, meta, plan)
            kernel_group = ("kernel", planned["policy"], planned["mode"] != "no-trace",
                            planned["scene"] == "pressure")
            require(all(len(signatures[key]) == 1 for key in
                        ("machine", ("workload", planned["scene"]), kernel_group)),
                    "inconsistent QEMU, input or kernel configuration")
            log = directory / "raw" / planned["id"] / "serial.log"
            text = checked_serial(log.read_bytes(), meta["serial_sha256"])
            if planned["scene"] == "pressure":
                one_line(text, "[starvation] ALL PASSED")
                row.update(pressure(text, planned["workload"]))
            else:
                one_line(text, "[benchmark] ALL PASSED")
                measured, workers, spans = benchmark(text, meta, processed / "trace" / planned["id"])
                row.update(measured)
                tasks.extend(workers)
                intervals.extend(spans)
        except (KeyError, ValueError, OSError, TypeError, IndexError) as error:
            row.update(status="incomplete", reason=str(error))
    groups, paired = run_groups(rows), contrasts(rows)
    write_csv(processed / "runs.csv", rows)
    write_csv(processed / "tasks.csv", tasks, ("run", "task"))
    write_csv(processed / "intervals.csv", intervals, ("run", "kind"))
    write_csv(processed / "run-summary.csv", groups, ("scene", "metric"))
    write_csv(processed / "task-summary.csv", task_groups(tasks), ("scene", "metric"))
    write_csv(processed / "paired-contrasts.csv", paired, ("scene", "metric"))
    report = {"status_counts": dict(Counter(row["status"] for row in rows)), "groups": groups,
              "unsupported_pressure": plan["unsupported_pressure"], "runs": rows}
    write_json(processed / "summary.json", report)
    descriptive = ["# Scheduler benchmark results", "",
                   f"Independent QEMU boots by status: {report['status_counts']}.",
                   "Times are QEMU virtual milliseconds. Task statistics first reduce tasks within a boot.",
                   "Jain uses the same 15 ms window for comparable equal-work workers.", "",
                   "| Scenario | Policy | Mode | Metric | Boots | Median | Std. dev. | Range |",
                   "| --- | --- | --- | --- | ---: | ---: | ---: | --- |"]
    for row in groups:
        if row["metric"] in ("elapsed_ms", "response_p50_ms", "ready_max_ms", "bg_max_wait_ms",
                             "bg_progress", "jain_15ms", "front_response_max_ms"):
            sd = f'{row["sd"]:.3f}' if row["sd"] is not None else "—"
            descriptive.append(
                f'| {row["scene"]} | {row["policy"]} | {row["mode"]} | {row["metric"]} | '
                f'{row["n"]} | {row["median"]:.3f} | {sd} | {row["min"]:.3f}–{row["max"]:.3f} |')
    descriptive.extend(("", "## Unusable or unexecuted runs", ""))
    invalid = [row for row in rows if row["status"] != "success"]
    descriptive.extend(f'- {row["id"]} ({row["status"]}) {row["reason"]}' for row in invalid)
    if not invalid:
        descriptive.append("All planned runs validated.")
    (reports / "benchmark-summary.md").write_text("\n".join(descriptive) + "\n", encoding="utf-8")
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("experiment", type=Path)
    args = parser.parse_args()
    counts = analyze(args.experiment)["status_counts"]
    print(counts)
    raise SystemExit(int(any(status != "success" for status in counts)))
