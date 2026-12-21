#!/usr/bin/env python3
"""Render the validated experiment outputs as PNG and SVG."""

import argparse
import csv
from pathlib import Path
import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Patch
from matplotlib.ticker import MaxNLocator

from benchmark_common import MODES, POLICIES, read_json

COLORS = dict(zip(POLICIES, ("#0072B2", "#E69F00", "#009E73", "#CC79A7")))
NAMES = dict(zip(POLICIES, ("RR", "MLFQ", "Runtime MLFQ", "Aging MLFQ")))
plt.rcParams.update({"font.family": "DejaVu Sans", "font.size": 10, "axes.spines.top": False,
                     "axes.spines.right": False, "svg.fonttype": "none", "savefig.facecolor": "white"})


def records(path):
    with path.open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream))


def save(fig, out, name):
    out.mkdir(exist_ok=True)
    fig.savefig(out / f"{name}.png", dpi=170, bbox_inches="tight")
    fig.savefig(out / f"{name}.svg", bbox_inches="tight")
    plt.close(fig)


def axes_grid(axis):
    axis.grid(axis="y", color="#dce3e9", linewidth=0.75)
    axis.set_axisbelow(True)


def draw_boxes(axis, datasets, ylabel):
    labels = []
    missing = []
    for pos, (label, color, values) in enumerate(datasets, 1):
        labels.append(f"{label}\nn={len(values)}")
        if values:
            box = axis.boxplot(values, positions=[pos], widths=0.55, patch_artist=True,
                               showfliers=False, manage_ticks=False,
                               medianprops={"color": "#172332", "linewidth": 1.5})
            box["boxes"][0].set(facecolor=color, alpha=0.35, edgecolor=color)
            offsets = [((i % 5) - 2) * 0.038 for i in range(len(values))]
            axis.scatter([pos + delta for delta in offsets], values, color=color, s=19, alpha=0.76, zorder=4)
        else:
            missing.append(pos)
    axis.set_xticks(range(1, len(labels) + 1), labels)
    axis.set_xlim(0.5, len(labels) + 0.5)
    for pos in missing:
        axis.text(pos, 0.06, "unavailable", transform=axis.get_xaxis_transform(),
                  ha="center", fontsize=8, color="#64748b")
    axis.set_ylabel(ylabel)
    axes_grid(axis)


def by_policy(runs, scenario, metric, mode="trace-on", policies=POLICIES):
    return [(NAMES[policy], COLORS[policy],
             [row[metric] for row in runs if row["scene"] == scenario and row["policy"] == policy
              and row["mode"] == mode and row.get(metric) is not None])
            for policy in policies]


def title(fig, main, details):
    fig.get_layout_engine().set(h_pad=0.12, hspace=0.18)
    fig.suptitle(main + "\n" + details, fontsize=13, fontweight="semibold")


def traces(root, out, runs, settings):
    selected = [next((r for r in runs if r["scene"] == "mixed" and r["policy"] == policy
                      and r["mode"] == "trace-on"), None) for policy in POLICIES]
    spans = records(root / "processed" / "intervals.csv")
    grouped = {row["id"]: [span for span in spans if span["run"] == row["id"] and span["kind"] == "RUN"]
               for row in selected if row}
    detail = f"Mixed, {settings['count']} workers, {settings['steps']:,} / {settings['steps']*4:,} iterations; one validated boot per policy"
    for priority in (False, True):
        fig, panels = plt.subplots(4, 1, figsize=(10, 9), layout="constrained")
        title(fig, "Priority changes" if priority else "Single-hart scheduling timeline", detail)
        for axis, policy, selected_run in zip(panels, POLICIES, selected):
            axis.set_title(NAMES[policy], loc="left", color=COLORS[policy], fontsize=11, fontweight="bold")
            if not selected_run:
                axis.text(0.5, 0.5, "No validated complete capture", transform=axis.transAxes, ha="center")
                continue
            run_id = selected_run["id"]
            folder = root / "processed" / "trace" / run_id
            meta = read_json(folder / "summary.json")
            if meta.get("status") != "complete":
                raise ValueError(f"refusing to plot incomplete capture {run_id}")
            axis.set_xlim(0, selected_run["elapsed_ms"])
            if priority:
                raw = root / "raw" / run_id / "serial.log"
                begin_line = next(line for line in raw.read_bytes().decode("utf-8", "replace").splitlines()
                                  if line.startswith("[benchmark] MEASURE "))
                begin = int(next(token.split("=", 1)[1] for token in begin_line.split() if token.startswith("begin=")))
                seconds = 1000 / meta["metadata"]["hz"]
                tasks = {}
                styles = ("-", "--", ":", "-.")
                for event in records(folder / "events.csv"):
                    task = event["task"]
                    at = (int(event["time"]) - begin) * seconds
                    if event["kind"] == "CREATE":
                        tasks[task] = ([at], [0])
                    elif event["kind"] in ("DEMOTE", "PROMOTE", "EXIT"):
                        times, levels = tasks[task]
                        times.append(at)
                        levels.append(int(event["level"]))
                for i, (times, levels) in enumerate(tasks.values()):
                    axis.step(times, levels, where="post", color=COLORS[policy],
                              linestyle=styles[i % 4], linewidth=1.8, alpha=0.8, label=f"W{i+1}")
                axis.legend(loc="center right", ncols=2, frameon=False, fontsize=7)
                axis.set_yticks([0, 1, 2], ["Q0", "Q1", "Q2"])
                axis.set_ylim(2.3, -0.3)
            else:
                axis.set_facecolor("#e7ebef")
                workers = {}
                for span in grouped[run_id]:
                    ordinal = int(span["ordinal"])
                    workers[ordinal] = span["pid"]
                    start, end = float(span["start_ms"]), float(span["end_ms"])
                    if end > start:
                        axis.broken_barh([(start, end - start)], (ordinal - 0.34, 0.68),
                                        facecolors=COLORS[policy], edgecolors="none")
                axis.set_yticks(sorted(workers), [f"W{i} · PID {workers[i]}" for i in sorted(workers)])
                axis.set_ylim(0.5, max(workers, default=1) + 0.5)
                if policy == POLICIES[0]:
                    axis.legend(handles=[Patch(color="#e7ebef", label="No captured worker on CPU; system activity unknown")],
                                loc="upper right", fontsize=8, frameon=True)
            axis.set_xlabel("QEMU virtual time since measurement start (ms)")
        save(fig, out, "priority-timeline" if priority else "scheduling-gantt")


