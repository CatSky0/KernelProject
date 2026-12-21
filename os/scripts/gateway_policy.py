"""Shared v0.12 contract. All times in the trace are timebase ticks, not timer interrupts."""
from collections import Counter, defaultdict
import hashlib
import json
import math
from pathlib import Path
import random
import re
from statistics import mean, median

from benchmark_common import POLICIES, TARGET, load_neighbor, sha256

gateway = load_neighbor("gateway-analysis")
analysis = gateway.analysis
query = load_neighbor("analyze-query-return")
trace = gateway.trace
require = analysis.require
write_csv = analysis.write_csv
VERSION = "0.15.1"
SCENES = {"normal": (6, 6, 6, 6), "burst": (12, 4, 4, 4)}
WORK = dict(background=6, records=384, passes=8192, checkpoint=16,
            query_count=24, query_size=16, batch_count=4, batch_size=192, batch_passes=256,
            arrivals={k: list(v) for k, v in SCENES.items()}, checksum=8247587851)
IMAGE = Path("..") / "user" / "target" / TARGET / "release/initproc.img"
RUNTIME = ("mlfq-runtime", "mlfq-aging")
TIMER_MODES = ("periodic", "deadline")


def schedule(policies, scenes, repeats, seed, timer_modes=None):
    rng = random.Random(seed)
    rows = []
    for repeat in range(1, repeats + 1):
        block = [(scene, policy, timer) for scene in scenes for policy in policies
                 for timer in (timer_modes or [None])]
        rng.shuffle(block)
        for scene, policy, timer in block:
            suffix = f"-{timer}" if timer else ""
            rid = f"{len(rows)+1:03d}-{scene}-{policy}{suffix}-r{repeat:02d}"
            row = dict(id=rid, repeat=repeat, scene=scene, policy=policy,
                       program="gateway_" + scene)
            if timer is not None:
                row["timer_mode"] = timer
            rows.append(row)
    return rows


def build_key(policy, timer_mode=None):
    return policy if timer_mode is None else f"{policy}-{timer_mode}"


def commands(policy, observe, timer_mode=None):
    opts = [f"SCHED={policy}", "TRACE=1", "BENCH=0", "AGING_MS=200",
            "WAIT_WAKE_PRIORITY=0", "WAIT_WAKE_Q0_DEMOTION=0", "ICOUNT=1",
            "SNAPSHOT=1", f"GATEWAY_STATS={int(observe)}", "TARGET_SUFFIX=", "INIT=initproc"]
    directory = policy + "-trace" + ("-gateway" if observe else "")
    if timer_mode is not None:
        require(timer_mode in TIMER_MODES and policy in RUNTIME and observe,
                "timer matrix requires a runtime policy and observations")
        opts += [f"DEADLINE_PREEMPT={int(timer_mode == 'deadline')}", "DEADLINE_METRICS=1"]
        directory += ("-deadline" if timer_mode == "deadline" else "") + "-timer-stats"
    elf = f"target/{directory}/{TARGET}/release/os"
    boot = ["qemu-system-riscv64", "-machine", "virt", "-m", "128M", "-smp", "1",
            "-nographic", "-bios", "default", "-kernel", elf,
            "-global", "virtio-mmio.force-legacy=true",
            "-drive", f"file={IMAGE.as_posix()},if=none,format=raw,id=x0",
            "-device", "virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0",
            "-icount", "shift=3,align=off,sleep=off", "-snapshot"]
    return ["make", "--no-print-directory", "kernel", *opts], boot


