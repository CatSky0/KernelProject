#!/usr/bin/env python3
"""Run alternating Q1 child-wakeup A/B boots and analyze their original traces."""
import argparse
import csv
from pathlib import Path
import shlex
from statistics import median
import subprocess
import sys
import time

from benchmark_common import load_neighbor, sha256, source_hash, write_json

runner = load_neighbor("run-baseline")
build = load_neighbor("run-benchmarks")
gateway = load_neighbor("gateway-analysis")
stage1 = load_neighbor("analyze-query-return")
history = load_neighbor("analyze-q0-wake-history")
require = stage1.require
METRICS = ("issue_to_return", "issue_to_dispatch", "exit_to_reap", "coordinator_ready")
SCOPES = ("all", "first_burst", "round_2", "round_3", "round_4")
FIRST_WAVE_WAIT = "first_wave_chain_q1_wait_ms"


def wakeups(events, coordinator, hz, enabled, q0_demotion=False):
    """Audit each observed wake until its next dispatch and any Q1 decision."""
    pending = {}
    rows = []
    visible_q1 = set()
    for event in events:
        task, kind = event.task, event.kind
        if kind == "READY" and event.level == 1:
            visible_q1.add(task)
        if kind in ("DISPATCH", "PROMOTE"):
            visible_q1.discard(task)
        if kind == "WAKEUP":
            require(task not in pending, "task woke twice without dispatch")
            pending[task] = dict(task=task, role="coordinator" if task == coordinator else "other",
                                 child_task=event.arg0, wake_seq=event.seq, wake_ticks=event.time,
                                 decision="none", grant_budget="", settlement="", settlement_budget="",
                                 other_visible_q1_at_settlement="", demote_seq="")
        elif kind == "DEMOTE" and task in pending and event.arg0 == 0 and event.level == 1:
            pending[task]["demote_seq"] = event.seq
        elif kind == "WAIT_WAKE":
            require(enabled and task in pending, "WAIT_WAKE without a recorded child wake")
            row = pending[task]
            if event.arg0 in (1, 2):
                boundary = row["wake_seq"]
                if q0_demotion:
                    require(row["demote_seq"] == boundary + 1, "eligibility requires Q0-to-Q1 wake demotion")
                    boundary = row["demote_seq"]
                require(row["decision"] == "none" and event.seq == boundary + 1
                        and event.time == row["wake_ticks"], "eligibility does not follow the expected wake transition")
                row.update(decision="granted" if event.arg0 == 1 else "fairness_skip",
                           grant_budget=event.arg1)
            else:
                require(row["decision"] == "granted" and not row["settlement"]
                        and row["grant_budget"] == event.arg1, "invalid settlement or changed saved budget")
                row.update(settlement="consumed" if event.arg0 == 3 else "cancelled",
                           settlement_budget=event.arg1, settlement_seq=event.seq,
                           other_visible_q1_at_settlement=",".join(map(str, sorted(visible_q1 - {task}))))
        elif kind == "DISPATCH" and task in pending:
            row = pending.pop(task)
            require((row["decision"] == "granted") == bool(row["settlement"]), "unsettled eligibility at dispatch")
            if row["settlement"] == "consumed":
                require(event.level == 1 and row["settlement_seq"] + 1 == event.seq,
                        "consumption was not immediately followed by Q1 dispatch")
            row.update(dispatch_seq=event.seq, dispatch_ticks=event.time, dispatch_level=event.level,
                       wake_to_dispatch_ms=(event.time - row["wake_ticks"]) * 1000 / hz)
            rows.append(row)
    require(not pending, "one or more wakeups have no following dispatch")
    return sorted(rows, key=lambda r: r["wake_seq"])


def csv_output(path, rows):
    columns = list(dict.fromkeys(key for row in rows for key in row))
    with path.open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=columns)
        writer.writeheader()
        writer.writerows(rows)


def make_variant(out, mode, q0_demotion=False):
    switch = int(mode == "B")
    options = ["SCHED=mlfq-aging", "AGING_MS=200", "TRACE=1", "BENCH=0", "ICOUNT=1", "SNAPSHOT=1",
               f"WAIT_WAKE_PRIORITY={0 if q0_demotion else switch}",
               f"WAIT_WAKE_Q0_DEMOTION={switch if q0_demotion else 0}"]
    suffix = ("-wait-wake-q0" if q0_demotion else "-wait-wake") if switch else ""
    if q0_demotion:
        options.append("TARGET_SUFFIX=-q0-ab")
        suffix += "-q0-ab"
    command = ["make", "--no-print-directory", "kernel", *options]
    with (out / "build" / f"{mode}.log").open("wb") as log:
        subprocess.run(command, cwd=build.OS_DIR, check=True, stdout=log, stderr=subprocess.STDOUT)
    rendered = shlex.split(subprocess.check_output(
        ["make", "--no-print-directory", "-n", "boot", *options], cwd=build.OS_DIR, text=True))
    expected = Path("target") / ("mlfq-aging-trace" + suffix) / build.TARGET / "release/os"
    require(Path(rendered[rendered.index("-kernel") + 1]) == expected, f"{mode}: mismatched boot ELF")
    require("-snapshot" in rendered and "-icount" in rendered, "missing isolation or instruction-counting option")
    return dict(build_command=command, boot_command=rendered, qemu_config=build.machine_config(rendered),
                kernel=str(expected), kernel_sha256=sha256(build.OS_DIR / expected))