def comparison(root):
    out = root / "figures"
    observations = read_json(root / "processed" / "summary.json")
    if not observations:
        raise ValueError("run analyze-benchmarks.py first")
    runs = [run for run in observations["runs"] if run["status"] == "success"]
    if not runs:
        raise ValueError("no validated runs available")
    plan = read_json(root / "plan.json")
    settings = {r["scene"]: r["workload"] for r in plan["runs"]}
    if "mixed" in settings:
        traces(root, out, runs, settings["mixed"])
    for metric, label, name in (
        ("response_p50_ms", "First response (ms)", "first-response"),
        ("turnaround_p50_ms", "Turnaround (ms)", "turnaround"),
        ("ready_max_ms", "Maximum ready wait (ms)", "maximum-ready-wait"),
    ):
        scenarios = [s for s in ("mixed", "equal", "yield", "churn") if s in settings]
        if not scenarios:
            continue
        fig, panels = plt.subplots(1, len(scenarios), figsize=(3.85 * len(scenarios), 4.2),
                                   layout="constrained", squeeze=False)
        title(fig, label, "Each dot is one boot; response and turnaround use within-boot task medians")
        for axis, scene in zip(panels[0], scenarios):
            config = settings[scene]
            axis.set_title(f"{scene} · {config['count']} workers\nbase {config['steps']:,} iterations", fontsize=10)
            draw_boxes(axis, by_policy(runs, scene, metric), label)
            axis.tick_params(axis="x", labelsize=8)
        save(fig, out, name)
    if "equal" in settings:
        fig, panels = plt.subplots(1, 2, figsize=(10, 4.4), layout="constrained")
        c = settings["equal"]
        title(fig, "CPU consumption and allocation fairness",
              f"Equal work · {c['count']} workers × {c['steps']:,} iterations · dots are independent boots")
        draw_boxes(panels[0], by_policy(runs, "equal", "cpu_ms"), "Total worker CPU (ms)")
        draw_boxes(panels[1], by_policy(runs, "equal", "jain_15ms"), "Jain index (first 15 ms after all ready)")
        panels[1].set_ylim(0, 1.04)
        save(fig, out, "cpu-and-fairness")
    if "pressure" in settings:
        fig, panels = plt.subplots(1, 3, figsize=(11, 4.4), layout="constrained")
        title(fig, "Background progress under Q0 pressure",
              "384 short tasks × 32,768 iterations; Aging threshold 200 ms")
        for axis, metric, label in zip(panels,
                                      ("bg_max_wait_ms", "bg_progress", "front_response_max_ms"),
                                      ("Longest background wait (ms)", "Background work (batches)", "Maximum foreground response (ms)")):
            draw_boxes(axis, by_policy(runs, "pressure", metric, "statistics", POLICIES[2:]), label)
        save(fig, out, "starvation-pressure")
    if "overhead" in settings:
        fig, panels = plt.subplots(1, 2, figsize=(12.3, 4.8), layout="constrained")
        c = settings["overhead"]
        title(fig, "Trace overhead and scheduling perturbation",
              f"Separate QEMU boots · {c['count']} workers × {c['steps']:,} iterations · export excluded")
        paired = records(root / "processed" / "paired-contrasts.csv")
        for axis, metric, label in zip(panels, ("elapsed_ms", "preemptions"),
                                      ("Paired QEMU elapsed change (ms)", "Paired worker preemption change (count)")):
            sets = []
            for policy in POLICIES:
                for mode, name in zip(MODES[1:], ("off−none", "on−off")):
                    values = [float(row["delta"]) for row in paired if row["scene"] == "overhead"
                              and row["policy"] == policy and row["mode"] == mode and row["metric"] == metric]
                    sets.append((NAMES[policy] + "\n" + name, COLORS[policy], values))
            draw_boxes(axis, sets, label)
            axis.axhline(0, color="#6a7785", linewidth=0.8)
            axis.tick_params(axis="x", labelsize=7, rotation=30)
            if metric != "elapsed_ms":
                axis.yaxis.set_major_locator(MaxNLocator(integer=True))
        save(fig, out, "trace-overhead")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("experiment", type=Path)
    args = parser.parse_args()
    comparison(args.experiment)