def validate_plan(plan):
    require(plan["version"] in ("0.12.0", "0.12.1", "0.13.0", "0.14.0", "0.15.0", VERSION) and plan["workload"] == WORK,
            "wrong version/workload")
    for values, options in ((plan["policies"], POLICIES), (plan["scenes"], SCENES)):
        require(values and len(set(values)) == len(values) and set(values) <= set(options),
                "invalid or duplicate matrix dimension")
    require(plan["repeats"] >= 1 and plan["phase"] in ("quick", "formal", "control"),
            "invalid phase or repeats")
    require(plan["observe"] == (plan["phase"] != "control"), "wrong observation mode")
    timer_modes = plan.get("timer_modes")
    if timer_modes is not None:
        require(plan["version"] in ("0.13.0", "0.14.0", "0.15.0", VERSION) and plan["observe"]
                and set(plan["policies"]) <= set(RUNTIME)
                and timer_modes == list(TIMER_MODES), "invalid timer comparison")
    require(plan["phase"] != "quick" or plan["repeats"] == 1, "pilot must run once")
    if plan["phase"] == "formal":
        require(plan["pilot"]["validated"] == len(plan["scenes"])*len(plan["policies"])*len(timer_modes or [None]) and
                re.fullmatch("[0-9a-f]{64}", plan["pilot"]["plan_sha256"]), "missing pilot acceptance")
        if plan.get("opensbi"):
            require(plan["opensbi"] == plan["pilot"]["opensbi"], "firmware differs from pilot")
    expected = schedule(plan["policies"], plan["scenes"], plan["repeats"], plan["seed"], timer_modes)
    require(plan["runs"] == expected, "wrong plan order, missing or duplicate runs")


def validate_metadata(plan, item, meta):
    require(all(meta[k] == v for k, v in item.items()), "run identity mismatch")
    for k in ("phase", "environment", "source_sha256", "filesystem_sha256", "opensbi"):
        require(meta[k] == plan[k], f"wrong {k}")
    timer_mode = item.get("timer_mode")
    build, boot = commands(item["policy"], plan["observe"], timer_mode)
    require(meta["build_command"] == build and meta["boot_command"] == boot,
            "wrong build or QEMU command")
    require(plan["builds"][build_key(item["policy"], timer_mode)] == {k: meta[k] for k in
            ("kernel_sha256", "build_command", "boot_command")}, "kernel provenance mismatch")
    for k in ("source_sha256", "filesystem_sha256", "serial_sha256", "kernel_sha256"):
        require(re.fullmatch("[0-9a-f]{64}", meta[k]), f"invalid {k}")


def serial(raw, meta, observe, version=VERSION):
    text = analysis.checked_serial(raw, meta["serial_sha256"])
    p = meta["policy"]
    lines = text.splitlines()
    for line in (f"[kernel] scheduler: {p}",
                 f"policy={p}   timer=100 Hz   trace=true   bench=false",
                 "[gateway] ALL PASSED"):
        require(lines.count(line) == 1, f"invalid or missing {line}")
    require(f"[kernel] KernelProject v{version} " in text and "Rust user shell" in text
            and "OpenSBI " in text and "remap_test passed!" in text, "wrong boot or shell")
    require(re.findall(r"^(?:kp\[/\] )?>> (gateway_\w+)\r?$", text, re.M) == [meta["program"]],
            "unexpected command or preview instead of formal workload")
    require("panicked" not in text and "kernel killed" not in text, "guest fault")
    require(text.index("Rust user shell") < text.index(">> " + meta["program"])
            < text.index("KTRACE BEGIN") < text.index("KTRACE END")
            < text.index("[gateway] ALL PASSED") < text.index("Shell: Process "),
            "invalid capture boundaries")
    return text


def excess(text, policy, capture, observe):
    """Raw samples are available only with cumulative-runtime accounting."""
    meta = capture.metadata
    headers = [s for s in text.splitlines() if s.startswith("GWEVAL")]
    samples = [s for s in text.splitlines() if s.startswith("GWEXCESS")]
    expected = (f"GWEVAL session={meta['session']} policy={policy} aging_ms=200 "
                f"wake=0 q0=0 tick={meta['hz']//100}")
    require(headers == ([expected] if observe else []), "runtime configuration mismatch")
    available = observe and policy in RUNTIME
    require(len(samples) == (3 if available else 0), "missing/unexpected budget counters")
    rows = {}
    for level, line in enumerate(samples):
        match = re.fullmatch(r"GWEXCESS q=(\d+) n=(\d+) sum=(\d+) max=(\d+)", line)
        require(match, "bad overrun row")
        q, n, total, peak = map(int, match.groups())
        require(q == level and peak <= total <= n*peak and (n or peak == total == 0),
                "impossible budget statistics")
        rows[q] = (n, total, peak)

    def stats(items):
        if not items:
            return dict(overrun_samples=None, overrun_mean_us=None, overrun_max_us=None)
        n = sum(r[0] for r in items)
        unit = 1_000_000 / meta["hz"]
        return dict(overrun_samples=n,
                    overrun_mean_us=sum(r[1] for r in items)*unit/n if n else None,
                    overrun_max_us=max(r[2] for r in items)*unit if n else None)
    return stats(list(rows.values())), {q: stats([v]) for q, v in rows.items()}