def replay(serial, directory, manifest, mode, q0_demotion=False):
    payload = serial.read_bytes()
    capture, timeline = stage1.verify_capture(payload, manifest)
    text = payload.decode("utf-8", errors="replace")
    stats = gateway.analyze(text, "burst", directory, "mlfq-aging")
    queries, _, _ = stage1.correlate(capture.events, timeline, capture.metadata["owner"])
    hz = capture.metadata["hz"]
    wake = wakeups(capture.events, queries[0]["coordinator_task"], hz, mode == "B", q0_demotion)
    csv_output(directory / "query-breakdown.csv", queries)
    csv_output(directory / "wakeups.csv", wake)
    coordinator = [r for r in wake if r["role"] == "coordinator"]
    require(bool(coordinator), "missing coordinator wakeups")
    stats.update(known_query_count=len(queries),
                 unknown_query_ticks=sum(q["coordinator_unknown_ticks"] for q in queries),
                 wake_granted=sum(r["decision"] == "granted" for r in wake),
                 wake_consumed=sum(r["settlement"] == "consumed" for r in wake),
                 wake_cancelled=sum(r["settlement"] == "cancelled" for r in wake),
                 wake_fairness_skips=sum(r["decision"] == "fairness_skip" for r in wake),
                 coordinator_wake_consumed=sum(r["settlement"] == "consumed" for r in coordinator),
                 coordinator_wake_to_dispatch_median_ms=median(r["wake_to_dispatch_ms"] for r in coordinator),
                 coordinator_wake_to_dispatch_max_ms=max(r["wake_to_dispatch_ms"] for r in coordinator))
    if q0_demotion:
        chains = history.first_wave(capture.events, queries, hz)
        require(len(chains) <= 1, "multiple first-wave Q0 wake chains")
        write_json(directory / "first-wave-q0.json", {"chains": chains})
        stats["first_wave_q0_hits"] = len(chains)
        stats["first_wave_q0_consumed"] = sum(chain["opportunity_consumed"] for chain in chains)
        stats[FIRST_WAVE_WAIT] = chains[0]["q1_ready_wait_ms"] if chains else None
    for phase, scope in enumerate(SCOPES):
        subset = [r for r in queries if phase == 0 or r["logical_round"] == phase]
        for metric in METRICS:
            times = [r[f"{metric}_ticks"] * 1000 / hz for r in subset]
            stats[f"{scope}_{metric}_median_ms"] = median(times)
            stats[f"{scope}_{metric}_max_ms"] = max(times)
    return stats


