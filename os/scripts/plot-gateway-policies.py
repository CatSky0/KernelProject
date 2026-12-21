#!/usr/bin/env python3
"""Figures from validated, one-row-per-boot inputs. Each plotted value is indexed."""
import argparse
import csv
from pathlib import Path
import statistics

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
from matplotlib.patches import Patch
from matplotlib.ticker import MaxNLocator

from benchmark_common import POLICIES, read_json, sha256, write_json
from gateway_policy import require, write_csv, validate_plan

NAMES = dict(zip(POLICIES, ("RR", "MLFQ", "Runtime", "Aging")))
COLORS = dict(zip(POLICIES, ("#334E68", "#007B83", "#D66A20", "#7556AB")))
MARKS = dict(zip(POLICIES, ("o", "s", "D", "^")))
DARK = "#172F42"
plt.rcParams.update({"font.family":"DejaVu Sans", "font.size":10, "text.color":DARK,
                     "axes.labelcolor":DARK, "axes.spines.top":False, "axes.spines.right":False,
                     "axes.edgecolor":"#B6C5CF", "xtick.color":"#384E62", "ytick.color":"#384E62",
                     "svg.hashsalt":"gateway-012", "svg.fonttype":"none", "axes.titleweight":"bold"})


def csv_rows(path):
    with path.open(encoding="utf-8", newline="") as f:
        return list(csv.DictReader(f))


