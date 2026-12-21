#!/usr/bin/env python3
"""Validate KTRACE v1/v2/v3 and reconstruct CPU, ready and wait intervals."""

import argparse
import csv
from dataclasses import asdict, dataclass, field
import json
from pathlib import Path


META = ("v", "session", "owner", "policy", "hz", "start", "end",
        "capacity", "first", "stored", "dropped")
EVENT_FIELDS = ("seq", "time", "pid", "task", "kind", "level", "arg0", "arg1")
TASK_FIELDS = (
    "task", "pid", "parent", "metrics_valid", "create", "first_ready", "first_dispatch",
    "exit", "reap", "exit_code", "response", "turnaround", "ready_total",
    "ready_max", "cpu", "dispatches", "context_switch_in", "context_switch_out",
    "task_changes_in", "preemptions", "rr_tick_preemptions", "budget_preemptions",
    "priority_preemptions", "yields", "poll_yields", "demotions", "promotions",
)
POLICIES = {
    "rr", "mlfq", "mlfq-test", "mlfq-runtime", "mlfq-accounting-test", "mlfq-runtime-test",
    "mlfq-aging", "mlfq-aging-test", "mlfq-runtime-starvation",
}


@dataclass
class Event:
    seq: int
    time: int
    pid: int
    task: int
    kind: str
    level: int
    arg0: int
    arg1: int


@dataclass
class Capture:
    metadata: dict = field(default_factory=dict)
    events: list = field(default_factory=list)
    problems: list = field(default_factory=list)
    trailer: dict = field(default_factory=dict)


def fields(parts, expected):
    pairs = [token.split("=", 1) for token in parts]
    if any(len(pair) != 2 or not pair[1] for pair in pairs):
        raise ValueError("invalid key/value syntax")
    result = dict(pairs)
    if len(result) != len(pairs) or set(result) != set(expected):
        raise ValueError("incorrect or duplicate keys")
    for name in expected:
        if name != "policy":
            result[name] = int(result[name])
    return result


def read_captures(text):
    captures = []
    open_capture = None
    for number, line in enumerate(text.splitlines(), 1):
        if not line.startswith("KTRACE"):
            continue
        parts = line.split()
        tag = parts[1] if len(parts) > 1 else ""
        if tag == "BEGIN":
            open_capture = Capture()
            captures.append(open_capture)
        if open_capture is None:
            orphan = Capture()
            orphan.problems.append(f"line {number}: trace row outside a capture")
            captures.append(orphan)
            continue
        try:
            if tag == "BEGIN":
                open_capture.metadata = fields(parts[2:], META)
            elif tag == "E":
                args = parts[2:]
                if len(args) != 8:
                    raise ValueError("invalid event row length")
                open_capture.events.append(Event(*map(int, args[:4]), args[4], *map(int, args[5:])))
            elif tag == "END":
                open_capture.trailer = fields(parts[2:], ("session", "stored"))
                open_capture = None
            else:
                raise ValueError("unknown trace row")
        except ValueError as error:
            open_capture.problems.append(f"line {number}: {error}")
    return captures


@dataclass
class Task:
    task: int
    pid: int
    parent: int
    create: int
    level: int
    state: str = "created"
    wait_target: int = None
    sleep_deadline: int = None
    sleep_budget: int = None
    pipe_wait: tuple = None
    first_ready: int = None
    first_dispatch: int = None
    since: int = None
    exit: int = None
    reap: int = None
    exit_code: int = None
    ready_total: int = 0
    ready_max: int = 0
    cpu: int = 0
    dispatches: int = 0
    context_switch_in: int = 0
    context_switch_out: int = 0
    task_changes_in: int = 0
    preemptions: int = 0
    rr_tick_preemptions: int = 0
    budget_preemptions: int = 0
    priority_preemptions: int = 0
    yields: int = 0
    poll_yields: int = 0
    demotions: int = 0
    promotions: int = 0

    def metrics(self):
        result = {name: getattr(self, name) for name in TASK_FIELDS if hasattr(self, name)}
        result.update(
            metrics_valid=True,
            response=self.first_dispatch - self.first_ready,
            turnaround=self.exit - self.create,
        )
        return result


