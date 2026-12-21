#!/usr/bin/env python3
"""Compare the two wait modes on the unchanged mixed workload."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import random
import re
import statistics
import subprocess
import time

from benchmark_common import POLICIES, load_neighbor, sha256, source_hash, workload, write_json

runner = load_neighbor("run-benchmarks")
guest = load_neighbor("run-baseline")
analysis = load_neighbor("analyze-benchmarks")


def attribution(text, measured):
    summary = analysis.values(analysis.one_line(text, "[benchmark] ATTRIBUTION "))
    analysis.require(summary["overflow"] == 0, "attribution capacity exceeded")
    hz = analysis.values(analysis.one_line(text, "[benchmark] MEASURE "))["hz"]
    pattern = re.compile(r"^\[benchmark\] TASK id=(\d+) pid=(\d+) role=(\w+) "
                         r"dispatches=(\d+) cpu=(\d+) yields=(\d+) retries=(\d+)$", re.M)
    rows = [{"id": int(identity), "pid": int(pid), "role": role, "dispatches": int(dispatches),
             "cpu_ms": int(cpu) * 1000 / hz, "yields": int(yields), "retries": int(retries)}
            for identity, pid, role, dispatches, cpu, yields, retries in pattern.findall(text)]
    analysis.require(len({r["id"] for r in rows}) == len(rows)
                     and sum(r["role"] == "coordinator" for r in rows) == 1, "invalid task attribution")
    for worker, key in ((True, "dispatches"), (False, "outside_dispatches")):
        analysis.require(sum(r["dispatches"] for r in rows if (r["role"] == "worker") == worker)
                         == measured[key], "dispatch totals disagree")
    analysis.require(sum(r["cpu_ms"] for r in rows) <= measured["elapsed_ms"] + 1e-8,
                     "attributed time exceeds measurement window")
    return rows, summary


def report(out, results):
    analysis.write_csv(out / "runs.csv", results)
    available = [r for r in results if r["status"] == "success"]
    stats = []
    for key in sorted({(r["policy"], r["wait"]) for r in available}):
        cohort = [r for r in available if (r["policy"], r["wait"]) == key]
        for metric in cohort[0]:
            if metric not in {"repeat", "launch"} and isinstance(cohort[0][metric], (int, float)):
                nums = [r[metric] for r in cohort]
                stats.append(dict(policy=key[0], wait=key[1], metric=metric, n=len(nums),
                                  median=statistics.median(nums), min=min(nums), max=max(nums)))
    analysis.write_csv(out / "summary.csv", stats)
    return len(available)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--policy", nargs="+", choices=POLICIES, default=POLICIES)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--seed", type=int, default=202608)
    args = parser.parse_args()
    if min(args.runs, args.jobs) < 1:
        parser.error("positive --runs and --jobs required")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error("choose an empty output directory")
    (out / "build").mkdir()
    (out / "raw").mkdir()
    (out / "processed").mkdir()
    versions = {tool: subprocess.check_output([tool, "--version"], cwd=runner.ROOT, text=True).splitlines()[0]
                for tool in ("rustc", "qemu-system-riscv64")}
    plan = {"version": "0.8.0", "source_sha256": source_hash(runner.ROOT),
            "versions": versions, "seed": args.seed, "jobs": args.jobs, "runs": args.runs,
            "policies": list(dict.fromkeys(args.policy)), "workload": workload("mixed")}
    write_json(out / "plan.json", plan)
    try:
        image = runner.file_system(out)
    except (OSError, subprocess.SubprocessError) as error:
        image = None
        write_json(out / "build-error.json", {"reason": str(error)})
    rng = random.Random(args.seed)
    results = []
    # Finish the primary MLFQ comparison before starting the other policies.
    for policies in ([p for p in plan["policies"] if p == "mlfq"],
                     [p for p in plan["policies"] if p != "mlfq"]):
        builds = {}
        for policy in policies:
            try:
                builds[policy] = runner.make_variant(out, (policy, 1, 1)) if image else {"build_error": "filesystem build failed"}
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                builds[policy] = {"build_error": str(error)}
        runs = []
        for repeat in range(1, args.runs + 1):
            block = [(policy, mode, repeat) for policy in policies for mode in ("poll", "block")]
            rng.shuffle(block)
            runs.extend(block)

        def execute(item):
            launch, (policy, mode, repeat) = item
            rid = f"{launch:03}-{policy}-{mode}-r{repeat}"
            folder = out / "raw" / rid
            folder.mkdir()
            meta = {**plan, **builds[policy], "id": rid, "policy": policy,
                    "wait": mode, "repeat": repeat, "filesystem_sha256": image}
            row = {"id": rid, "launch": launch, "policy": policy, "wait": mode, "repeat": repeat}
            log = folder / "serial.log"
            start = time.monotonic()
            if "build_error" in meta:
                row.update(status="not_run", reason=meta["build_error"])
            else:
                try:
                    config = plan["workload"]
                    guest.run(runner.OS_DIR, log, policy, "benchmark_tests", True,
                              config=f"0 4 {config['steps']} {config['chunk']} 2 {int(mode == 'block')}",
                              command=meta["boot_command"])
                    text = log.read_text(encoding="utf-8", errors="replace")
                    measured, tasks, _ = analysis.benchmark(text, {**meta, "scene": "mixed", "mode": "trace-on"},
                                                           out / "processed" / rid)
                    counters, summary = attribution(text, measured)
                    analysis.require(summary["wait"] == int(mode == "block"), "wait mode mismatch")
                    analysis.write_csv(folder / "tasks.csv", counters)
                    analysis.write_csv(folder / "workers.csv", tasks)
                    row.update(status="success", reason="", **{k: v for k, v in measured.items() if k != "dispatch_prefix"})
                    for role in ("coordinator", "shell", "init", "worker", "other"):
                        for metric in ("dispatches", "cpu_ms", "retries", "yields"):
                            row[f"{role}_{metric}"] = sum(r[metric] for r in counters if r["role"] == role)
                except (ValueError, OSError, RuntimeError, KeyError) as error:
                    row.update(status="failed", reason=str(error))
            row["host_elapsed_seconds"] = time.monotonic() - start
            write_json(folder / "run.json", {**meta, **row, "serial_sha256": sha256(log) if log.exists() else None})
            return row

        with ThreadPoolExecutor(max_workers=args.jobs) as pool:
            results.extend(pool.map(execute, enumerate(runs, start=len(results) + 1)))
    successes = report(out, results)
    print(f"{successes}/{len(results)} validated")
    return int(successes != len(results))


if __name__ == "__main__":
    raise SystemExit(main())