def distribution(values):
    """Linear interpolation at zero-based index .95*(n-1), including small rounds."""
    ordered = sorted(values)
    require(ordered and ordered[0] >= 0, "empty or negative duration")
    pos = .95*(len(ordered)-1)
    lo = int(pos)
    return dict(mean=mean(ordered), median=median(ordered), maximum=ordered[-1],
                p95=ordered[lo] + (ordered[math.ceil(pos)]-ordered[lo])*(pos-lo))


def latency(rows):
    return {f"{key}_{stat}_ms": value
            for key in ("dispatch", "ready_first", "return", "exit_reap", "dispatch_exit",
                        "reap_return", "parent_ready", "parent_block", "parent_run", "parent_unknown")
            for stat, value in distribution([r[key+"_ms"] for r in rows]).items()}


def checkpoints(events, first, end, background):
    require(first < end, "invalid progress window")
    progress = {tid: 0 for tid in background}
    for e in events:
        if e.kind == "MARK" and e.arg0 == 3 and first <= e.time <= end:
            progress[e.task] += WORK["checkpoint"]
    return progress


def timer_stats(text, mode, session, hz):
    lines = [line for line in text.splitlines() if line.startswith("GWTIMER")]
    if mode is None:
        require(not lines, "unexpected timer observations")
        return {}
    require(len(lines) == 1, "missing/duplicate timer observations")
    names = ("session", "deadline", "interrupts", "periodic", "budget", "both",
             "early", "programs", "late_sum")
    match = re.fullmatch(r"GWTIMER " + " ".join(k + r"=(\d+)" for k in names), lines[0])
    require(match is not None, "malformed timer observations")
    sid, enabled, irq, periodic, budget, both, early, programmed, late = map(int, match.groups())
    require(sid == session and enabled == int(mode == "deadline"), "wrong timer mode/session")
    require(periodic > 0 and programmed > 0 and both <= min(periodic, budget)
            and periodic + budget - both + early == irq and (budget or late == 0),
            "inconsistent supervisor interrupt counters")
    require(budget > 0 if enabled else budget == early == 0, "budget interrupts disagree with mode")
    return dict(timer_interrupts=irq, timer_periodic_events=periodic,
                timer_budget_events=budget, timer_simultaneous_events=both,
                timer_early_interrupts=early, timer_programs=programmed,
                timer_budget_lateness_mean_us=(late*1_000_000/hz/budget if budget else None))


