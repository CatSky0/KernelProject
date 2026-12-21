#!/usr/bin/env python3
"""Collect, verify and plot the v0.14 periodic workload matrix."""
import argparse
from collections import defaultdict
import csv
from datetime import datetime, timezone
import itertools
import json
import os
from pathlib import Path
import random
import re
import shutil
import statistics
import subprocess
import sys
import tempfile

from benchmark_common import load_neighbor, read_json, sha256, source_hash, write_json
from gateway_policy import (IMAGE, TIMER_MODES, VERSION, build_key, commands, distribution,
                            require, write_csv)

base = load_neighbor("compare-gateway-policies")
trace = load_neighbor("analyze-trace")
ROOT, OS = base.ROOT, base.OS
POLICY = "mlfq-aging"
SEED = 202614
HZ = 10_000_000
PERIOD_US = 40_000
WINDOW_US = 200_000
RELEASES = 4
BACKGROUND = 6
RECORDS = 384
CHECKPOINT = 16
ARMS = list(itertools.product(("a", "b"), ("poll", "block"), TIMER_MODES))
SPEC = dict(a_workers=2, b_workers=4, a_stagger_us=20_000, b_stagger_us=0,
            origin_lead_us=36_000, releases=RELEASES, period_us=PERIOD_US,
            backgrounds=BACKGROUND, records=RECORDS, record_checkpoint=CHECKPOINT,
            background_passes=8192, front_records=8, front_passes=2048, window_us=WINDOW_US)


def schedule(repeats):
    rng = random.Random(SEED)
    rows = []
    for rep in range(1, repeats+1):
        order = ARMS.copy()
        rng.shuffle(order)
        for scene, method, mode in order:
            key = f"{scene}-{method}-{mode}-r{rep:02}"
            rows.append(dict(id=key, scene=scene, method=method, timer_mode=mode,
                             repeat=rep, program=f"periodic_{scene}_{method}"))
    return rows


def checksum(seed, records, passes):
    """Closed form of the guest's per-record additive loop."""
    return sum((seed+1)*(i+17)+passes*(2*i+1) for i in range(records)) & 0x7fff_ffff


def line_values(text, name, keys):
    lines = [line for line in text.splitlines() if line.startswith(name+" ")]
    require(len(lines) == 1, f"missing or duplicate {name}")
    match = re.fullmatch(name+" "+" ".join(k+r"=(\d+)" for k in keys), lines[0])
    require(match is not None, f"malformed {name}")
    return dict(zip(keys, map(int, match.groups())))


def timer_counts(text, mode):
    sched = line_values(text, "GWTIMER", ("session","deadline","interrupts","periodic",
                        "budget","both","early","programs","late_sum"))
    sleep = line_values(text, "GWSLEEP", ("session","sleep","sleep_only","triple","idle",
                        "idle_ticks","idle_fires"))
    require(sched["session"] == sleep["session"] == 1
            and sched["deadline"] == int(mode=="deadline"), "timer mode/session mismatch")
    require(sched["both"] <= min(sched["periodic"], sched["budget"])
            and sleep["sleep_only"] <= sleep["sleep"]
            and sleep["triple"] <= min(sched["both"], sleep["sleep"])
            and sleep["idle_fires"] <= min(sched["interrupts"], sleep["idle"])
            and sched["interrupts"] == sched["periodic"]+sched["budget"]-sched["both"]
                                      +sched["early"]+sleep["sleep_only"], "inconsistent timer counts")
    require(bool(sched["budget"]) == (mode=="deadline"), "budget events disagree with mode")
    return dict(timer_events=sched["interrupts"], timer_interrupts=sched["interrupts"]-sleep["idle_fires"],
                periodic_events=sched["periodic"], timer_programs=sched["programs"],
                budget_events=sched["budget"], early_timer=sched["early"], simultaneous=sleep["triple"],
                timer_wake_events=sleep["sleep"], idle_returns=sleep["idle"],
                idle_timer_events=sleep["idle_fires"], idle_us=sleep["idle_ticks"]/10)


def one(items, label):
    values = list(items)
    require(len(values) == 1, f"expected one {label}, found {len(values)}")
    return values[0]


