#!/usr/bin/env python3
"""Build once and launch a fresh QEMU with a private disk overlay for each gateway run."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import subprocess
import sys
import time

from benchmark_common import load_neighbor, read_json, sha256, source_hash, write_json
from gateway_policy import (IMAGE, POLICIES, RUNTIME, SCENES, TIMER_MODES, VERSION, WORK,
                            build_key, commands, require, schedule, validate_plan)

runner = load_neighbor("run-baseline")
tools = load_neighbor("run-benchmarks")
analyzer = load_neighbor("analyze-gateway-policies")
ROOT, OS = tools.ROOT, tools.OS_DIR


def environment():
    def version(cmd):
        return subprocess.check_output(cmd, cwd=ROOT, text=True).splitlines()[0]
    return dict(rustc=version(["rustc","--version"]), cargo=version(["cargo","--version"]),
                toolchain=version(["rustup","show","active-toolchain"]).split()[0],
                qemu=version(["qemu-system-riscv64","--version"]),
                qemu_sha256=sha256(Path(shutil.which("qemu-system-riscv64"))),
                python=platform.python_version(), host=platform.platform(), isa=platform.machine(),
                make=version(["make","--version"]), clock="icount shift=3,align=off,sleep=off",
                memory_mib=128, harts=1, tick_hz=100, aging_ms=200, quanta=[1,2,4],
                wait_wake_priority=0, wait_wake_q0_demotion=0,
                workload_sha256=sha256(ROOT/"user/src/gateway.rs"))


def build_matrix(out, policies, observe, timer_modes=None):
    (out/"build").mkdir()
    image = tools.file_system(out)
    builds = {}
    for p, timer in ((p, t) for p in policies for t in (timer_modes or [None])):
        cmd, expected = commands(p, observe, timer)
        key = build_key(p, timer)
        with (out/"build"/(key+".log")).open("wb") as log:
            subprocess.run(cmd, cwd=OS, stdout=log, stderr=subprocess.STDOUT, check=True)
        actual = shlex.split(subprocess.check_output(
            ["make", "--no-print-directory", "-n", "boot", *cmd[3:]], cwd=OS, text=True))
        require(expected == actual, f"unexpected QEMU arguments: {actual}")
        elf = OS / actual[actual.index("-kernel")+1]
        builds[key] = dict(build_command=cmd, boot_command=actual, kernel_sha256=sha256(elf))
    require(len({b["kernel_sha256"] for b in builds.values()}) == len(builds),
            "different policies produced the same kernel")
    return image, builds


def boot(out, plan, item, timeout):
    folder = out/"raw"/item["id"]
    log = folder/"serial.log"
    build = plan["builds"][build_key(item["policy"], item.get("timer_mode"))]
    meta = {**item, **build, **{key: plan[key] for key in (
        "source_sha256", "environment", "phase", "filesystem_sha256")}}
    meta.update(status="running", started_utc=datetime.now(timezone.utc).isoformat())
    write_json(folder/"run.json", meta)
    start = time.monotonic()
    firmware = None
    try:
        cmd = build["boot_command"]
        require(sha256(OS/cmd[cmd.index("-kernel")+1]) == build["kernel_sha256"], "ELF changed")
        require(sha256(OS/IMAGE) == meta["filesystem_sha256"], "base disk changed")
        runner.run(OS, log, item["policy"], item["program"], True, command=cmd, timeout=timeout)
        require(sha256(OS/IMAGE) == meta["filesystem_sha256"], "base disk changed after boot")
        lines = re.findall(rb"^OpenSBI v[^\r\n]+", log.read_bytes(), re.MULTILINE)
        require(len(lines) == 1, "missing or repeated firmware banner")
        firmware = lines[0].decode()
        meta.update(status="completed", reason="", opensbi=firmware)
    except (ValueError, OSError, RuntimeError, subprocess.SubprocessError) as error:
        meta.update(status="failed", reason=str(error))
    meta["serial_sha256"] = sha256(log) if log.is_file() else None
    meta["host_seconds"] = time.monotonic() - start
    write_json(folder/"run.json", meta)
    return firmware


def collect(out, common, phase, count, args, pilot=None):
    out.mkdir(parents=True, exist_ok=True)
    rows = schedule(args.policy, args.scenario, count, args.seed, common.get("timer_modes"))
    plan = dict(**common, phase=phase, repeats=count, runs=rows, pilot=pilot)
    validate_plan(plan)
    write_json(out/"plan.json", plan)
    for item in rows:
        folder = out/"raw"/item["id"]
        folder.mkdir(parents=True)
        write_json(folder/"run.json", dict(**item, status="not_run", reason="not started"))
    with ThreadPoolExecutor(max_workers=args.jobs) as pool:
        firmware = list(pool.map(lambda r: boot(out, plan, r, args.timeout), rows))
    plan["opensbi"] = next((v for v in firmware if v), None)
    write_json(out/"plan.json", plan)
    report = analyzer.analyze(out)
    require(report["valid"] == report["planned"] == len(rows),
            f"invalid runs retained in {out}/processed/failures.csv")
    return plan


def run(args):
    out = args.out.resolve()
    require(not out.exists() or not any(out.iterdir()), "choose a new, empty output directory")
    out.mkdir(parents=True, exist_ok=True)
    require(not out.is_relative_to(OS) and not out.is_relative_to(ROOT/"user"),
            "keep logs outside source subprojects")
    for key in ("MAKEFLAGS", "MFLAGS", "GATEWAY_STATS", "WAIT_WAKE_PRIORITY", "WAIT_WAKE_Q0_DEMOTION",
                "DEADLINE_PREEMPT", "DEADLINE_METRICS", "SLEEP_TEST_ALIGN",
                "TARGET_SUFFIX", "INIT", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET"):
        os.environ.pop(key, None)
    snapshot = source_hash(ROOT)
    env = environment()
    write_json(out/"environment.json", env)
    timer_modes = list(TIMER_MODES) if args.deadline_compare else None
    image, builds = build_matrix(out, args.policy, not args.control, timer_modes)
    common = dict(version=VERSION, source_sha256=snapshot, environment=env, filesystem_sha256=image,
                  builds=builds, observe=not args.control, workload=WORK, policies=args.policy,
                  scenes=args.scenario, jobs=args.jobs, seed=args.seed,
                  fs_command=["make","--no-print-directory","fs-img"])
    if timer_modes is not None:
        common["timer_modes"] = timer_modes
    if args.quick or args.control:
        collect(out, common, "control" if args.control else "quick", 1, args)
    else:
        pilot = args.pilot or out/"pilot"
        if not args.pilot:
            trial = collect(pilot, common, "quick", 1, args)
        else:
            trial = read_json(pilot/"plan.json")
            require(trial["phase"] == "quick" and all(trial[k] == v for k,v in common.items()),
                    "pilot inputs, kernel, tools, disk or settings differ")
            # Re-validate copied RAW bytes without writing to the original pilot.
            import tempfile
            with tempfile.TemporaryDirectory() as tmp:
                temp = Path(tmp)
                shutil.copy2(pilot/"plan.json", temp/"plan.json")
                shutil.copytree(pilot/"raw", temp/"raw")
                require(analyzer.analyze(temp)["failed"] == 0, "pilot failed validation")
        proof = dict(plan_sha256=sha256(pilot/"plan.json"), validated=len(trial["runs"]),
                     opensbi=trial["opensbi"])
        write_json(out/"pilot-accepted.json", proof)
        plan = collect(out, common, "formal", args.runs, args, proof)
        require(plan["opensbi"] == proof["opensbi"], "pilot firmware mismatch")
    require(source_hash(ROOT) == snapshot, "source changed during collection")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--out", type=Path, required=True)
    group = ap.add_mutually_exclusive_group()
    group.add_argument("--quick", action="store_true", help="one pilot block")
    group.add_argument("--control", action="store_true", help="one uninstrumented KTRACE block")
    group.add_argument("--runs", type=int, default=10, help="formal blocks after a validated pilot")
    ap.add_argument("--pilot", type=Path, help="existing identical quick directory, revalidated read-only")
    ap.add_argument("--deadline-compare", action="store_true",
                    help="pair periodic and deadline timing using the two runtime policies")
    ap.add_argument("--policy", choices=POLICIES, nargs="+")
    ap.add_argument("--scenario", choices=SCENES, nargs="+", default=list(SCENES))
    ap.add_argument("--seed", type=int, default=202612)
    ap.add_argument("--jobs", type=int, default=1)
    ap.add_argument("--timeout", type=int, default=60)
    args = ap.parse_args()
    if args.policy is None:
        args.policy = list(RUNTIME if args.deadline_compare else POLICIES)
    if args.deadline_compare and (args.control or not set(args.policy) <= set(RUNTIME)):
        ap.error("deadline comparison requires runtime/aging and observations")
    if args.out.exists() and (not args.out.is_dir() or any(args.out.iterdir())):
        ap.error("choose a new, empty output directory")
    if min(args.jobs,args.runs,args.timeout)<1 or args.pilot and (args.quick or args.control):
        ap.error("need positive jobs/runs/timeout; --pilot applies only to formal runs")
    if any(len(x) != len(set(x)) for x in (args.policy, args.scenario)):
        ap.error("no duplicate configurations")
    try:
        run(args)
    except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as error:
        if (args.out/"build").is_dir() and not (args.out/"plan.json").exists() and not (args.out/"error.txt").exists():
            (args.out/"error.txt").write_text(str(error), encoding="utf-8")
        sys.exit(str(error))
