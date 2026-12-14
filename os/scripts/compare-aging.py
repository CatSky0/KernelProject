#!/usr/bin/env python3
"""Run one-factor Aging experiments and keep every serial log and outcome."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import random
import statistics
import subprocess
import sys
import time

from benchmark_common import load_neighbor, sha256, source_hash, write_json

build = load_neighbor("run-benchmarks")
runner = load_neighbor("run-baseline")
gateway = load_neighbor("gateway-analysis")
analysis = load_neighbor("analyze-benchmarks")

THRESHOLDS = ("off", "200", "100", "400")


def pressure(text, directory, threshold):
    capture, _ = gateway.capture_report(text, directory, "mlfq-aging-test")
    config = {"front_tasks": 384, "front_steps": 32768, "bg_steps_per_batch": 8192}
    stats = analysis.pressure(text, config)
    raw = analysis.values(analysis.one_line(text, "[starvation] hz="))
    total = analysis.values(analysis.one_line(text, "[starvation] total_ms="))["total_ms"]
    analysis.require(raw["duration"] >= raw["hz"] // 2 and raw["hz"] == capture.metadata["hz"]
                     and 0 <= raw["progress_500"] <= raw["bg_progress"], "invalid fixed observation window")
    stats["pressure_duration_ms"] = stats.pop("elapsed_ms")
    stats["elapsed_ms"] = total
    stats["bg_progress_fixed"] = raw["progress_500"]
    return stats


def summarize(rows):
    for scenario, threshold in sorted({(r["scenario"], r["aging_ms"]) for r in rows}):
        group = [r for r in rows if (r["scenario"], r["aging_ms"]) == (scenario, threshold)]
        valid = [r for r in group if r["status"] == "success"]
        result = dict(scenario=scenario, aging_ms=threshold, planned=len(group), n=len(valid))
        if not valid:
            yield result
        for key, value in sorted((valid[0] if valid else {}).items()):
            if isinstance(value, (int, float)) and key != "repeat":
                data = [r[key] for r in valid]
                yield {**result, "metric": key, "median": statistics.median(data), "min": min(data), "max": max(data)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--seed", type=int, default=202609)
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--scenario", nargs="+", choices=("pressure", "burst"), default=("pressure", "burst"))
    parser.add_argument("--aging", nargs="+", choices=THRESHOLDS, default=THRESHOLDS)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    repeats = 1 if args.quick else args.runs
    if min(repeats, args.jobs) < 1:
        parser.error("repeats and jobs must be positive")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if any(out.iterdir()):
        parser.error("select an empty output directory")
    for folder in ("raw", "build", "processed"):
        (out / folder).mkdir()
    versions = {command: subprocess.check_output([command, "--version"], cwd=build.ROOT, text=True).splitlines()[0]
                for command in ("rustc", "qemu-system-riscv64")}
    rng = random.Random(args.seed)
    cases = list(dict.fromkeys((scene, threshold) for scene in args.scenario for threshold in args.aging))
    schedule = []
    for repeat in range(1, repeats + 1):
        block = cases.copy()
        rng.shuffle(block)
        schedule.extend((scene, threshold, repeat) for scene, threshold in block)
    plan = dict(version="0.9.0", base="1dd137b", argv=sys.argv[1:], jobs=args.jobs, seed=args.seed,
                versions=versions, source_sha256=source_hash(build.ROOT), schedule=schedule,
                pressure_window_ms=500, gateway_window_ms=300)
    write_json(out / "plan.json", plan)
    try:
        image = build.file_system(out)
    except (OSError, subprocess.SubprocessError) as error:
        image = None
        write_json(out / "filesystem-error.json", {"reason": str(error)})
    kernels = {}
    for scene, threshold in cases:
        policy = "mlfq-aging-test" if scene == "pressure" else "mlfq-aging"
        try:
            kernels[scene, threshold] = build.make_variant(
                out, (policy, 1, 0), threshold, f"-aging-{threshold}") if image else {"build_error": "filesystem failed"}
        except (OSError, subprocess.SubprocessError, ValueError) as error:
            kernels[scene, threshold] = {"build_error": str(error)}
    machine = {tuple(k["qemu_config"]) for k in kernels.values() if "qemu_config" in k}
    analysis.require(len(machine) <= 1, "QEMU settings differ across variants")

    def execute(item):
        launch, (scene, threshold, repeat) = item
        rid = f"{launch:03}-{scene}-{threshold}-r{repeat}"
        directory = out / "raw" / rid
        directory.mkdir()
        serial = directory / "serial.log"
        config = kernels[scene, threshold]
        row = dict(id=rid, scenario=scene, aging_ms=threshold, repeat=repeat)
        policy, program = (("mlfq-aging-test", "starvation_tests") if scene == "pressure"
                           else ("mlfq-aging", "gateway_burst"))
        metadata = {**plan, **config, "program": program, "policy": policy, "filesystem_sha256": image}
        write_json(directory / "run.json", {**metadata, **row, "status": "running"})
        begin = time.monotonic()
        if "build_error" in config:
            row.update(status="not_run", reason=config["build_error"])
        else:
            try:
                runner.run(build.OS_DIR, serial, policy, program, True, command=config["boot_command"])
                text = serial.read_text(encoding="utf-8", errors="replace")
                target = out / "processed" / rid
                results = (pressure(text, target, threshold) if scene == "pressure"
                           else gateway.analyze(text, "burst", target, policy))
                if threshold == "off":
                    analysis.require(results.get("bg_promotions") == 0, "off variant promoted a background task")
                    analysis.require(all(event.kind != "PROMOTE" for capture in gateway.trace.read_captures(text)
                                         for event in capture.events), "off variant promoted a task")
                row.update(status="success", reason="", **results)
            except (OSError, RuntimeError, ValueError, KeyError) as error:
                row.update(status="failed", reason=str(error))
        row["host_elapsed_seconds"] = time.monotonic() - begin
        write_json(directory / "run.json", {**metadata, **row, "serial_sha256": sha256(serial) if serial.exists() else None})
        return row

    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        rows = list(pool.map(execute, enumerate(schedule, 1)))
    analysis.write_csv(out / "runs.csv", rows)
    analysis.write_csv(out / "summary.csv", list(summarize(rows)))
    count = sum(r["status"] == "success" for r in rows)
    print(f"{count}/{len(rows)} runs validated")
    return int(count != len(rows))


if __name__ == "__main__":
    raise SystemExit(main())
