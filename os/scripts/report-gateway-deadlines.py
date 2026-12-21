#!/usr/bin/env python3
"""Generate paired differences and plots from a verified deadline matrix."""
import argparse
from collections import defaultdict
import csv
from pathlib import Path
from statistics import median

from benchmark_common import load_neighbor, read_json, sha256, write_json
from gateway_policy import TIMER_MODES, require, validate_plan, write_csv

verifier = load_neighbor("verify-gateway-policies")

METRICS = {
    "overrun_mean_us": "Mean budget overrun (µs)",
    "overrun_max_us": "Maximum budget overrun (µs)",
    "dispatch_median_ms": "Median first dispatch (ms)",
    "return_median_ms": "Median result return (ms)",
    "return_p95_ms": "P95 result return (ms)",
    "return_maximum_ms": "Maximum result return (ms)",
    "exit_reap_p95_ms": "P95 exit to reap (ms)",
    "parent_ready_p95_ms": "P95 parent READY during reap wait (ms)",
    "bg_max_wait_ms": "Longest background READY wait (ms)",
    "bg_progress_fixed": "Background records in 300 ms",
    "bg_jain_300ms": "Background progress Jain index",
    "elapsed_ms": "Batch completion (ms)",
    "dispatches": "Dispatches in trace",
    "timer_interrupts": "Supervisor timer interrupts",
    "timer_programs": "SBI timer writes",
}


def summarize(root):
    plan = read_json(root/"plan.json")
    validate_plan(plan)
    require(plan.get("timer_modes") == list(TIMER_MODES), "expected a deadline comparison")
    verifier.verify(root, False)
    with (root/"processed/runs.csv").open(newline="", encoding="utf-8") as stream:
        rows = list(csv.DictReader(stream))
    cells = defaultdict(dict)
    for row in rows:
        pair = (row["scene"], row["policy"], int(row["repeat"]))
        cells[pair][row["timer_mode"]] = row

    pairs, groups = [], defaultdict(list)
    for (scene, policy, repeat), arms in sorted(cells.items()):
        require(set(arms) == set(TIMER_MODES), "incomplete timer pair")
        p, d = (arms[mode] for mode in TIMER_MODES)
        for metric in METRICS:
            a, b = float(p[metric]), float(d[metric])
            row = dict(scene=scene, policy=policy, repeat=repeat, metric=metric, periodic=a,
                       deadline=b, delta=b-a, periodic_id=p["id"], deadline_id=d["id"])
            pairs.append(row)
            groups[(scene, policy, metric)].append(row)

    summary = [
        dict(scene=scene, policy=policy, metric=metric, n=len(group),
             periodic=median(r["periodic"] for r in group),
             deadline=median(r["deadline"] for r in group),
             paired_delta=median(r["delta"] for r in group),
             min_delta=min(r["delta"] for r in group), max_delta=max(r["delta"] for r in group))
        for (scene, policy, metric), group in sorted(groups.items())
    ]
    return plan, pairs, summary


def report(root):
    import matplotlib
    matplotlib.use("Agg")
    from matplotlib import pyplot as plt

    plan, pairs, summary = summarize(root)
    out = root/"deadline-report"
    out.mkdir(exist_ok=True)
    write_csv(out/"paired-runs.csv", pairs)
    write_csv(out/"summary.csv", summary)
    index = {"processed/runs.csv": sha256(root/"processed/runs.csv")}
    plt.rcParams.update({"svg.hashsalt": "kernelproject-013"})
    figures = {
        "overrun-and-interrupts": ["overrun_mean_us", "overrun_max_us", "timer_interrupts", "timer_programs"],
        "foreground-tail": ["return_median_ms", "return_p95_ms", "return_maximum_ms", "parent_ready_p95_ms"],
        "background-and-batch": ["bg_max_wait_ms", "bg_progress_fixed", "bg_jain_300ms", "elapsed_ms"],
    }
    for name, metrics in figures.items():
        fig, panels = plt.subplots(2, 2, figsize=(11, 7.5), layout="constrained")
        for ax, metric in zip(panels.flat, metrics):
            cells = [r for r in summary if r["metric"] == metric]
            positions = range(len(cells))
            ax.bar([i-.19 for i in positions], [r["periodic"] for r in cells], width=.38,
                   color="#355875", label="Periodic")
            ax.bar([i+.19 for i in positions], [r["deadline"] for r in cells], width=.38,
                   color="#087D72", label="Deadline")
            ax.set_title(METRICS[metric])
            ax.set_xticks(list(positions), [r["scene"].capitalize() + "\n"
                          + r["policy"].removeprefix("mlfq-") for r in cells])
            ax.grid(axis="y", alpha=.25)
            ax.set_axisbelow(True)
        panels.flat[0].legend(loc="upper right")
        fig.suptitle(f"KernelProject v{plan['version']} · {plan['repeats']} boots per cell · median across boots")
        for ext in ("png", "svg"):
            path = out/f"{name}.{ext}"
            fig.savefig(path, dpi=170, metadata={"Date": None} if ext == "svg" else {})
            index[path.relative_to(root).as_posix()] = sha256(path)
        plt.close(fig)
    for name in ("paired-runs.csv", "summary.csv"):
        path = out/name
        index[path.relative_to(root).as_posix()] = sha256(path)
    write_json(out/"manifest.json", index)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("experiment", type=Path)
    args = parser.parse_args()
    report(args.experiment)
