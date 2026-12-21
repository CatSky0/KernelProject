#!/usr/bin/env python3
"""Recompute a gateway matrix from plan.json, raw/*/run.json and raw/*/serial.log."""
import argparse
from collections import defaultdict
from pathlib import Path
import statistics
import sys

from benchmark_common import read_json, write_json, sha256
from gateway_policy import (POLICIES, SCENES, measure, require, serial, validate_metadata,
                            validate_plan, write_csv)


def summarize(rows, keys):
    buckets = defaultdict(list)
    for row in rows:
        buckets[tuple(row[k] for k in keys)].append(row)
    out = []
    for label, boots in sorted(buckets.items()):
        counts = dict(zip(keys, label))
        counts["boots"] = len(boots)
        if "time_signature" in boots[0]:
            for k in ("time_signature", "dispatch_signature"):
                counts["unique_"+k] = len({b[k] for b in boots})
            counts["unique_return_medians"] = len({b["return_median_ms"] for b in boots})
        out.append(counts)
    stats = []
    for label, boots in sorted(buckets.items()):
        for name in sorted(set().union(*(b.keys() for b in boots))):
            if name in (*keys, "repeat", "hz", "window_start_ticks", "window_end_ticks",
                        "batch_start_ticks", "batch_end_ticks", "first_issue_ticks"):
                continue
            vals = [b[name] for b in boots if isinstance(b.get(name), (int, float))]
            if vals:
                stats.append(dict(zip(keys, label), metric=name, n=len(vals),
                                  median=statistics.median(vals), mean=statistics.mean(vals),
                                  minimum=min(vals), maximum=max(vals),
                                  sd=statistics.stdev(vals) if len(vals) > 1 else None,
                                  unique=len(set(vals))))
    return out, stats


def analyze(root):
    plan = read_json(root/"plan.json")
    validate_plan(plan)
    processed = root/"processed"
    processed.mkdir(exist_ok=True)
    tables = defaultdict(list)
    runs, failures = [], []
    for item in plan["runs"]:
        rid = item["id"]
        folder = root/"raw"/rid
        log = folder/"serial.log"
        row = dict(**item, log=log.relative_to(root).as_posix(), status="failed", reason="")
        try:
            meta = read_json(folder/"run.json")
            require(meta.get("status") == "completed", meta.get("reason") or "unfinished or missing run")
            validate_metadata(plan, item, meta)
            text = serial(log.read_bytes(), meta, plan["observe"], plan["version"])
            require(plan["opensbi"] in text.splitlines(), "firmware mismatch")
            result, details = measure(text, item["scene"], item["policy"],
                                      processed/"runs"/rid, plan["observe"], item.get("timer_mode"))
            for tab, values in details.items():
                tables[tab].extend({**item, **value} for value in values)
            row.update(**result, serial_sha256=meta["serial_sha256"], status="success")
        except (ValueError, OSError, LookupError, TypeError, AttributeError, ArithmeticError) as error:
            row["reason"] = f"{type(error).__name__}: {error}"
            failures.append(row)
        runs.append(row)
    good = [r for r in runs if r["status"] == "success"]
    dims = ("scene", "policy", "timer_mode") if "timer_modes" in plan else ("scene", "policy")
    counts, stats = summarize(good, dims)
    _, by_round = summarize(tables["rounds"], (*dims, "logical_round"))
    write_csv(processed/"runs.csv", runs)
    write_csv(processed/"failures.csv", failures, ("id", "status", "reason"))
    write_csv(processed/"summary.csv", stats, ("scene", "policy", "metric", "n"))
    write_csv(processed/"round-summary.csv", by_round, ("scene", "policy", "logical_round", "metric"))
    for key in ("tasks", "queries", "intervals", "coordinator", "rounds", "queues"):
        write_csv(processed/(key+".csv"), tables[key], ("id", "scene", "policy", "repeat"))
    for item in plan["runs"][:len(plan["runs"])//plan["repeats"]]:
        identity = {k: item[k] for k in dims}
        if not any(all(r[k] == v for k, v in identity.items()) for r in counts):
            counts.append(dict(**identity, boots=0))
    for c in counts:
        c.update(planned=plan["repeats"], failed=plan["repeats"]-c["boots"])
    write_csv(processed/"counts.csv", counts)
    totals = dict(planned=len(runs), success=len(good), failed=len(failures), valid=len(good))
    report = dict(phase=plan["phase"], plan_sha256=sha256(root/"plan.json"),
                  **totals, groups=counts, failures=failures, metrics=stats, rounds=by_round)
    write_json(processed/"summary.json", report)
    print(plan["phase"], totals)
    return report


def historical(root, dest):
    """Individual original v0.11 gateway logs have no v0.12 build provenance."""
    dest.mkdir(parents=True, exist_ok=False)
    rows = []
    for policy in POLICIES:
        for scene in SCENES:
            name = f"{policy}-{scene}"
            path = root/name/"serial.log"
            meta = dict(policy=policy, program="gateway_"+scene, serial_sha256=sha256(path))
            text = serial(path.read_bytes(), meta, False, "0.11.0")
            result, _ = measure(text, scene, policy, dest/name, False)
            rows.append(dict(**meta, scene=scene, **result))
    write_csv(dest/"historical-only.csv", rows)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("experiment", type=Path)
    parser.add_argument("--legacy-out", type=Path, help="read v0.11 validation/ into a NEW directory")
    args = parser.parse_args()
    try:
        if args.legacy_out:
            historical(args.experiment, args.legacy_out)
        else:
            sys.exit(int(analyze(args.experiment)["failed"] > 0))
    except (ValueError, OSError, LookupError, TypeError) as error:
        parser.error(str(error))