def examine(text, run):
    key = run["id"]
    scene, method, mode = (run[k] for k in ("scene","method","timer_mode"))
    program = run["program"]
    require(any(f"[kernel] KernelProject v{v} " in text for v in ("0.14.0", "0.15.0", VERSION))
            and "[kernel] scheduler: mlfq-aging" in text
            and f"timer_mode={'periodic' if mode=='periodic' else 'deadline-preempt'} " in text
            and "Rust user shell" in text and "[periodic] ALL PASSED" in text
            and re.search(r"^kp\[/\] >> "+program+r"\r?$", text, re.M)
            and "panicked" not in text and "kernel killed" not in text, "guest startup or command mismatch")
    capture = one(trace.read_captures(text), "capture")
    state, errors, tl = trace.assess(capture)
    require(state == "complete", f"incomplete trace: {errors}")
    require(capture.metadata["v"] == 2 and capture.metadata["capacity"] == 32768
            and capture.metadata["hz"] == HZ and capture.metadata["policy"] == POLICY,
            "trace metadata mismatch")
    require(not any(e.kind == "WAIT_WAKE" for e in capture.events), "experimental child wake rule")
    layout = [
        line for line in text.splitlines() if line.startswith("GWEVAL ")]
    require(layout == ["GWEVAL session=1 policy=mlfq-aging aging_ms=200 wake=0 q0=0 tick=100000"],
            "Aging or wait settings mismatch")
    ticks_us = lambda ticks: ticks/10
    counts = timer_counts(text, mode)
    events = capture.events
    marks = [e for e in events if e.kind=="MARK"]
    begin = one((e for e in marks if e.arg0==20), "start")
    end = one((e for e in marks if e.arg0==29), "end")
    origin_us = begin.arg1
    workers = SPEC[f"{scene}_workers"]
    require(end.task == begin.task and end.arg1 == workers*RELEASES
            and abs(origin_us-ticks_us(begin.time)-SPEC["origin_lead_us"]) < 50,
            "wrong origin or release count")
    coord = tl.tasks[begin.task]
    require(coord.parent == capture.metadata["owner"] and coord.exit_code == 0, "invalid coordinator")
    require(len(tl.tasks) == 1+BACKGROUND+workers, "task count mismatch")
    require(all(t.reap is not None for t in tl.tasks.values()), "unreaped task")
    front = {e.arg1:e.task for e in marks if e.arg0==23}
    bg = {e.arg1:e.task for e in marks if e.arg0==21}
    require(set(front) == set(range(workers)) and set(bg) == set(range(BACKGROUND))
            and len([e for e in marks if e.arg0 in (21,23)]) == BACKGROUND+workers
            and len(set(front.values()) | set(bg.values()) | {begin.task}) == len(tl.tasks),
            "roles missing/duplicated")
    grouped = defaultdict(list)
    spans = defaultdict(list)
    for event in events:
        grouped[event.task].append(event)
    for a,b,task,_,kind in tl.intervals:
        spans[task].append((a,b,kind))
    jobs = []
    for index,task in sorted(front.items()):
        front_marks = [e for e in grouped[task] if e.kind=="MARK"]
        require([e.arg0 for e in front_marks] == [23]+[24,25,26,28]*RELEASES, "bad front markers")
        first_delay = None
        previous = None
        total = 0
        for j in range(RELEASES):
            wait,start,done,verify = front_marks[1+j*4:5+j*4]
            planned = origin_us+index*SPEC[f"{scene}_stagger_us"]+j*PERIOD_US
            value = checksum(100+index*RELEASES+j,SPEC["front_records"],SPEC["front_passes"])
            total += value
            require(wait.arg1==start.arg1==done.arg1==j and verify.arg1==value
                    and wait.time<=start.time<=done.time and start.time>=planned*10, "wrong result or early start")
            window = [e for e in grouped[task] if wait.seq<e.seq<start.seq]
            sleeping = [e for e in window if e.kind=="SLEEP"]
            woke = [e for e in window if e.kind=="SLEEP_WAKE"]
            returned = [e for e in window if e.kind=="SLEEP_RETURN"]
            yields = sum(e.kind=="YIELD" and e.arg0==0 for e in window)
            wait_cpu = sum(max(0,min(b,start.time)-max(a,wait.time))
                           for a,b,kind in spans[task] if kind=="RUN")
            ready = [e for e in grouped[task] if e.kind=="READY" and e.seq<start.seq]
            require(ready, "missing ready time")
            used_ready = ready[-1]
            wake_us = None
            resume_us = None
            return_us = None
            if method=="block":
                require(yields==0 and len(sleeping)==len(woke)==len(returned)<=1, "blocking wait yielded or lost wake")
                if sleeping:
                    sleep,wake,ret = sleeping[0],woke[0],returned[0]
                    require(sleep.arg0==wake.arg0==ret.arg0==planned*10 and wake.time>=planned*10,
                            "wrong blocked deadline")
                    used_ready = next(e for e in ready if e.seq>wake.seq)
                    resume = next(e for e in window if e.kind=="DISPATCH" and e.seq>used_ready.seq)
                    wake_us = ticks_us(used_ready.time)-planned
                    resume_us = ticks_us(resume.time)
                    return_us = ticks_us(ret.time)
                else:
                    require(start.time>=planned*10, "immediate wait before release")
            else:
                require(not sleeping and not woke and not returned, "polling used kernel sleep")
            start_us, done_us = map(ticks_us, (start.time,done.time))
            delay = start_us-planned
            if first_delay is None:
                first_delay = delay
            jobs.append(dict(id=key, worker=index, release=j, task=task, planned_us=planned,
                             ready_us=ticks_us(used_ready.time), ready_definition="wake_ready" if sleeping else "last_ready_before_start",
                             wait_enter_us=ticks_us(wait.time), start_us=start_us, done_us=done_us,
                             sleep_resume_us=resume_us, sleep_return_us=return_us, wake_late_us=wake_us,
                             start_delay_us=delay, completion_delay_us=done_us-planned,
                             drift_us=delay-first_delay, period_error_us=None if previous is None else start_us-previous-PERIOD_US,
                             wait_cpu_us=ticks_us(wait_cpu), wait_yields=yields, checksum=value))
            previous = start_us
        require(tl.tasks[task].parent==begin.task and tl.tasks[task].exit_code==total & 0x7fffffff,
                "front checksum/reap mismatch")
    progress = {}
    for index,task in sorted(bg.items()):
        steps = [e for e in grouped[task] if e.kind=="MARK" and e.arg0==22]
        require([e.arg1 for e in steps] == list(range(CHECKPOINT,RECORDS+1,CHECKPOINT))
                and tl.tasks[task].exit_code==checksum(index,RECORDS,SPEC["background_passes"])
                and tl.tasks[task].parent==begin.task, "background checksum or progress mismatch")
        progress[task] = CHECKPOINT*sum(origin_us*10<=e.time<=(origin_us+WINDOW_US)*10 for e in steps)
    require(end.time >= (origin_us+WINDOW_US)*10, "observation window extends beyond workload")
    blocked_samples = [r["wake_late_us"] for r in jobs if r["wake_late_us"] is not None]
    require((bool(blocked_samples) and counts["timer_wake_events"]>0) if method=="block"
            else counts["timer_wake_events"]==0 and sum(r["wait_yields"] for r in jobs)>0, "wait mode unused")
    stats = dict(**run, jobs=len(jobs), background=BACKGROUND, blocked_jobs=len(blocked_samples),
                 wait_yields=sum(r["wait_yields"] for r in jobs),
                 wait_cpu_us=sum(r["wait_cpu_us"] for r in jobs),
                 dispatches=sum(t.dispatches for t in tl.tasks.values()),
                 task_changes=sum(t.task_changes_in for t in tl.tasks.values()),
                 wake_p95_us=distribution(blocked_samples)["p95"] if blocked_samples else None,
                 start_p95_us=distribution([r["start_delay_us"] for r in jobs])["p95"],
                 completion_p95_us=distribution([r["completion_delay_us"] for r in jobs])["p95"],
                 completion_max_us=max(r["completion_delay_us"] for r in jobs),
                 max_abs_drift_us=max(abs(r["drift_us"]) for r in jobs),
                 background_progress=sum(progress.values()),
                 background_ready_max_us=max(tl.tasks[t].ready_max for t in bg.values())/10,
                 elapsed_us=(end.time-begin.time)/10, trace_events=len(events), **counts)
    return stats,jobs