def numeric(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def run_counts(rows):
    for mode in ("A", "B"):
        group = [r for r in rows if r["mode"] == mode]
        valid = [r for r in group if r["status"] == "success"]
        yield dict(mode=mode, planned_runs=len(group),
                   boot_success_runs=sum(r.get("boot_success") == 1 for r in group),
                   validated_runs=len(valid),
                   first_wave_chain_hit_runs=sum(r.get("first_wave_q0_hits", 0) > 0 for r in valid),
                   first_wave_priority_triggered_runs=sum(r.get("first_wave_q0_consumed", 0) > 0 for r in valid),
                   priority_triggered_runs=sum(r.get("wake_consumed", 0) > 0 for r in valid),
                   priority_consumption_events=sum(r.get("wake_consumed", 0) for r in valid))


def summarize(out, rows):
    csv_output(out / "runs.csv", rows)
    csv_output(out / "counts.csv", list(run_counts(rows)))
    successful = [r for r in rows if r["status"] == "success"]
    metrics = list(dict.fromkeys(key for r in successful for key, value in r.items()
                                 if key not in {"pair", "position", "boot_success"}
                                 and (numeric(value) or key == FIRST_WAVE_WAIT)))
    if FIRST_WAVE_WAIT not in metrics and any("first_wave_q0_consumed" in r for r in successful):
        metrics.append(FIRST_WAVE_WAIT)
    by_pair = {}
    for r in rows:
        by_pair.setdefault(r["pair"], {})[r["mode"]] = r
    pairs = []
    for i, runs in sorted(by_pair.items()):
        a, b = runs.get("A", {}), runs.get("B", {})
        row = dict(pair=i, order=(a or b)["order"], status="incomplete",
                   A_status=a.get("status"), B_status=b.get("status"))
        row.update(dict.fromkeys(metrics))
        if a.get("status") == b.get("status") == "success":
            row["status"] = "success"
            for key in metrics:
                before, after = a.get(key), b.get(key)
                if numeric(before) and numeric(after):
                    row[key] = after - before
        pairs.append(row)
    csv_output(out / "paired-deltas-B-minus-A.csv", pairs)
    valid = [p for p in pairs if p["status"] == "success"]
    summary = []
    for label, group in (("A", [r for r in successful if r["mode"] == "A"]),
                         ("B", [r for r in successful if r["mode"] == "B"]),
                         ("B-A", valid)):
        for key in metrics:
            values = [r[key] for r in group if numeric(r.get(key))]
            summary.append(dict(group=label, metric=key, n=len(values),
                                median=median(values) if values else None,
                                min=min(values) if values else None,
                                max=max(values) if values else None))
    csv_output(out / "summary.csv", summary or [{"status": "no valid results"}])


def main(q0_demotion=False):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--quick", action="store_true")
    parser.add_argument("--pairs", type=int, default=10)
    args = parser.parse_args()
    pairs = 1 if args.quick else args.pairs
    if pairs < 1 or (args.out.exists() and any(args.out.iterdir())):
        parser.error("use a positive pair count and an empty output directory")
    out = args.out.resolve()
    for directory in ("build", "raw", "processed"):
        (out / directory).mkdir(parents=True)
    plan = dict(baseline="v0.10.0-stage2-kernel-src" if q0_demotion else "4b072ad",
                experiment="q0-demotion-wait-wake" if q0_demotion else "stage2-q1-wait-wake", arguments=sys.argv[1:],
                source_sha256=source_hash(build.ROOT), aging_ms=200, quanta_ticks=[1, 2, 4],
                workload="gateway_burst", observation_window_ms=300, pairs=pairs,
                versions={c: subprocess.check_output([c, "--version"], cwd=build.ROOT, text=True).splitlines()[0]
                          for c in ("rustc", "qemu-system-riscv64")})
    write_json(out / "plan.json", plan)
    configs = {}
    try:
        plan["filesystem_sha256"] = build.file_system(out)
    except (OSError, subprocess.SubprocessError) as error:
        plan["filesystem_error"] = str(error)
    for mode in ("A", "B"):
        try:
            if "filesystem_error" in plan:
                raise ValueError(plan["filesystem_error"])
            configs[mode] = make_variant(out, mode, q0_demotion)
        except (OSError, ValueError, subprocess.SubprocessError) as error:
            configs[mode] = {"build_error": str(error)}
    if all("kernel_sha256" in c for c in configs.values()):
        require(configs["A"]["qemu_config"] == configs["B"]["qemu_config"], "QEMU configurations differ")
        require(configs["A"]["kernel_sha256"] != configs["B"]["kernel_sha256"], "A and B share an ELF")
    write_json(out / "plan.json", plan)
    rows = []
    for pair in range(1, pairs + 1):
        order = "AB" if pair % 2 else "BA"
        for position, mode in enumerate(order, 1):
            run = f"p{pair:02}-{mode}"
            raw = out / "raw" / run
            raw.mkdir()
            serial = raw / "serial.log"
            config = configs[mode]
            record = dict(run=run, pair=pair, mode=mode, position=position, order=order, boot_success=0)
            metadata = {**plan, **config, **record, "wait_wake_priority": int(mode == "B" and not q0_demotion),
                        "wait_wake_q0_demotion": int(mode == "B" and q0_demotion)}
            write_json(raw / "run.json", {**metadata, "status": "running"})
            begin = time.monotonic()
            checksum = None
            if "build_error" in config:
                record.update(status="not_run", reason=config["build_error"])
            else:
                try:
                    kernel = build.OS_DIR / config["kernel"]
                    require(sha256(kernel) == config["kernel_sha256"], "ELF changed before launch")
                    runner.run(build.OS_DIR, serial, "mlfq-aging", "gateway_burst", True, command=config["boot_command"])
                    record["boot_success"] = 1
                    require(sha256(kernel) == config["kernel_sha256"], "ELF changed during boot")
                    checksum = sha256(serial)
                    stats = replay(serial, out / "processed" / run, {"serial_sha256": checksum}, mode, q0_demotion)
                    record.update(status="success", reason="", **stats)
                except (OSError, ValueError, KeyError, RuntimeError) as error:
                    record.update(status="failed", reason=str(error))
            record["host_elapsed_seconds"] = time.monotonic() - begin
            checksum = checksum or (sha256(serial) if serial.exists() else None)
            write_json(raw / "run.json", {**metadata, **record, "serial_sha256": checksum})
            rows.append(record)
            if position == 2:
                summarize(out, rows)
            else:
                csv_output(out / "runs.csv", rows)
    passed = sum(r["status"] == "success" for r in rows)
    field = "first_wave_q0_consumed" if q0_demotion else "coordinator_wake_consumed"
    activations = sum(r.get(field, 0) for r in rows if r["mode"] == "B")
    for count in run_counts(rows):
        print(f"{count['mode']}: {count['boot_success_runs']}/{count['planned_runs']} booted; "
              f"{count['validated_runs']} validated; {count['first_wave_chain_hit_runs']} first-wave hits; "
              f"{count['priority_triggered_runs']} priority-triggered runs; "
              f"{count['first_wave_priority_triggered_runs']} first-wave priority-triggered runs")
    return int(passed != len(rows) or activations == 0)


if __name__ == "__main__":
    raise SystemExit(main())