class Timeline:
    def __init__(self, metadata):
        self.meta = metadata
        self.tasks = {}
        self.pids = {}
        self.running = None
        self.intervals = []
        self.pipes = {}

    def close_interval(self, task, time, kind):
        duration = time - task.since
        self.intervals.append((task.since, time, task.task, task.pid, kind))
        return duration

    def step(self, event):
        time, task_id, kind, level, arg = event.time, event.task, event.kind, event.level, event.arg0
        if kind in ("SLEEP", "SLEEP_WAKE", "SLEEP_RETURN") and self.meta["v"] < 2:
            raise ValueError("sleep events require KTRACE v2 or v3")
        is_pipe = kind.startswith("PIPE_")
        if is_pipe and (self.meta["v"] != 3 or arg <= 0 or event.arg1 < 0):
            raise ValueError("invalid pipe event or trace version")
        if (task_id <= 0 or event.pid <= 0 or level not in range(3)
                or (not is_pipe and kind not in ("WAKEUP", "MARK", "WAIT_WAKE", "SLEEP", "SLEEP_WAKE")
                    and event.arg1 != 0)):
            raise ValueError("invalid task, PID, priority or reserved argument")
        if self.meta["policy"] == "rr" and level != 0:
            raise ValueError("RR priority must be zero")
        if kind == "CREATE":
            if task_id == self.meta["owner"] or task_id in self.tasks or event.pid in self.pids or level != 0:
                raise ValueError("duplicate task, premature PID reuse or invalid initial priority")
            if arg != self.meta["owner"] and (arg not in self.tasks or self.running != arg):
                raise ValueError("creation outside the owner subtree")
            self.tasks[task_id] = Task(task_id, event.pid, arg, time, level)
            self.pids[event.pid] = task_id
            return
        task = self.tasks.get(task_id)
        if task is None or task.pid != event.pid:
            raise ValueError("missing CREATE or PID changed within a lifecycle")
        if is_pipe:
            pipe = self.pipes.get(arg)
            if pipe is not None and pipe["freed"]:
                raise ValueError("event after pipe release")
            if kind == "PIPE_CREATE":
                if pipe is not None or not 0 < event.arg1 <= 4096 or self.running != task_id:
                    raise ValueError("invalid or duplicate pipe create")
                self.pipes[arg] = dict(capacity=event.arg1, bytes=0, read=True, write=True, freed=False)
                return
            if kind in ("PIPE_CLOSE", "PIPE_FREE", "PIPE_IO"):
                if kind == "PIPE_IO" and (event.arg1 < 2 or self.running != task_id):
                    raise ValueError("invalid pipe transfer or CPU owner")
                if kind == "PIPE_CLOSE" and event.arg1 not in (0, 1):
                    raise ValueError("invalid pipe end")
                if pipe is None:
                    # An inherited endpoint may predate the trace. Keep its
                    # unknown occupancy distinct from observed empty pipes.
                    pipe = self.pipes.setdefault(arg, dict(capacity=None, bytes=None,
                        read=True, write=True, freed=False))
                if kind == "PIPE_CLOSE":
                    side = "write" if event.arg1 else "read"
                    if not pipe[side]:
                        raise ValueError("duplicate pipe end close")
                    pipe[side] = False
                elif kind == "PIPE_FREE":
                    if event.arg1 or (pipe["capacity"] is not None and (pipe["read"] or pipe["write"])):
                        raise ValueError("pipe freed with live endpoints")
                    pipe["freed"] = True
                else:
                    n, write = divmod(event.arg1,2)
                    if (write and not (pipe["read"] and pipe["write"])) or (not write and not pipe["read"]):
                        raise ValueError("transfer through closed pipe")
                    if pipe["capacity"] is not None:
                        pipe["bytes"] += n if write else -n
                        if not 0 <= pipe["bytes"] <= pipe["capacity"]:
                            raise ValueError("pipe occupancy out of bounds")
                return
        if kind == "DEMOTE":
            if (self.meta["policy"] == "rr" or task.state != "stopped"
                    or arg != task.level or level != arg + 1):
                raise ValueError("illegal demotion")
            task.demotions += 1
            task.level = level
            return
        if kind == "PROMOTE":
            if (not self.meta["policy"].startswith("mlfq-aging") or task.state != "ready"
                    or arg != task.level or arg == 0 or level != 0):
                raise ValueError("illegal promotion")
            task.promotions += 1
            task.level = level
            return
        if level != task.level:
            raise ValueError("priority changed without a policy event")
        if kind == "WAIT_WAKE":
            expected = {1: "stopped", 2: "stopped", 3: "ready", 4: "ready"}
            if level != 1 or event.arg1 <= 0 or expected.get(arg) != task.state:
                raise ValueError("invalid WAIT_WAKE decision")
            return
        if kind == "MARK" and task.state == "running" and self.running == task_id and arg > 0:
            return
        if kind == "SLEEP_RETURN" and task.state == "running" and self.running == task_id:
            if arg != task.sleep_deadline or task.sleep_budget is not None or time < arg:
                raise ValueError("sleep returned without matching wake")
            task.sleep_deadline = None
            return
        if kind == "READY" and task.state in ("created", "stopped") and arg == 0:
            if task.first_ready is None:
                task.first_ready = time
            task.state, task.since = "ready", time
        elif kind == "DISPATCH" and task.state == "ready" and arg >= 0:
            if self.running is not None:
                raise ValueError(f"single-core CPU overlap with task {self.running}")
            if task.first_dispatch is None:
                task.first_dispatch = time
            wait = self.close_interval(task, time, "READY")
            task.ready_total += wait
            task.ready_max = max(task.ready_max, wait)
            task.dispatches += 1
            task.context_switch_in += 1
            task.task_changes_in += int(arg != 0 and arg != task_id)
            task.state, task.since = "running", time
            self.running = task_id
        elif kind in ("PREEMPT", "YIELD", "EXIT", "BLOCK", "SLEEP", "PIPE_READ_BLOCK", "PIPE_WRITE_BLOCK") and task.state == "running":
            if self.running != task_id:
                raise ValueError("stop does not match CPU owner")
            if kind == "PREEMPT":
                if ((self.meta["policy"] == "rr" and arg != 1)
                        or (self.meta["policy"] != "rr" and arg not in (2, 3))):
                    raise ValueError("invalid preemption cause")
                task.preemptions += 1
                task.rr_tick_preemptions += int(arg == 1)
                task.budget_preemptions += int(arg == 2)
                task.priority_preemptions += int(arg == 3)
            elif kind == "YIELD":
                if arg not in (0, 1):
                    raise ValueError("invalid YIELD origin")
                task.yields += int(arg == 0)
                task.poll_yields += int(arg == 1)
            elif kind == "BLOCK":
                if arg != -1 and arg <= 0:
                    raise ValueError("invalid BLOCK target")
                task.wait_target = arg
            elif kind == "SLEEP":
                if arg <= 0 or event.arg1 < 0 or task.sleep_deadline is not None:
                    raise ValueError("invalid or repeated sleep")
                task.sleep_deadline, task.sleep_budget = arg, event.arg1
            elif kind in ("PIPE_READ_BLOCK", "PIPE_WRITE_BLOCK"):
                write = kind == "PIPE_WRITE_BLOCK"
                if pipe is not None:
                    if write and (not pipe["read"] or not pipe["write"] or
                                  pipe["capacity"] is not None and pipe["bytes"] != pipe["capacity"]):
                        raise ValueError("writer blocked without backpressure")
                    if not write and (not pipe["write"] or not pipe["read"] or
                                      pipe["capacity"] is not None and pipe["bytes"] != 0):
                        raise ValueError("reader blocked with data or EOF")
                task.pipe_wait = (arg, event.arg1, write)
            else:
                if task.sleep_deadline is not None:
                    raise ValueError("exit before sleep returned")
                task.exit, task.exit_code = time, arg
            task.cpu += self.close_interval(task, time, "RUN")
            task.context_switch_out += 1
            self.running = None
            task.state = {"EXIT": "zombie", "BLOCK": "blocked", "SLEEP": "sleeping",
                          "PIPE_READ_BLOCK": "pipe_blocked", "PIPE_WRITE_BLOCK": "pipe_blocked"}.get(kind, "stopped")
            task.since = time if task.state in ("blocked","sleeping","pipe_blocked") else None
        elif kind == "WAKEUP" and task.state == "blocked":
            child = self.tasks.get(arg)
            if (child is None or child.state != "zombie" or child.parent != task_id
                    or child.pid != event.arg1 or task.wait_target not in (-1, child.pid)):
                raise ValueError("WAKEUP does not match an exited child")
            self.close_interval(task, time, "BLOCKED")
            task.state, task.since, task.wait_target = "stopped", None, None
        elif kind == "SLEEP_WAKE" and task.state == "sleeping":
            if arg != task.sleep_deadline or event.arg1 != task.sleep_budget or time < arg:
                raise ValueError("premature, mismatched or budget-changing sleep wake")
            self.close_interval(task, time, "SLEEP")
            task.state, task.since, task.sleep_budget = "stopped", None, None
        elif kind == "PIPE_WAKE" and task.state == "pipe_blocked":
            if task.pipe_wait[:2] != (arg,event.arg1):
                raise ValueError("pipe wake identity or saved budget changed")
            if pipe is not None and pipe["capacity"] is not None:
                _,_,write = task.pipe_wait
                ready = (not pipe["read"] or pipe["bytes"] < pipe["capacity"]) if write else (
                    not pipe["write"] or pipe["bytes"] > 0)
                if not ready:
                    raise ValueError("pipe wake before resource or peer close")
            self.close_interval(task,time,"PIPE_WRITE" if task.pipe_wait[2] else "PIPE_READ")
            task.state, task.since, task.pipe_wait = "stopped", None, None
        elif kind == "REAP" and task.state == "zombie" and arg > 0 and arg != task_id:
            task.reap, task.state = time, "reaped"
            del self.pids[task.pid]
        else:
            raise ValueError(f"illegal {kind} from {task.state}")