def validate_plan(plan):
    require(plan["version"] in ("0.14.0", "0.15.0", VERSION) and plan["seed"] == SEED and plan["spec"] == SPEC
            and plan["phase"] in ("quick", "formal"), "wrong experiment contract")
    repeats = 1 if plan["phase"] == "quick" else 5
    require(plan["runs"] == schedule(repeats), "wrong run plan")
    require(len({b["kernel_sha256"] for b in plan["builds"].values()}) == 2, "wrong build matrix")
    for mode in TIMER_MODES:
        build, boot = commands(POLICY, True, mode)
        info = plan["builds"][build_key(POLICY, mode)]
        require(info["build_command"] == build and info["boot_command"] == boot, "build/boot command mismatch")


def analyze(directory, destination):
    plan = read_json(directory/"plan.json")
    validate_plan(plan)
    destination.mkdir(exist_ok=True)
    runs, jobs, errors = [], [], []
    for item in plan["runs"]:
        folder=directory/"raw"/item["id"]
        try:
            meta = read_json(folder/"run.json")
            require(meta["status"]=="ok", meta.get("error", "run not completed"))
            require(all(meta[k]==v for k,v in item.items()), "wrong run identity")
            raw = folder/"serial.log"
            entry = plan["builds"][build_key(POLICY,item["timer_mode"])]
            require(meta["raw_sha256"]==sha256(raw) and meta["disk_sha256"]==plan["filesystem_sha256"]
                    and meta["kernel_sha256"]==entry["kernel_sha256"], "source log/kernel/disk identity mismatch")
            text = raw.read_text(encoding="utf-8",errors="replace")
            require(text.splitlines().count(plan["opensbi"])==1, "firmware mismatch")
            require(re.search(r"Shell: Process \d+ exited with code 0\nkp\[/\] >>",text),
                    "missing success or return to shell")
            row, details = examine(text,item)
            runs.append(row)
            jobs.extend(details)
        except (OSError, ValueError, LookupError, StopIteration, TypeError) as exc:
            errors.append(dict(id=item["id"], error=f"{type(exc).__name__}: {exc}"))
    write_csv(destination/"runs.csv",runs,("id",))
    write_csv(destination/"jobs.csv",jobs,("id",))
    write_csv(destination/"failures.csv",errors,("id","error"))
    groups = defaultdict(list)
    for row in runs:
        groups[(row["scene"],row["method"],row["timer_mode"])].append(row)
    summary = []
    for (scene,method,mode),group in sorted(groups.items()):
        for k in group[0]:
            vals = [r[k] for r in group if isinstance(r[k], (float,int)) and k!="repeat"]
            if vals:
                summary.append(dict(scene=scene,method=method,timer_mode=mode,metric=k,n=len(vals),
                                    median=statistics.median(vals),minimum=min(vals),maximum=max(vals),
                                    distinct=len(set(vals))))
    write_csv(destination/"summary.csv",summary,("scene","method","timer_mode","metric"))
    write_json(destination/"summary.json",dict(planned=len(plan["runs"]),valid=len(runs),
                    failed=len(errors),jobs=len(jobs),plan_sha256=sha256(directory/"plan.json")))
    require(not errors, f"{len(errors)} runs rejected, see {destination/'failures.csv'}")


