#!/usr/bin/env python3
"""Verify first-wave Q0 child-wakeup chains from the original stage-two ZIP."""
import argparse
import csv
import json
from pathlib import Path
from statistics import median
from zipfile import ZipFile

from benchmark_common import load_neighbor, sha256

stage1 = load_neighbor("analyze-query-return")
require = stage1.require


def first_wave(events, queries, hz):
    wave = [q for q in queries if q["logical_round"] == 1]
    require(len(wave) == 12, "invalid first wave")
    parent = wave[0]["coordinator_task"]
    before_return = [e for e in events if e.seq < min(q["return_seq"] for q in wave)]
    matches = []
    for index, wake in enumerate(before_return):
        if wake.task != parent or wake.kind != "WAKEUP" or wake.level != 0:
            continue
        after = [e for e in before_return[index + 1:] if e.task == parent]
        state_changes = [e for e in after if e.kind != "WAIT_WAKE"]
        if len(state_changes) < 3:
            continue
        demote, ready, dispatch = state_changes[:3]
        if [(e.kind, e.level) for e in (demote, ready, dispatch)] != [
            ("DEMOTE", 1), ("READY", 1), ("DISPATCH", 1)
        ] or demote.arg0 != 0:
            continue
        block = next((e for e in reversed(before_return[:index]) if e.task == parent
                      and e.kind in ("BLOCK", "WAKEUP", "DISPATCH")), None)
        child_exit = next((e for e in reversed(before_return[:index])
                           if e.task == wake.arg0 and e.kind == "EXIT"), None)
        require(block is not None and block.kind == "BLOCK" and block.level == 0 and block.arg0 in (-1, wake.arg1)
                and child_exit is not None and block.seq < child_exit.seq < wake.seq,
                "found Q0 wake without matching wait and child exit")
        decisions = [e for e in after if e.seq < dispatch.seq and e.kind == "WAIT_WAKE"]
        seqs = (block, child_exit, wake, demote, ready, dispatch)
        names = ("block", "child_exit", "wake", "demote", "ready", "dispatch")
        overlaps = [max(0, min(dispatch.time, q["reap_ticks"]) - max(ready.time, q["exit_ticks"])) for q in wave]
        scale = 1000 / hz
        matches.append(dict(coordinator=parent, child_task=wake.arg0, wait_target=block.arg0,
                            **{f"{name}_seq": e.seq for name, e in zip(names, seqs)},
                            **{f"{name}_ticks": e.time for name, e in zip(names, seqs)},
                            first_return_seq=min(q["return_seq"] for q in wave),
                            block_to_wake_ms=(wake.time-block.time)*scale,
                            wake_to_dispatch_ms=(dispatch.time-wake.time)*scale,
                            q1_ready_wait_ms=(dispatch.time-ready.time)*scale,
                            exit_to_reap_median_ms=median(q["exit_to_reap_ticks"] for q in wave)*scale,
                            q1_overlap_median_ms=median(overlaps)*scale,
                            q1_overlap_max_ms=max(overlaps)*scale,
                            q1_overlap_queries=sum(o > 0 for o in overlaps),
                            opportunity_consumed=sum(e.arg0 == 3 for e in decisions),
                            decision_codes=",".join(str(e.arg0) for e in decisions)))
    return matches


def audit(path):
    with ZipFile(path) as archive:
        plan = json.loads(archive.read("formal/plan.json"))
        require(plan["experiment"] == "stage2-q1-wait-wake" and plan["aging_ms"] == 200,
                "expected original stage-two benchmark package")
        runs = list(csv.DictReader(archive.read("formal/runs.csv").decode().splitlines()))
        require(len(runs) == 20 and {(r["mode"], int(r["pair"])) for r in runs}
                == {(m, i) for m in "AB" for i in range(1, 11)}, "expected all ten formal pairs")
        for run in runs:
            prefix = f"formal/raw/{run['run']}/"
            meta = json.loads(archive.read(prefix + "run.json"))
            require(meta["status"] == run["status"] == "success" and meta["run"] == run["run"]
                    and meta["source_sha256"] == plan["source_sha256"], "unexpected run metadata")
            capture, timeline = stage1.verify_capture(archive.read(prefix + "serial.log"), meta)
            queries, _, _ = stage1.correlate(capture.events, timeline, capture.metadata["owner"])
            hz = capture.metadata["hz"]
            chains = first_wave(capture.events, queries, hz)
            require(len(chains) <= 1, f"{run['run']}: more than one candidate chain")
            yield dict(run=run["run"], pair=run["pair"], mode=run["mode"], hz=hz, found=len(chains),
                       serial_sha256=meta["serial_sha256"], **(chains[0] if chains else {}))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage2_results_zip", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    rows = list(audit(args.stage2_results_zip))
    cols = list(dict.fromkeys(key for row in rows for key in row))
    with args.out.open("x", encoding="utf-8", newline="") as file:
        writer = csv.DictWriter(file, fieldnames=cols)
        writer.writeheader()
        writer.writerows(rows)
    print(f"ZIP SHA-256 {sha256(args.stage2_results_zip)}")
    print(f"{sum(row['found'] for row in rows)}/{len(rows)} first-wave chains matched")
