#!/usr/bin/env python3
"""Reanalyze a saved Q0 A/B trial directory without building or booting a guest."""

import argparse
import csv
import json
from pathlib import Path

from benchmark_common import load_neighbor, sha256

tool = load_neighbor("compare-wait-wake")
require = tool.require


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream))


def compare_existing_table(old, new, key, added_keys=()):
    previous, replayed = read_csv(old), read_csv(new)
    indexed = {tuple(row[k] for k in key): row for row in replayed}
    identities = {tuple(row[k] for k in key) for row in previous}
    require(len(previous) == len(identities) and len(replayed) == len(indexed)
            and identities <= indexed.keys() and indexed.keys() - identities == set(added_keys),
            f"{old.name}: unexpected rows in replay")
    cells = 0
    for row in previous:
        identity = tuple(row[k] for k in key)
        current = indexed.get(identity, {})
        for field, value in row.items():
            require(current.get(field) == value, f"{old.name}: {identity} {field} changed")
            cells += 1
    return cells


def compare_processed(old, new):
    previous = sorted(path.relative_to(old) for path in old.rglob("*") if path.is_file())
    current = sorted(path.relative_to(new) for path in new.rglob("*") if path.is_file())
    require(previous == current, f"{old.name}: processed file list changed")
    for path in previous:
        require((old / path).read_text(encoding="utf-8") == (new / path).read_text(encoding="utf-8"),
                f"{old.name}: {path} changed")
    return len(previous)


def replay_trial(saved, out):
    saved, out = saved.resolve(), out.resolve()
    require(not out.is_relative_to(saved) and not saved.is_relative_to(out),
            "output and original evidence directories must be separate")
    require(not out.exists() or not any(out.iterdir()), "choose an empty output directory")
    plan_path = saved / "plan.json"
    plan_sha = sha256(plan_path)
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    require(plan["experiment"] == "q0-demotion-wait-wake", "not a saved Q0 A/B experiment")
    previous = read_csv(saved / "runs.csv")
    require(len(previous) == plan["pairs"] * 2
            and len({row["run"] for row in previous}) == len(previous), "unexpected saved run count")
    (out / "processed").mkdir(parents=True)
    records = []
    compared_files = 0
    for old in previous:
        run = old["run"]
        raw = saved / "raw" / run
        meta = json.loads((raw / "run.json").read_text(encoding="utf-8"))
        require(all(str(meta[key]) == old[key] for key in ("run", "pair", "mode", "position", "order", "status"))
                and meta["source_sha256"] == plan["source_sha256"] and meta["wait_wake_priority"] == 0
                and meta["wait_wake_q0_demotion"] == int(old["mode"] == "B"), f"{run}: inconsistent run metadata")
        require(meta["status"] == "success", f"{run}: saved data did not complete its original validation")
        processed = out / "processed" / run
        scores = tool.replay(raw / "serial.log", processed, meta, meta["mode"], q0_demotion=True)
        compared_files += compare_processed(saved / "processed" / run, processed)
        records.append({**{key: meta[key] for key in ("run", "pair", "mode", "position", "order", "status", "reason")},
                        "boot_success": 1, **scores, "host_elapsed_seconds": meta["host_elapsed_seconds"]})
    tool.summarize(out, records)
    cells = compare_existing_table(saved / "runs.csv", out / "runs.csv", ("run",))
    name = "paired-deltas-B-minus-A.csv"
    cells += compare_existing_table(saved / name, out / name, ("pair",))
    cells += compare_existing_table(saved / "summary.csv", out / "summary.csv", ("group", "metric"),
                                   [(group, "first_wave_q0_hits") for group in ("A", "B", "B-A")])
    require(sha256(plan_path) == plan_sha, "original plan changed during replay")
    receipt = dict(mode="offline-serial-replay", measured_source_sha256=plan["source_sha256"],
                   original_plan_sha256=plan_sha, reanalyzed_runs=len(records),
                   unchanged_existing_table_cells=cells, unchanged_processed_files=compared_files,
                   counts=list(tool.run_counts(records)),
                   boot_success_basis="the saved successful guest and trace result; no new boot")
    (out / "replay-verification.json").write_text(json.dumps(receipt, indent=2) + "\n",
                                                  encoding="utf-8", newline="\n")
    print(f"{saved.name}: replayed {len(records)} saved boots; {cells} original table cells and "
          f"{compared_files} processed files matched")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("saved_trial", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    try:
        replay_trial(args.saved_trial, args.out)
    except (OSError, ValueError, KeyError) as error:
        parser.exit(1, f"Replay failed: {error}\n")