def verify(directory, source_dir):
    plan = read_json(directory/"plan.json")
    require(source_hash(source_dir)==plan["source_sha256"], "source SHA-256 mismatch")
    with tempfile.TemporaryDirectory() as temp:
        rebuilt = Path(temp)
        analyze(directory,rebuilt)
        expected = directory/"processed"
        require({f.name:sha256(f) for f in rebuilt.iterdir()}
                =={f.name:sha256(f) for f in expected.iterdir()}, "offline result differs")
    print(f"Verified {len(plan['runs'])} boots and source fingerprint")


def collect(output, pilot):
    for name in ("MAKEFLAGS","MFLAGS","GATEWAY_STATS","WAIT_WAKE_PRIORITY","WAIT_WAKE_Q0_DEMOTION",
                 "DEADLINE_PREEMPT","DEADLINE_METRICS","SLEEP_TEST_ALIGN","TARGET_SUFFIX","INIT",
                 "RUSTFLAGS","CARGO_ENCODED_RUSTFLAGS","CARGO_BUILD_TARGET"):
        os.environ.pop(name,None)
    output.mkdir()
    source = source_hash(ROOT)
    env = base.environment()
    disk,builds = base.build_matrix(output,[POLICY],True,list(TIMER_MODES))
    config = dict(version=VERSION,seed=SEED,spec=SPEC,source_sha256=source,
                  environment=env,filesystem_sha256=disk,builds=builds)
    if pilot:
        verify(pilot,ROOT)
        pilot_plan = read_json(pilot/"plan.json")
        require(pilot_plan["phase"]=="quick" and all(pilot_plan[k]==v for k,v in config.items()),
                "pilot build/source/parameters differ")
        config["pilot_sha256"]=sha256(pilot/"plan.json")
    plan = dict(**config, phase="formal" if pilot else "quick", runs=schedule(5 if pilot else 1))
    write_json(output/"plan.json",plan)
    firmware = None
    for item in plan["runs"]:
        folder = output/"raw"/item["id"]
        folder.mkdir(parents=True)
        raw = folder/"serial.log"
        entry = builds[build_key(POLICY,item["timer_mode"])]
        cmd = entry["boot_command"]
        meta = dict(**item,disk_sha256=disk,kernel_sha256=entry["kernel_sha256"],
                    started_utc=datetime.now(timezone.utc).isoformat(),status="failed")
        write_json(folder/"run.json",meta)
        try:
            elf = OS/cmd[cmd.index("-kernel")+1]
            require(sha256(elf)==entry["kernel_sha256"] and sha256(OS/IMAGE)==disk,"build files changed")
            base.runner.run(OS,raw,POLICY,item["program"],True,command=cmd)
            require(sha256(OS/IMAGE)==disk,"base disk changed after guest")
            fw = one(re.findall(rb"^OpenSBI v[^\r\n]+",raw.read_bytes(),re.M),"firmware banner").decode()
            firmware = fw if firmware is None else firmware
            require(fw==firmware,"firmware mismatch")
            meta.update(status="ok")
        except (OSError, ValueError, RuntimeError) as exc:
            meta.update(error=str(exc))
            print(f"{item['id']}: {exc}",file=sys.stderr)
        meta["raw_sha256"] = sha256(raw) if raw.is_file() else None
        write_json(folder/"run.json",meta)
    plan["opensbi"]=firmware
    if pilot:
        require(firmware==pilot_plan["opensbi"],"firmware changed after pilot")
    write_json(output/"plan.json",plan)
    analyze(output,output/"processed")
    require(source_hash(ROOT)==source,"source changed during collection")
    verify(output,ROOT)