def measure(text, scene, policy, directory, observe=True, timer_mode=None):
    # Reuse the original independent checksum, lifecycle, overlap and barrier checks.
    base = gateway.analyze(text, scene, directory, policy)
    capture, = trace.read_captures(text)
    status, errors, tl = trace.assess(capture)
    require(status == "complete", str(errors))
    m, events = capture.metadata, capture.events
    timer = timer_stats(text, timer_mode, m["session"], m["hz"])
    require(m["hz"] == 10_000_000 and m["capacity"] == 8192 and m["first"] == m["session"] == 1,
            "unexpected timebase/session/capacity")
    require(base["history_checksum"] == WORK["checksum"], "history checksum changed")
    require(not any(e.kind == "WAIT_WAKE" for e in events), "experimental wake policy enabled")
    budget, per_q = excess(text, policy, capture, observe)
    unit = 1000/m["hz"]
    marks = [e for e in events if e.kind == "MARK"]
    begin, end = (next(e for e in marks if e.arg0 == k) for k in (1, 8))
    require(begin.time < end.time and marks[0] == begin and marks[-1] == end,
            "invalid batch boundary")
    tasks = tl.tasks
    role = {begin.task: ("coordinator", 0)}
    labels = {2: "background", 5: "query", 6: "batch"}
    for e in marks:
        if e.arg0 in labels:
            role[e.task] = (labels[e.arg0], e.arg1)
    require(len(tasks) == len(role) == 35, "unexpected task count")
    reaps = {e.task: e for e in events if e.kind == "REAP"}
    require(len(reaps) == len(tasks) and reaps[begin.task].arg0 == m["owner"],
            "coordinator or worker not reaped")
    arrivals = SCENES[scene]
    queries, parts, _ = query.correlate(events, tl, m["owner"], arrivals, burst=scene == "burst")
    for row in queries:
        task = tasks[row["query_task"]]
        row.update(ready_ticks=task.first_ready, issue_ms=(row["issue_ticks"]-begin.time)*unit,
                   ready_first_ms=(task.first_dispatch-task.first_ready)*unit)
        for col, stage in (("dispatch", "issue_to_dispatch"), ("return", "issue_to_return"),
                           ("dispatch_exit", "dispatch_to_exit"), ("exit_reap", "exit_to_reap"),
                           ("reap_return", "reap_to_return")):
            row[col+"_ms"] = row[stage+"_ticks"]*unit
        for state in query.STATES:
            row["parent_"+state.lower()+"_ms"] = row["coordinator_"+state.lower()+"_ticks"]*unit
    rounds = []
    for i, n in enumerate(arrivals, 1):
        group = [r for r in queries if r["logical_round"] == i]
        batch = next(tid for tid, pair in role.items() if pair == ("batch", i-1))
        require(len(group) == n and group[-1]["issue_ticks"] <= tasks[batch].create
                and reaps[batch].seq < end.seq, "invalid batch creation or reap")
        first = group[0]["issue_ms"]
        rounds.append(dict(logical_round=i, queries=n, first_issue_ms=first,
                           first_issue_ticks=group[0]["issue_ticks"], last_issue_ms=group[-1]["issue_ms"],
                           issue_gap_ms=first-rounds[-1]["first_issue_ms"] if rounds else None,
                           last_return_ms=(max(r["return_ticks"] for r in group)-begin.time)*unit,
                           batch_reap_ms=(tasks[batch].reap-begin.time)*unit, **latency(group)))

    background = [tid for tid in tasks if role[tid][0] == "background"]
    left = queries[0]["issue_ticks"]
    right = left + 3*m["hz"]//10
    require(right <= end.time, "short progress window")
    progress = checkpoints(marks, left, right, background)
    require(sum(progress.values()) == base["bg_progress_fixed"], "checkpoint window mismatch")
    workers, spans, queues = [], [], []
    waits = defaultdict(list)
    for a, b, tid, _, state in tl.intervals:
        if state == "READY":
            waits[tid].append((b-a)*unit)
    for tid, t in tasks.items():
        name, index = role[tid]
        require(t.create <= t.first_ready <= t.first_dispatch <= t.exit <= t.reap,
                "invalid lifecycle times")
        require(tid == begin.task or (begin.time <= t.create and t.reap <= end.time),
                "worker outside batch")
        workers.append(dict(role=name, index=index, **t.metrics(),
                            completion_ms=(t.exit-begin.time)*unit, turnaround_ms=(t.exit-t.create)*unit,
                            ready_mean_ms=mean(waits[tid]), ready_max_ms=max(waits[tid]),
                            progress_300ms=progress.get(tid)))

    running = None
    counts = Counter()
    intervals = defaultdict(list)
    for e in events:
        counts[e.kind] += 1
        if e.kind == "DISPATCH":
            running = e
        elif e.kind in ("PREEMPT", "BLOCK", "EXIT", "YIELD"):
            require(running is not None and e.task == running.task, "unpaired dispatch")
            name, index = role[e.task]
            interval = dict(task=e.task, pid=e.pid, role=name, index=index, level=running.level,
                            start_ticks=running.time, end_ticks=e.time,
                            start_ms=(running.time-begin.time)*unit, end_ms=(e.time-begin.time)*unit,
                            duration_ms=(e.time-running.time)*unit, stop=e.kind, cause=e.arg0,
                            previous_task=running.arg0,
                            changed=int(running.arg0 not in (0, e.task)))
            spans.append(interval)
            intervals[running.level].append(interval)
            running = None
        elif e.kind == "REAP" and e.task != begin.task:
            require(running and running.task == begin.task and e.arg0 == begin.task,
                    "reap outside coordinator execution")
    require(counts["BLOCK"] == counts["WAKEUP"] and counts["DISPATCH"] == len(spans)
            and counts["CREATE"] == counts["EXIT"] == counts["REAP"] == 35,
            "missing lifecycle transition")
    for q in range(1 if policy == "rr" else 3):
        slices = intervals[q]
        queues.append(dict(level=q, dispatches=len(slices),
                           run_ms=sum(s["duration_ms"] for s in slices),
                           preemptions=sum(s["stop"] == "PREEMPT" for s in slices),
                           promotions_out=sum(e.kind == "PROMOTE" and e.arg0 == q for e in events),
                           demotions_out=sum(e.kind == "DEMOTE" and e.arg0 == q for e in events),
                           **per_q.get(q, {})))
    all_wait = [v for tid in background for v in waits[tid]]
    # Task identities, never reusable PIDs, define a switch. Count incoming
    # changes using the actual predecessor, including the owner at first entry.
    summary = dict(**base, **latency(queries), **budget, **{
        f"round_{r['logical_round']}_{k}": r[k] for r in rounds
        for k in ("first_issue_ms","issue_gap_ms","return_median_ms","return_maximum_ms")},
        batch_start_ticks=begin.time, batch_end_ticks=end.time, hz=m["hz"], events=m["stored"],
        window_start_ticks=left, window_end_ticks=right, bg_ready_mean_ms=mean(all_wait),
        bg_ready_total_mean_ms=mean(sum(waits[t]) for t in background),
        bg_finish_ms=max(tasks[t].exit-begin.time for t in background)*unit,
        bg_finish_mean_ms=mean((tasks[t].exit-begin.time)*unit for t in background),
        bg_jain_300ms=analysis.jain(progress.values()),
        queries_per_s=24000/base["elapsed_ms"], records_per_s=2304000/base["elapsed_ms"],
        dispatches=len(spans), task_changes=sum(s["changed"] for s in spans),
        preemptions=counts["PREEMPT"], blocks=counts["BLOCK"], wakes=counts["WAKEUP"],
        yields=sum(t.yields for t in tasks.values()), poll_yields=sum(t.poll_yields for t in tasks.values()),
        rr_tick=sum(t.rr_tick_preemptions for t in tasks.values()),
        budget_preempt=sum(t.budget_preemptions for t in tasks.values()),
        priority_preempt=sum(t.priority_preemptions for t in tasks.values()),
        demotions=counts["DEMOTE"], promotions=counts["PROMOTE"])
    for q in queues:
        for key, value in q.items():
            if key != "level":
                summary[f"q{q['level']}_{key}"] = value
    # Distinguish identical timing traces from identical dispatch paths.
    for key, rows in (("time_signature", [(e.time-begin.time,e.kind,e.task,e.level,e.arg0,e.arg1)
                                           for e in events]),
                      ("dispatch_signature", [(s["task"],s["level"],s["stop"]) for s in spans])):
        summary[key] = hashlib.sha256(json.dumps(rows).encode()).hexdigest()
    summary.update(timer)
    return summary, dict(queries=queries, rounds=rounds, tasks=workers, queues=queues,
                         intervals=spans, coordinator=parts)
