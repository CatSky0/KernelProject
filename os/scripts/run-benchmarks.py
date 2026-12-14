#!/usr/bin/env python3
"""Build, randomize and run a repeatable QEMU scheduler experiment matrix."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import random
import shlex
import subprocess
import sys
import time

from benchmark_common import (
    BENCH_VERSION, MODES, POLICIES, SCENARIOS, TARGET, load_neighbor, sha256, source_hash,
    workload, write_json,
)

OS_DIR = Path(__file__).resolve().parents[1]
ROOT = OS_DIR.parent


def matrix(policies, scenes, runs, seed, steps):
    rng = random.Random(seed)
    for repeat in range(1, runs + 1):
        block = []
        for scene in scenes:
            for policy in policies:
                if scene == "pressure" and policy not in ("mlfq-runtime", "mlfq-aging"):
                    continue
                for mode in MODES if scene == "overhead" else ("trace-on" if scene != "pressure" else "statistics",):
                    block.append({"scene": scene, "policy": policy, "repeat": repeat, "mode": mode,
                                  "workload": workload(scene, steps)})
        rng.shuffle(block)
        yield from block


def variant(run):
    policy, mode = run["policy"], run["mode"]
    if mode == "statistics":
        return ("mlfq-aging-test" if policy == "mlfq-aging" else "mlfq-runtime-starvation", 0, 0)
    return (policy, int(mode != "no-trace"), 1)


def machine_config(command):
    normalized = command.copy()
    if "-kernel" in normalized:
        normalized[normalized.index("-kernel") + 1] = "<kernel>"
    if "-drive" in normalized:
        index = normalized.index("-drive") + 1
        _, separator, rest = normalized[index].partition(",")
        normalized[index] = "file=<fs-image>" + separator + rest
    return normalized


def make_variant(out, selected, aging_ms="200", target_suffix=""):
    sched, trace, bench = selected
    opts = [f"SCHED={sched}", f"TRACE={trace}", f"BENCH={bench}", f"AGING_MS={aging_ms}",
            "ICOUNT=1", "SNAPSHOT=1", f"TARGET_SUFFIX={target_suffix}"]
    command = ["make", "--no-print-directory", "kernel", *opts]
    build = out / "build" / f"{sched}-{trace}-{bench}{target_suffix}.log"
    with build.open("wb") as log:
        subprocess.run(command, cwd=OS_DIR, stdout=log, stderr=subprocess.STDOUT, check=True)
    rendered = subprocess.check_output(
        ["make", "--no-print-directory", "-n", "boot", *opts], cwd=OS_DIR, text=True,
    ).strip()
    boot = shlex.split(rendered)
    if not boot or "-snapshot" not in boot or "-icount" not in boot:
        raise ValueError("expected snapshot and fixed QEMU instruction counting")
    elf = OS_DIR / "target" / (sched + ("-trace" if trace else "") + ("-bench" if bench else "") + target_suffix)
    elf = elf / TARGET / "release" / "os"
    return {"build_command": command, "build_parameters": opts, "boot_command": boot,
            "qemu_config": machine_config(boot), "kernel_sha256": sha256(elf), "kernel": str(elf)}


def file_system(out):
    with (out / "build" / "fs-img.log").open("wb") as log:
        subprocess.run(["make", "--no-print-directory", "fs-img"], cwd=OS_DIR,
                       stdout=log, stderr=subprocess.STDOUT, check=True)
    return sha256(ROOT / "user" / "target" / TARGET / "release" / "initproc.img")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, default=ROOT / "artifacts" / "benchmarks")
    parser.add_argument("--policy", choices=POLICIES, nargs="+", default=POLICIES)
    parser.add_argument("--scenario", choices=SCENARIOS, nargs="+", default=SCENARIOS)
    parser.add_argument("--runs", type=int)
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--seed", type=int, default=202607)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=int, default=60)
    parser.add_argument("--steps", type=int, help="override iterations for non-pressure scenarios")
    args = parser.parse_args()
    repeats = args.runs if args.runs is not None else 1 if args.quick else 10
    if repeats < 1 or args.jobs < 1 or args.timeout < 1:
        parser.error("runs, jobs and timeout must be positive")
    if args.steps is not None and not 1024 <= args.steps <= 4194304:
        parser.error("steps must be between 1024 and 4194304")
    out = args.out.resolve()
    if out.exists() and any(out.iterdir()):
        parser.error("choose a new experiment directory")
    planned = list(matrix(tuple(dict.fromkeys(args.policy)), tuple(dict.fromkeys(args.scenario)),
                          repeats, args.seed, args.steps))
    if not planned:
        parser.error("pressure is available for mlfq-runtime and mlfq-aging")
    versions = {label: subprocess.check_output(command, cwd=ROOT, text=True).splitlines()[0]
                for label, command in {"rust": ["rustc", "--version"],
                                       "qemu": ["qemu-system-riscv64", "--version"]}.items()}
    (out / "raw").mkdir(parents=True, exist_ok=True)
    (out / "build").mkdir()
    source = source_hash(ROOT)
    plan = {"version": BENCH_VERSION, "source_sha256": source, "seed": args.seed, "jobs": args.jobs,
            "repeats": repeats, "versions": versions, "unsupported_pressure":
            [p for p in args.policy if p not in ("mlfq-runtime", "mlfq-aging") and "pressure" in args.scenario],
            "runs": planned}
    for ordinal, run in enumerate(planned, 1):
        run["id"] = f"{ordinal:04}-{run['scene']}-{run['policy']}-{run['mode']}-r{run['repeat']}"
        directory = out / "raw" / run["id"]
        directory.mkdir()
        write_json(directory / "run.json", {**run, "status": "not_run", "reason": "planned"})
    write_json(out / "plan.json", plan)
    try:
        image = file_system(out)
    except (subprocess.SubprocessError, OSError) as error:
        for run in planned:
            write_json(out / "raw" / run["id"] / "run.json",
                       {**run, "status": "not_run", "reason": f"filesystem build: {error}"})
        return 1
    builds = {}
    for selected in sorted({variant(run) for run in planned}):
        try:
            builds[selected] = make_variant(out, selected)
        except (subprocess.SubprocessError, OSError, ValueError) as error:
            builds[selected] = {"build_error": str(error)}

    runner = load_neighbor("run-baseline")

    def execute(run):
        meta = {**run, **builds[variant(run)], "version": BENCH_VERSION, "versions": versions,
                "source_sha256": source, "filesystem_sha256": image}
        directory = out / "raw" / run["id"]
        if "build_error" in meta:
            write_json(directory / "run.json", {**meta, "status": "not_run", "reason": meta["build_error"]})
            return False
        settings = run["workload"]
        sched, trace, bench = variant(run)
        config = " ".join(map(str, (
            settings["scene"], settings["count"], settings["steps"], settings["chunk"],
            MODES.index(run["mode"]),
        ))) if bench else None
        logfile = directory / "serial.log"
        started = time.monotonic()
        meta.update(status="running", started_unix=time.time())
        write_json(directory / "run.json", meta)
        try:
            runner.run(OS_DIR, logfile, sched, "benchmark_tests" if bench else "starvation_tests",
                       bool(trace), config=config, command=meta["boot_command"], timeout=args.timeout)
        except (RuntimeError, OSError) as error:
            meta.update(status="failed", reason=str(error))
        else:
            meta.update(status="success", reason=None)
        meta["host_elapsed_seconds"] = time.monotonic() - started
        if logfile.exists():
            meta["serial_sha256"] = sha256(logfile)
        write_json(directory / "run.json", meta)
        return meta["status"] == "success"

    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        results = list(pool.map(execute, planned))
    print(f"{out}: {sum(results)}/{len(results)} guest runs completed")
    return int(not all(results))


if __name__ == "__main__":
    raise SystemExit(main())
