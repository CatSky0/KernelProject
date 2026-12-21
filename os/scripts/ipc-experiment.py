#!/usr/bin/env python3
"""Collect and independently replay the periodic and burst IPC workloads."""
import argparse
from collections import defaultdict
import csv
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import random
import re
from statistics import median
import subprocess
import sys
import tempfile

from benchmark_common import load_neighbor, read_json, sha256, source_hash, write_json
from gateway_policy import IMAGE, VERSION, commands, distribution, require, write_csv

base = load_neighbor("compare-gateway-policies")
trace = load_neighbor("analyze-trace")
ROOT, OS = base.ROOT, base.OS
SPEC = dict(seed=202615, records=24, record_bytes=64, capacity=256, origin_lead_us=40000,
            normal_interval_us=28000, burst_count=6, burst_interval_us=168000,
            compute_passes=65536, background=6, background_records=384,
            background_passes=8192, checkpoint=16, progress_window_us=300000)
POLICIES = ["rr", "mlfq-runtime", "mlfq-aging"]
ARMS = [(s, p, "blocking") for s in ("normal", "burst") for p in POLICIES]
ARMS += [(s, "mlfq-aging", "polling") for s in ("normal", "burst")]


def schedule(n):
    rng=random.Random(SPEC["seed"])
    rows=[]
    for repeat in range(1,n+1):
        block=ARMS.copy()
        rng.shuffle(block)
        for scene,policy,mode in block:
            program = f"gateway_ipc_{scene}" + ("_poll" if mode=="polling" else "")
            rows.append(dict(id=f"{scene}-{policy}-{mode}-r{repeat:02d}",
                        scene=scene,policy=policy,mode=mode,repeat=repeat,program=program))
    return rows


def one(items, name):
    values=list(items)
    require(len(values)==1,f"expected one {name}, got {len(values)}")
    return values[0]


def resources(text, stage):
    line=one((s for s in text.splitlines() if s.startswith(f"[ipc-resources-{stage}] ")),stage)
    return {k:int(v) for k,v in re.findall(r"(\w+)=(\d+)",line)}


def metric(values, stat):
    return distribution(values)[stat] if values else None