def plot(root):
    plan = read_json(root/"plan.json")
    validate_plan(plan)
    data, out = root/"processed", root/"figures"
    report = read_json(data/"summary.json")
    require(report["failed"] == 0 and report["valid"] == len(plan["runs"]) and
            report["plan_sha256"] == sha256(root/"plan.json"), "incomplete or stale matrix")
    out.mkdir(exist_ok=True)
    runs, spans = (csv_rows(data/name) for name in ("runs.csv","intervals.csv"))
    require([r["id"] for r in runs] == [r["id"] for r in plan["runs"]] and
            all(r["status"]=="success" and r["serial_sha256"] == sha256(root/r["log"]) for r in runs),
            "source serial or run list changed")
    scenes, policies = plan["scenes"], plan["policies"]
    n = plan["repeats"]
    legend = [Patch(color=COLORS[p], label=p) for p in policies]
    manifest, inputs = {}, []

    def value(figure, scene, policy, metric):
        group = [r for r in runs if r["scene"]==scene and r["policy"]==policy]
        require(len(group)==n, "wrong group size")
        v = statistics.median(float(r[metric]) for r in group)
        inputs.append(dict(figure=figure, scene=scene, policy=policy, metric=metric, value=v,
                           boot_ids=" ".join(r["id"] for r in group)))
        return v

    def canvas(name, title, note, rows=1, cols=None):
        fig, axes = plt.subplots(rows, cols or len(scenes), squeeze=False,
                                 figsize=(12, 5.7+2.65*(rows-1)))
        fig.subplots_adjust(left=.085, right=.962, top=.745 if rows==1 else .81,
                            bottom=.205 if rows==1 else .14, wspace=.28, hspace=.52)
        fig.text(.038,.946,"KERNELPROJECT     /     GATEWAY EVALUATION     /     " + name[:2],
                 color="#007B83", weight="bold", fontsize=10)
        fig.text(.962,.946,f"{plan['phase'].upper()}    |    {n} boots per cell" if name[:2]!="09"
                 else "KTRACE    |    1 boot", ha="right", fontsize=10)
        fig.text(.038,.868 if rows==1 else .887,title,fontsize=19,weight="bold")
        fig.text(.038,.806 if rows==1 else .844,note,fontsize=10.3,color="#42596B")
        return fig, axes

    def save(fig, name, handles=legend):
        fig.legend(handles=handles, loc="lower center", bbox_to_anchor=(.5,.071 if fig.get_figheight()<7 else .048),
                   ncol=len(handles), frameon=False)
        fig.text(.038,.028,"Source: processed/intervals.csv  |  virtual time" if name.startswith("09")
                 else "Median across boots   /   virtual time   /   sources in figures/inputs.csv and processed/runs.csv",
                 fontsize=9, color="#526978")
        manifest[name] = {}
        for ext in ("png", "svg"):
            dst = out/f"{name}.{ext}"
            fig.savefig(dst, dpi=155, metadata={"Date":None} if ext=="svg" else {})
            manifest[name][ext] = sha256(dst)
        plt.close(fig)

    panels = [
        ("01-dispatch","First access to the CPU","Each boot contributes the median of its 24 queries.",
         [("dispatch_median_ms","Issue to first dispatch (ms)"),("ready_first_median_ms","First READY to dispatch (ms)")]),
        ("02-return","Time until the coordinator receives a result","The final marker follows child collection. Each boot contains 24 queries.",
         [("return_median_ms","Median return (ms)"),("return_mean_ms","Mean return (ms)")]),
        ("03-tail","The tail of query completion","Within each boot: linear P95 at rank 0.95 × 23, and the slowest of 24 queries.",
         [("return_p95_ms","Return P95 (ms)"),("return_maximum_ms","Maximum return (ms)")]),
        ("04-wait","Longest continuous wait for a background worker","Maximum READY interval across six workers per boot. Blocked time is excluded.",
         [("bg_max_wait_ms","Longest READY (ms)")]),
        ("05-progress","Useful background work in a shared window","Sum of 16-record checkpoints from first issue through +300 ms. Partial chunks are not visible.",
         [("bg_progress_fixed","Records credited in 300 ms")]),
        ("06-batch","End-to-end gateway batch duration","From coordinator BEGIN to END, including all 34 worker lifecycles. The origin is zero.",
         [("elapsed_ms","Batch duration (ms)")]),
        ("07-scheduling","Dispatch, task changes and preemption","Counts in the traced subtree. A dispatch to the same task is not a task change. Counts do not measure scheduler CPU time.",
         [("dispatches","Dispatches"),("task_changes","Incoming task changes"),("preemptions","Preemptions")])]
    for name, title, note, metrics in panels:
        fig, axes = canvas(name,title,note,len(metrics))
        for i,(key, label) in enumerate(metrics):
            by_scene = [[value(name,s,p,key) for p in policies] for s in scenes]
            limit = max(max(map(max,by_scene)), .01)
            for j, scene in enumerate(scenes):
                ax = axes[i,j]
                ax.set_axisbelow(True)
                ax.grid(axis="y", color="#DDE6EC", lw=.75)
                bars = ax.bar([NAMES[p] for p in policies], by_scene[j], color=[COLORS[p] for p in policies],width=.62)
                ax.bar_label(bars, labels=[f"{x:.3f}" if key.endswith("_ms") else f"{x:g}" for x in by_scene[j]],
                             padding=4, fontsize=9)
                ax.set(ylim=(0,limit*1.22),ylabel=label,title=scene.capitalize())
        save(fig,name)
    name = "08-rounds"
    fig, axes = canvas(name,"Query return by logical round","Per-boot round medians. Normal: 6 / 6 / 6 / 6 queries. Burst: 12 / 4 / 4 / 4. Rounds are completion-driven.")
    for ax,s in zip(axes[0],scenes):
        ax.grid(axis="y",color="#DDE6EC")
        for p in policies:
            ys = [value(name,s,p,f"round_{i}_return_median_ms") for i in range(1,5)]
            ax.plot(range(1,5),ys,marker=MARKS[p],color=COLORS[p],lw=1.8,ms=8,
                    markerfacecolor="none",markeredgewidth=1.6)
        ax.set(xticks=range(1,5),xlabel="Logical round",ylabel="Median return (ms)",title=s.capitalize())
        ax.set_ylim(bottom=0)
    save(fig,name)
    name = "09-timeline"
    target = next(r for r in runs if r["scene"]==("burst" if "burst" in scenes else scenes[0])
                  and r["policy"]==("mlfq-aging" if "mlfq-aging" in policies else policies[0]))
    tid = target["id"]
    band = [r for r in spans if r["id"]==tid]
    fig, axes = canvas(name,"Who ran on the single hart?",f"{tid}    /    each bar is one RUN interval. Diamonds locate short queries at their actual start. Gaps are unassigned.",1,1)
    ax=axes[0,0]
    roles={"background":"#456381","coordinator":"#007B83","batch":"#7556AB","query":"#E26617"}
    for row in band:
        role = row["role"]
        y=int(row["index"]) if role=="background" else list(roles).index(role)+5
        a, duration=float(row["start_ms"]),float(row["duration_ms"])
        ax.broken_barh([(a,duration)],(y-.33,.66),facecolors=roles[role],edgecolors="white",linewidth=.3)
        if role=="query":
            ax.scatter(a,y,color=roles[role],marker="D",s=14)
    ax.set(yticks=list(range(9)),yticklabels=[f"BG {i}" for i in range(6)]+["Parent","Batch","Query"],
           xlabel="Milliseconds from batch BEGIN", xlim=(min(float(r["start_ms"]) for r in band),max(float(r["end_ms"]) for r in band)))
    ax.grid(axis="x",alpha=.22)
    inputs.append(dict(figure=name,scene=target["scene"],policy=target["policy"],metric="RUN intervals",
                       value=len(band), boot_ids=tid))
    save(fig,name,[Patch(color=c,label=r) for r,c in roles.items()])
    name="10-tradeoff"
    fig,axes=canvas(name,"Foreground latency versus background progress","Upper left favours both metrics. Marker centres show separate medians across boots. Concentric symbols indicate overlap.")
    handles=[]
    for ax,s in zip(axes[0],scenes):
        for i,p in enumerate(policies):
            x=value(name,s,p,"return_median_ms")
            y=value(name,s,p,"bg_progress_fixed")
            dot=ax.scatter(x,y,s=(17-3*i)**2,marker=MARKS[p],label=p,facecolors="none",
                           edgecolors=COLORS[p],lw=2)
            if s==scenes[0]:
                handles.append(dot)
        ax.margins(.17)
        ax.grid(alpha=.25)
        ax.yaxis.set_major_locator(MaxNLocator(integer=True))
        ax.set(xlabel="Median return (ms)", ylabel="Records in 300 ms",title=s.capitalize())
    save(fig,name,handles)
    write_csv(out/"inputs.csv",inputs)
    write_json(out/"manifest.json",dict(charts=manifest, files={f:sha256(root/f) for f in (
        "plan.json","processed/runs.csv","processed/intervals.csv","figures/inputs.csv")}))
    print(f"Exported {len(manifest)} figures (PNG + SVG) to {out}")


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("experiment",type=Path)
    plot(parser.parse_args().experiment)
