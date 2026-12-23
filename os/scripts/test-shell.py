#!/usr/bin/env python3
"""Drive a real guest over serial. Always test on a disposable disk overlay."""
import argparse
import os
from pathlib import Path
import re
import selectors
import signal
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]
PROMPT = b"\nkp[/] >> "


def check(condition, note):
    if not condition:
        raise RuntimeError(note)


def test(command, args):
    with args.log.open("wb") as log, subprocess.Popen(
        command, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, start_new_session=True
    ) as guest, selectors.DefaultSelector() as selector:
        selector.register(guest.stdout, selectors.EVENT_READ)

        def step(text, *expected):
            if text is not None:
                guest.stdin.write(text.encode() + (b"" if text.endswith("\x03") else b"\r"))
                guest.stdin.flush()
            received = bytearray()
            deadline = time.monotonic() + 30
            end = b"\x1b[Hkp[/] >> " if text == "clear" else PROMPT
            while not received.endswith(end):
                if not selector.select(max(0, deadline - time.monotonic())):
                    raise RuntimeError(f"timeout on {text!r}")
                data = os.read(guest.stdout.fileno(), 8192)
                check(data, f"EOF on {text!r}")
                log.write(data)
                log.flush()
                received.extend(data)
                check(time.monotonic() < deadline, f"timeout on {text!r}")
            result = received.decode("utf-8", errors="replace").replace("\r", "")
            check("panicked" not in result.lower() and "kernel killed" not in result.lower(), result)
            for match in expected:
                check(match in result, f"{text!r}: missing {match!r} in {result}")
            return result

        def memory():
            output = step("free", "PEAK USED", "KiB")
            pages = list(map(int, re.search(r"pages +(.+)", output)[1].split()))
            total, used, free, peak = pages
            check(total == used + free and 0 < used <= peak <= total, output)
            return used, peak

        try:
            banner = step(None, "Rust user shell", f"policy={args.sched} ", "help", "demo")
            check("[kernel] KernelProject v0.15.1 " in banner, banner)
            step("help", "gateway burst", "write NAME.txt", "time APP")
            step("help sched", "ready PIDs", "input_poll")
            step("info", f"policy={args.sched} ", f"trace={str(args.trace).lower()}")
            step("uptime", "up ", " s")
            step("ps", "initproc", "user_shell", "RUNNING", "BLOCKED")
            used, peak = memory()
            demo = step("demo", "READY", "BLOCKED", "3/3", "exited with code 0")
            ready = set(re.findall(r"^\s*(\d+)\s+\d+\s+READY .*live_tasks", demo, re.M))
            queued = set(re.findall(r"\d+", " ".join(re.findall(r"ready PIDs (.*)", demo))))
            check(len(ready) == 3 and ready == queued, demo)
            after = step("ps", "user_shell")
            check("live_tasks" not in after and "ZOMBIE" not in after, after)
            current, high = memory()
            check(current == used and high > peak, f"{used}/{peak} -> {current}/{high}")
            status = step("sched", f"Scheduler   {args.sched} ", "input_poll=", "child_wait=")
            check(("Budget overrun" in status) == (args.sched in ("mlfq-runtime","mlfq-aging")), status)
            for scene in ("normal", "burst"):
                sample = step("gateway " + scene, "[gateway] OK", "queries=24",
                              "checksum=8247587851", "exited with code 0")
                check("KTRACE" not in sample, sample)
            step("time hello_world", "Hello world", "elapsed ", "exited with code 0")
            step("run hello_world", "Hello world")
            step("hello_world", "Hello world")
            step("write note.txt hello kernel", "12 bytes written")
            step("ls", "note.txt", "user_shell")
            step("stat note.txt", "12 bytes")
            step("cat note.txt", "\nhello kernel\n")
            step("write note.txt OK", "2 bytes written")
            step("cat note.txt", "\nOK\n")
            step("write hello_world danger", ".txt")
            step("cat hello_world", "ASCII")
            step("not_here", "找不到")
            step("mlfq_tests", "SCHED=mlfq-test")
            step("benchmark_tests", "BENCH=1")
            step("help gat\t", "24")
            step("sch\t", "ready PIDs")
            step("stat note\t", "2 bytes")
            step("echo hop\x1b[De", "\nhoep\n")
            step("\x1b[A", "\nhoep\n")
            step("echo hellx\x7fo", "\nhello\n")
            step("wrong\x15ps", "RUNNING")
            step("history", "echo hello")
            step("bad\x03", "^C")
            step("echo 新", "已取消")
            step("write note.txt " + "a" * 120, "已取消")
            step("cat note.txt", "\nOK\n")
            step("clear", "\x1b[2J")
            if not args.trace:
                for name in (
                    "gateway_burst", "gateway_demo_normal", "gateway_demo_burst",
                    "gateway_ipc_normal", "gateway_ipc_burst", "gateway_ipc_normal_poll",
                    "gateway_ipc_burst_poll", "periodic_a_block", "periodic_b_block",
                    "periodic_a_poll", "periodic_b_poll", "sleep_tests", "sleep_align_tests",
                    "trace_owner_tests",
                ):
                    step(name, f"{name} 需要 TRACE=1")
            print(f"PASS {args.sched} trace={args.trace} serial shell: {args.log}")
        finally:
            if guest.poll() is None:
                try:
                    guest.stdin.write(b"\x01x")
                    guest.stdin.flush()
                    guest.wait(timeout=3)
                except (BrokenPipeError, subprocess.TimeoutExpired):
                    if guest.poll() is None:
                        os.killpg(guest.pid, signal.SIGKILL)
                    guest.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sched", default="mlfq-aging")
    parser.add_argument("--trace", action="store_true")
    parser.add_argument("--log", required=True, type=Path)
    parser.add_argument("--launcher", type=Path, help="Run a packaged demo with bash")
    args = parser.parse_args()
    args.log.parent.mkdir(parents=True, exist_ok=True)
    cmd = ["bash", str(args.launcher.resolve()), args.sched] if args.launcher else [
        "make", "--no-print-directory", "-C", "os", "boot", f"SCHED={args.sched}",
        f"TRACE={int(args.trace)}", "ICOUNT=1", "SNAPSHOT=1",
    ]
    test(cmd, args)