def measure(text, item, version=VERSION):
    require(f"[kernel] KernelProject v{version} " in text
            and f"[kernel] scheduler: {item['policy']}" in text and "Rust user shell" in text
            and re.search(r"^kp\[/\] >> "+item["program"]+r"$",text,re.M)
            and "[gateway-ipc] records=24 bytes=64 ALL PASSED" in text
            and "panicked" not in text and "kernel killed" not in text, "unexpected guest output")
    cap=one(trace.read_captures(text),"capture")
    status,errors,tl=trace.assess(cap)
    require(status=="complete",f"incomplete capture {errors}")
    require(cap.metadata["v"]==3 and cap.metadata["policy"]==item["policy"]
            and cap.metadata["hz"]==10_000_000 and cap.metadata["capacity"]==32768, "trace plan mismatch")
    require(not any(e.kind=="WAIT_WAKE" for e in cap.events), "unexpected wait priority")
    before,after=(resources(text,s) for s in ("before","after"))
    require(all(before[k]==after[k] for k in ("pids","pipes","timed_waiters"))
            and before["pipes"]==0 and before["trace_event_bytes"]==48, "resource leak or unexpected trace layout")

    by=defaultdict(list)
    spans=defaultdict(list)
    for e in cap.events: by[e.task].append(e)
    for a,b,t,_,state in tl.intervals: spans[t].append((a,b,state))
    marks=[e for e in cap.events if e.kind=="MARK"]
    start=one((e for e in marks if e.arg0==30),"origin")
    finish=one((e for e in marks if e.arg0==44),"end")
    require(start.task==finish.task and finish.arg1==SPEC["records"] and
            abs(start.arg1-start.time/10-SPEC["origin_lead_us"])<50, "release plan mismatch")
    origin=start.arg1
    coord=tl.tasks[start.task]
    require(coord.parent==cap.metadata["owner"] and coord.exit_code==0,"invalid coordinator")
    roles={tag:one((e.task for e in marks if e.arg0==tag),str(tag)) for tag in (31,32,33)}
    background={e.arg1:e.task for e in marks if e.arg0==34}
    require(set(background)==set(range(SPEC["background"])) and
            len([e for e in marks if e.arg0==34])==SPEC["background"]
            and len(set(roles.values())|set(background.values())|{start.task})==len(tl.tasks)==10
            and all(t.reap is not None for t in tl.tasks.values()), "worker identity or reaping mismatch")
    require(all(tl.tasks[tid].parent==start.task and tl.tasks[tid].exit_code==0 for tid in roles.values()),
            "pipeline task exit failure")
    pipes=[e.arg0 for e in cap.events if e.kind=="PIPE_CREATE"]
    require(len(pipes)==2 and all(tl.pipes[p]["freed"] and tl.pipes[p]["capacity"]==SPEC["capacity"]
                                 and tl.pipes[p]["bytes"]==0 for p in pipes),"pipe lifetime or payload")
    a,b=pipes
    transfers={}
    pipe_actions=defaultdict(list)
    for p in pipes:
        for direction in (0,1):
            running=0
            times=[]
            for e in cap.events:
                if e.arg0==p and e.kind=="PIPE_IO" and e.arg1%2==direction:
                    running+=e.arg1//2
                    while running >= (len(times)+1)*SPEC["record_bytes"]:
                        times.append(e.time)
            require(running==SPEC["records"]*SPEC["record_bytes"],"wrong byte count")
            transfers[p,direction]=times
    for e in cap.events:
        if e.kind in ("PIPE_IO","PIPE_CLOSE"):
            pipe_actions[e.arg0].append(e)

    def sequence(role, tag):
        ids=[e for e in by[roles[role]] if e.kind=="MARK" and e.arg0==tag]
        require([e.arg1 for e in ids]==list(range(SPEC["records"])),f"wrong record order for {tag}")
        return ids

    expected=[i*17+3+37*SPEC["compute_passes"] for i in range(SPEC["records"])]
    checked=[e.arg1 for e in by[roles[33]] if e.kind=="MARK" and e.arg0==43]
    require(checked==expected, "result checksum or packet order")
    gen,wrote=(sequence(31,t) for t in (36,37))
    read_enter,read_done,computed,result_written=(sequence(32,t) for t in (38,39,40,41))
    sink_enter,sink_done=(sequence(33,t) for t in (46,42))
    rows=[]
    ipc_cpu=0
    yields=0
    for i in range(SPEC["records"]):
        planned=origin+(i*SPEC["normal_interval_us"] if item["scene"]=="normal"
                       else i//SPEC["burst_count"]*SPEC["burst_interval_us"])
        w1,r1,w2,r2=(transfers[key][i] for key in ((a,1),(a,0),(b,1),(b,0)))
        require(planned*10<=gen[i].time<=w1<=r1<=read_done[i].time<=computed[i].time<=w2<=r2<=sink_done[i].time,
                "causal ordering or early generation failure")
        rows.append(dict(id=item["id"],record=i,planned_us=planned,gen_us=gen[i].time/10,
                         pipe_a_write_us=w1/10,producer_return_us=wrote[i].time/10,
                         processor_read_us=read_done[i].time/10,computed_us=computed[i].time/10,
                         pipe_b_write_us=w2/10,sink_read_us=r2/10,finished_us=sink_done[i].time/10,
                         release_lateness_us=gen[i].time/10-planned,
                         generated_to_result_us=(sink_done[i].time-gen[i].time)/10,
                         planned_to_result_us=sink_done[i].time/10-planned,checksum=checked[i]))
        for first,last in ((gen[i],wrote[i]),(read_enter[i],read_done[i]),
                           (computed[i],result_written[i]),(sink_enter[i],sink_done[i])):
            ipc_cpu += sum(max(0,min(y,last.time)-max(x,first.time))
                           for x,y,k in spans[first.task] if k=="RUN")
            yields += sum(e.kind=="YIELD" and e.arg0==0 and first.seq<e.seq<last.seq for e in by[first.task])
    waits=[]
    for tid,events in by.items():
        for pos,e in enumerate(events):
            if e.kind not in ("PIPE_READ_BLOCK","PIPE_WRITE_BLOCK"): continue
            wake=events[pos+1]
            ready=next(v for v in events[pos+2:] if v.kind=="READY")
            again=next(v for v in events[pos+2:] if v.kind=="DISPATCH")
            write=e.kind=="PIPE_WRITE_BLOCK"
            opposite=[f for f in pipe_actions[e.arg0] if e.seq<f.seq<wake.seq and
                      ((f.kind=="PIPE_CLOSE" and f.arg1==int(not write)) or
                       (f.kind=="PIPE_IO" and f.arg1%2==int(not write)))]
            require(opposite and wake.kind=="PIPE_WAKE" and wake.arg1==e.arg1
                    and wake.time<=ready.time<=again.time, "missing pipe wake trigger or resume")
            require(not any(k=="RUN" and x<wake.time and y>e.time for x,y,k in spans[tid]),
                    "CPU charged while blocked")
            waits.append(dict(id=item["id"],task=tid,pipe=e.arg0,direction="write" if write else "read",
                         blocked_us=(ready.time-e.time)/10,notify_us=(ready.time-opposite[-1].time)/10,
                         ready_us=ready.time/10,dispatch_us=again.time/10,ready_wait_us=(again.time-ready.time)/10,
                         remaining=e.arg1))
    require((not waits and yields>0) if item["mode"]=="polling" else (bool(waits) and yields==0),
            "wrong pipe wait implementation used")

    credits=0
    workers=[]
    require(finish.time>=(origin+SPEC["progress_window_us"])*10,"backend window truncated")
    for index,tid in sorted(background.items()):
        steps=[e for e in by[tid] if e.kind=="MARK" and e.arg0==35]
        want=sum((index+1)*(j+17)+SPEC["background_passes"]*(j*2+1)
                 for j in range(SPEC["background_records"])) & 0x7fffffff
        require([e.arg1 for e in steps]==list(range(SPEC["checkpoint"],SPEC["background_records"]+1,SPEC["checkpoint"]))
                and tl.tasks[tid].exit_code==want and tl.tasks[tid].parent==start.task, "backend mismatch")
        credits+=SPEC["checkpoint"]*sum(origin*10<=e.time<=(origin+SPEC["progress_window_us"])*10 for e in steps)
    names={start.task:"coordinator",**{tid:name for tid,name in zip(roles.values(),("producer","processor","result"))},
           **{tid:f"background-{i}" for i,tid in background.items()}}
    for tid,t in sorted(tl.tasks.items()):
        workers.append(dict(id=item["id"],role=names[tid],**t.metrics()))
    lat=[v["generated_to_result_us"] for v in rows]
    elapsed=(finish.time-start.time)/10
    data=dict(**item,latency_mean_us=metric(lat,"mean"),latency_p50_us=metric(lat,"median"),
              latency_p95_us=metric(lat,"p95"),latency_max_us=max(lat),
              release_p95_us=metric([v["planned_to_result_us"] for v in rows],"p95"),
              generation_late_p95_us=metric([v["release_lateness_us"] for v in rows],"p95"),
              read_block_us=sum(v["blocked_us"] for v in waits if v["direction"]=="read"),
              write_block_us=sum(v["blocked_us"] for v in waits if v["direction"]=="write"),
              wake_p95_us=metric([v["notify_us"] for v in waits],"p95"),
              wake_ready_p95_us=metric([v["ready_wait_us"] for v in waits],"p95"),
              io_window_cpu_us=ipc_cpu/10,poll_yields=yields,blocks=len(waits),
              task_changes=sum(t.task_changes_in for t in tl.tasks.values()),
              backend_progress=credits,backend_wait_max_us=max(tl.tasks[t].ready_max for t in background.values())/10,
              elapsed_us=elapsed,records_per_s=SPEC["records"]*1e6/elapsed,
              frames_delta=after["frames_used"]-before["frames_used"],
              heap_delta=after["heap_actual"]-before["heap_actual"],events=len(cap.events),
              dispatch_signature=hashlib.sha256(repr([(e.task,e.kind,e.level) for e in cap.events
                      if e.kind=="DISPATCH"]).encode()).hexdigest())
    return data,rows,waits,workers


def valid_plan(plan):
    n={"quick":1,"formal":5}[plan["phase"]]
    require(plan["spec"]==SPEC and plan["version"] in ("0.15.0", VERSION) and plan["runs"]==schedule(n),"wrong plan")
    for policy in POLICIES:
        info=plan["builds"][policy]
        build,boot=commands(policy,True)
        require(info["build_command"]==build and info["boot_command"]==boot,"wrong build or QEMU plan")


def analyze(path, dest):
    plan=read_json(path/"plan.json")
    valid_plan(plan)
    dest.mkdir(exist_ok=True)
    runs,records,waits,tasks,failures=[],[],[],[],[]
    for item in plan["runs"]:
        d=path/"raw"/item["id"]
        try:
            meta=read_json(d/"run.json")
            require(meta["status"]=="ok",meta.get("error","boot failed"))
            require(all(meta[k]==v for k,v in item.items()) and
                    meta["raw_sha256"]==sha256(d/"serial.log") and
                    meta["kernel_sha256"]==plan["builds"][item["policy"]]["kernel_sha256"] and
                    meta["disk_sha256"]==plan["filesystem_sha256"],"raw or binary identity")
            text=(d/"serial.log").read_text(encoding="utf-8",errors="replace")
            require(text.splitlines().count(plan["opensbi"])==1 and
                    re.search(r"Shell: Process \d+ exited with code 0\nkp\[/\] >>",text),"firmware or status")
            a,b,c,e=measure(text,item,plan["version"])
            runs.append(a)
            records.extend(b)
            waits.extend(c)
            tasks.extend(e)
        except (OSError,ValueError,LookupError,TypeError,StopIteration) as exc:
            failures.append(dict(id=item["id"],error=f"{type(exc).__name__}: {exc}"))
    for name,data in (("runs",runs),("records",records),("waits",waits),("tasks",tasks),("failures",failures)):
        write_csv(dest/f"{name}.csv",data,("id","error") if name=="failures" else ("id",))
    groups=defaultdict(list)
    for row in runs:
        groups[row["scene"],row["policy"],row["mode"]].append(row)
    summary=[]
    for (scene,policy,mode),group in sorted(groups.items()):
        for key in group[0]:
            values=[r[key] for r in group if isinstance(r[key],(float,int)) and key!="repeat"]
            if values:
                summary.append(dict(scene=scene,policy=policy,mode=mode,metric=key,n=len(values),
                                    median=median(values),minimum=min(values),maximum=max(values),
                                    dispatch_paths=len({r["dispatch_signature"] for r in group})))
    write_csv(dest/"summary.csv",summary,("scene","policy","mode","metric"))
    write_json(dest/"summary.json",dict(planned=len(plan["runs"]),valid=len(runs),
                    failed=len(failures),records=len(records),waits=len(waits),plan_sha256=sha256(path/"plan.json")))
    require(not failures,f"{len(failures)} samples rejected; see {dest/'failures.csv'}")


def verify(path, source):
    require(source_hash(source)==read_json(path/"plan.json")["source_sha256"],"source fingerprint mismatch")
    with tempfile.TemporaryDirectory() as temp:
        d=Path(temp)
        analyze(path,d)
        original=path/"processed"
        require({x.name:sha256(x) for x in original.iterdir()}=={x.name:sha256(x) for x in d.iterdir()},
                "offline reproduction differs")
    print(f"Verified {len(read_json(path/'plan.json')['runs'])} IPC boots and source fingerprint")


def collect(out,pilot):
    for key in ("MAKEFLAGS","MFLAGS","GATEWAY_STATS","WAIT_WAKE_PRIORITY","WAIT_WAKE_Q0_DEMOTION",
                "DEADLINE_PREEMPT","DEADLINE_METRICS","SLEEP_TEST_ALIGN","TRACE_WIDE","TARGET_SUFFIX",
                "INIT","RUSTFLAGS","CARGO_ENCODED_RUSTFLAGS","CARGO_BUILD_TARGET"):
        os.environ.pop(key,None)
    out.mkdir()
    env=base.environment()
    env["ipc_workload_sha256"]=sha256(ROOT/"user/src/ipc_gateway.rs")
    snapshot=source_hash(ROOT)
    disk,builds=base.build_matrix(out,POLICIES,True)
    config=dict(version=VERSION,spec=SPEC,source_sha256=snapshot,environment=env,
                filesystem_sha256=disk,builds=builds)
    if pilot:
        verify(pilot,ROOT)
        prior=read_json(pilot/"plan.json")
        require(prior["phase"]=="quick" and all(prior[k]==v for k,v in config.items()),"pilot provenance")
        config["pilot_sha256"]=sha256(pilot/"plan.json")
    plan=dict(**config,phase="formal" if pilot else "quick",runs=schedule(5 if pilot else 1))
    write_json(out/"plan.json",plan)
    firmware=None
    for item in plan["runs"]:
        d=out/"raw"/item["id"]
        d.mkdir(parents=True)
        log=d/"serial.log"
        build=builds[item["policy"]]
        cmd=build["boot_command"]
        meta=dict(**item,started_utc=datetime.now(timezone.utc).isoformat(),status="failed",
                  kernel_sha256=build["kernel_sha256"],disk_sha256=disk)
        write_json(d/"run.json",meta)
        try:
            elf=OS/cmd[cmd.index("-kernel")+1]
            require(sha256(elf)==build["kernel_sha256"] and sha256(OS/IMAGE)==disk,"artifact changed")
            base.runner.run(OS,log,item["policy"],item["program"],True,command=cmd)
            require(sha256(OS/IMAGE)==disk,"base disk changed after run")
            fw=one(re.findall(rb"^OpenSBI v[^\r\n]+",log.read_bytes(),re.M),"firmware").decode()
            firmware=fw if firmware is None else firmware
            require(fw==firmware,"inconsistent firmware")
            meta["status"]="ok"
        except (OSError,ValueError,RuntimeError) as exc:
            meta["error"]=str(exc)
        meta["raw_sha256"]=sha256(log) if log.is_file() else None
        write_json(d/"run.json",meta)
    plan["opensbi"]=firmware
    write_json(out/"plan.json",plan)
    analyze(out,out/"processed")
    if pilot: require(prior["opensbi"]==firmware,"firmware differs from pilot")
    verify(out,ROOT)


def plot(path):
    import matplotlib
    matplotlib.use("Agg")
    from matplotlib import pyplot as plt
    verify(path,ROOT)
    version=read_json(path/"plan.json")["version"]
    with (path/"processed/summary.csv").open(newline="",encoding="utf-8") as reader:
        values={(r["scene"],r["policy"],r["mode"],r["metric"]):float(r["median"]) for r in csv.DictReader(reader)}
    output=path/"figures"
    output.mkdir(exist_ok=True)
    plt.rcParams["svg.hashsalt"]="kernelproject-ipc-015"
    charts={"wait-and-cost":[("io_window_cpu_us","CPU in IPC operation windows (µs)"),
              ("poll_yields","Wait yields"),("task_changes","Traced task changes"),("elapsed_us","Batch time (µs)")],
            "latency-and-progress":[("latency_p95_us","P95 generated to result (µs)"),
              ("release_p95_us","P95 planned to result (µs)"),("backend_progress","Background records in 300 ms"),
              ("backend_wait_max_us","Longest background READY (µs)")]}
    for name, metrics in charts.items():
        fig,panels=plt.subplots(2,2,figsize=(12.5,8),layout="constrained")
        for ax,(key,title) in zip(panels.flat,metrics):
            order=[(s,"mlfq-aging","polling") for s in ("normal","burst")] + ARMS[:6]
            vals=[values[(*cell,key)] for cell in order]
            tags=[s.capitalize()+"\n"+("Aging poll" if mode=="polling" else p.replace("mlfq-","")+" block")
                  for s,p,mode in order]
            ax.bar(range(len(vals)),vals,color=["#A96728" if c[2]=="polling" else "#21686A" for c in order])
            ax.set_xticks(range(len(vals)),tags,fontsize=8)
            ax.set_title(title)
            ax.grid(axis="y",alpha=.25)
            ax.set_axisbelow(True)
        fig.suptitle(f"KernelProject v{version} · single-hart QEMU · median across boots")
        fig.savefig(output/f"{name}.png",dpi=155)
        fig.savefig(output/f"{name}.svg",metadata={"Date":None})
        plt.close(fig)
    write_json(output/"manifest.json",{p.relative_to(path).as_posix():sha256(p) for p in
                            [path/"processed/summary.csv",*sorted(output.glob("*.png")),*sorted(output.glob("*.svg"))]})


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("operation",choices=("collect","verify","plot"))
    p.add_argument("directory",type=Path)
    p.add_argument("--pilot",type=Path)
    p.add_argument("--source-dir",type=Path,default=ROOT)
    a=p.parse_args()
    try:
        if a.operation=="collect": collect(a.directory.resolve(),a.pilot)
        elif a.operation=="verify": verify(a.directory,a.source_dir)
        else: plot(a.directory)
    except (OSError,ValueError,LookupError,subprocess.SubprocessError) as exc:
        p.exit(1,f"{exc}\n")