def assess(capture, expected_first=None):
    meta = capture.metadata
    errors = capture.problems.copy()
    timeline = None
    if not meta or not capture.trailer:
        errors.append("missing valid BEGIN or END")
    if meta:
        if (meta["v"] not in (1, 2, 3) or meta["policy"] not in POLICIES or meta["session"] <= 0
                or meta["owner"] <= 0 or meta["hz"] <= 0 or meta["first"] <= 0
                or not 0 <= meta["dropped"]
                or not 0 <= meta["stored"] <= meta["capacity"] <= (8192 if meta["v"] == 1 else 32768)
                or not 0 <= meta["start"] <= meta["end"]):
            errors.append("invalid capture metadata")
        if expected_first is not None and meta["first"] != expected_first:
            errors.append("sequence gap or repeated capture")
        if capture.trailer and capture.trailer != {"session": meta["session"], "stored": meta["stored"]}:
            errors.append("END conflicts with BEGIN")
        if len(capture.events) != meta["stored"]:
            errors.append("stored event count does not match serial data")
        if meta["dropped"]:
            errors.append(f'buffer overflow: {meta["dropped"]} event(s) lost')
            if meta["capacity"] == 0 or meta["stored"] != meta["capacity"]:
                errors.append("overflow counters inconsistent")
        elif meta["capacity"] and not meta["stored"]:
            errors.append("empty enabled capture")
        last_time = meta["start"]
        for index, event in enumerate(capture.events, meta["first"]):
            if event.seq != index or not last_time <= event.time <= meta["end"]:
                errors.append(f"event {event.seq}: sequence or timestamp violation")
                break
            last_time = event.time
        if not errors and meta["capacity"]:
            timeline = Timeline(meta)
            for event in capture.events:
                try:
                    timeline.step(event)
                except ValueError as error:
                    errors.append(f"event {event.seq}: {error}")
                    break
            if timeline.running is not None or timeline.pids:
                errors.append("one or more observed task lifecycles are still open")
    status = "incomplete" if errors else "complete" if meta["capacity"] else "disabled"
    return status, errors, timeline