def plots(directory):
    import matplotlib
    matplotlib.use("Agg")
    from matplotlib import pyplot as plt
    plt.rcParams["svg.hashsalt"]="kp-periodic-v014"
    verify(directory,ROOT)
    with (directory/"processed/summary.csv").open(newline="",encoding="utf-8") as file:
        rows=list(csv.DictReader(file))
    out = directory/"figures"
    out.mkdir(exist_ok=True)
    for name, metrics in {
        "wait-cost":[("wait_cpu_us","Task CPU while waiting (µs)"),("wait_yields","Wait yields"),
                     ("timer_interrupts","Supervisor timer traps"),("timer_programs","SBI timer writes")],
        "releases":[("start_p95_us","P95 release to start (µs)"),("completion_p95_us","P95 release to completion (µs)"),
                    ("max_abs_drift_us","Maximum absolute start drift (µs)"),("elapsed_us","Batch completion (µs)")],
        "background":[("background_progress","Background records within 200 ms"),
                      ("background_ready_max_us","Longest background READY (µs)"),
                      ("task_changes","Task changes in trace"),("dispatches","Dispatches in trace")],
    }.items():
        fig, panels = plt.subplots(2,2,figsize=(12,7.5),layout="constrained")
        labels=[f"{s.upper()} / {mode}" for s in ("a","b") for mode in TIMER_MODES]
        for ax,(metric,title) in zip(panels.flat,metrics):
            for dx,method,color in [(-.19,"poll","#345674"),(.19,"block","#08736c")]:
                vals=[float(one((r for r in rows if (r["scene"],r["method"],r["timer_mode"],r["metric"])
                      ==(s,method,mode,metric)),metric)["median"])
                      for s in ("a","b") for mode in TIMER_MODES]
                ax.bar([i+dx for i in range(4)],vals,width=.38,label=method,color=color)
            ax.set_xticks(range(4),labels)
            ax.set_title(title)
            ax.grid(axis="y",alpha=.25)
            ax.set_axisbelow(True)
        panels.flat[0].legend()
        n = 5 if read_json(directory/"plan.json")["phase"]=="formal" else 1
        fig.suptitle(f"KernelProject v0.14.0 · QEMU virtual time · {n} boot(s) per cell")
        fig.savefig(out/(name+".png"),dpi=155)
        fig.savefig(out/(name+".svg"),metadata={"Date":None})
        plt.close(fig)
    write_json(out/"manifest.json",{p.relative_to(directory).as_posix():sha256(p) for p in
                    [directory/"processed/summary.csv",*sorted(out.glob("*.png")),*sorted(out.glob("*.svg"))]})


if __name__ == "__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("action",choices=("collect","verify","plot"))
    p.add_argument("directory",type=Path)
    p.add_argument("--pilot",type=Path)
    p.add_argument("--source-dir",type=Path,default=ROOT)
    args=p.parse_args()
    try:
        if args.action=="collect":
            collect(args.directory.resolve(),args.pilot.resolve() if args.pilot else None)
        elif args.action=="verify":
            verify(args.directory,args.source_dir)
        else:
            plots(args.directory)
    except (OSError, ValueError, LookupError, subprocess.SubprocessError) as error:
        p.exit(1,f"{error}\n")