def write_csv(path, columns, records):
    with path.open("w", encoding="utf-8", newline="") as output:
        writer = csv.DictWriter(output, fieldnames=columns)
        writer.writeheader()
        writer.writerows(records)


def export(directory, capture, index, expected_first):
    status, errors, timeline = assess(capture, expected_first)
    directory.mkdir(parents=True, exist_ok=True)
    write_csv(directory / "events.csv", EVENT_FIELDS, map(asdict, capture.events))
    if status == "complete":
        tasks = [task.metrics() for task in timeline.tasks.values()]
        text = ["start end task pid interval"]
        text.extend(" ".join(map(str, interval)) for interval in sorted(timeline.intervals))
    else:
        by_task = {event.task: event.pid for event in capture.events}
        tasks = [{"task": task, "pid": pid, "metrics_valid": False} for task, pid in by_task.items()]
        text = [f"Timeline unavailable ({status}).", *errors]
    write_csv(directory / "tasks.csv", TASK_FIELDS, tasks)
    (directory / "timeline.txt").write_text("\n".join(text) + "\n", encoding="utf-8")
    summary = {
        "capture_index": index, "status": status, "problems": errors, "metadata": capture.metadata,
        "timestamps": "raw time-counter units; divide by hz for seconds",
        "scope": "new descendants of the capture owner",
        "observed_tasks": len(tasks),
        "totals": {
            key: sum(task[key] for task in tasks)
            for key in ("cpu", "dispatches", "context_switch_in", "context_switch_out", "task_changes_in")
        } if status == "complete" else None,
    }
    (directory / "summary.json").write_text(
        json.dumps(summary, indent=2) + "\n", encoding="utf-8"
    )
    print(f"{directory}: {status}")
    return status


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--allow-incomplete", action="store_true")
    args = parser.parse_args()
    captures = read_captures(args.log.read_bytes().decode("utf-8", "replace"))
    if not captures:
        parser.exit(1, "No KTRACE captures found.\n")
    expected = None
    previous_session = 0
    invalid = False
    for index, capture in enumerate(captures, 1):
        meta = capture.metadata
        if meta and meta["session"] <= previous_session:
            capture.problems.append("non-increasing session ID")
        target = args.out if len(captures) == 1 else args.out / f"capture-{index:02}"
        status = export(target, capture, index, expected)
        invalid |= status == "incomplete"
        if meta:
            expected = meta["first"] + meta["stored"] + meta["dropped"]
            previous_session = meta["session"]
    return int(invalid and not args.allow_incomplete)


if __name__ == "__main__":
    raise SystemExit(main())
