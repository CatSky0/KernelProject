#!/usr/bin/env python3
"""Boot the selected kernel, run a shell test, and verify its result."""

import argparse
import os
from pathlib import Path
import selectors
import signal
import subprocess
import time

from benchmark_common import SHELL_READY, SHELL_RESULT


PROGRAMS = {
    "baseline_tests": b"[baseline] ALL PASSED",
    "mlfq_tests": b"[mlfq] ALL PASSED",
    "accounting_tests": b"[accounting] ALL PASSED",
    "starvation_tests": b"[starvation] ALL PASSED",
    "trace_tests": b"[trace-tests] ALL PASSED",
    "trace_owner_tests": b"[trace-owner] ALL PASSED",
    "trace_priority_tests": b"[trace-priority] ALL PASSED",
    "benchmark_tests": b"[benchmark] ALL PASSED",
    "wait_tests": b"[wait-tests] ALL PASSED",
    "gateway_normal": b"[gateway] ALL PASSED",
    "gateway_burst": b"[gateway] ALL PASSED",
    "sleep_tests": b"[sleep-tests] ALL PASSED",
    "pipe_tests": b"[pipe-tests] ALL PASSED",
    "release_tests": b"[release] ALL PASSED",
    "resource_tests": b"[resource-tests] ALL PASSED",
    "zombie_probe": b"[zombie-probe] before=",
    "trace_mem_probe": b"[trace-mem-probe] ALL PASSED",
    "ipc_demo": b"[ipc-demo] ALL PASSED",
    "gateway_demo_normal": b"[gateway-demo] records=24 queries=8 ALL PASSED",
    "gateway_demo_burst": b"[gateway-demo] records=24 queries=8 ALL PASSED",
    "gateway_ipc_normal": b"[gateway-ipc] records=24 bytes=64 ALL PASSED",
    "gateway_ipc_burst": b"[gateway-ipc] records=24 bytes=64 ALL PASSED",
    "gateway_ipc_normal_poll": b"[gateway-ipc] records=24 bytes=64 ALL PASSED",
    "gateway_ipc_burst_poll": b"[gateway-ipc] records=24 bytes=64 ALL PASSED",
    "sleep_simple": b"r_sleep passed!",
    "forktest2": b"forktest2 test passed!",
    "sleep_align_tests": b"[sleep-align] ALL PASSED",
    "periodic_a_poll": b"[periodic] ALL PASSED",
    "periodic_a_block": b"[periodic] ALL PASSED",
    "periodic_b_poll": b"[periodic] ALL PASSED",
    "periodic_b_block": b"[periodic] ALL PASSED",
}


def run(os_dir, log_path, scheduler, program, trace=False, *, config=None, command=None, timeout=60):
    scheduler_banner = f"[kernel] scheduler: {scheduler}".encode()
    command = command or [
        "make", "--no-print-directory", "boot", f"SCHED={scheduler}", f"TRACE={int(trace)}",
        f"ICOUNT={int(program not in ('baseline_tests','mlfq_tests','trace_priority_tests','benchmark_tests'))}",
    ]
    with log_path.open("wb") as log, subprocess.Popen(
        command,
        cwd=os_dir,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        start_new_session=True,
    ) as guest, selectors.DefaultSelector() as events:
        events.register(guest.stdout, selectors.EVENT_READ)
        deadline = time.monotonic() + timeout
        output = bytearray()
        started = False
        followup = None
        try:
            while events.select(max(0, deadline - time.monotonic())):
                chunk = os.read(guest.stdout.fileno(), 4096)
                if not chunk:
                    raise RuntimeError("QEMU exited before the test completed")
                log.write(chunk)
                log.flush()
                output.extend(chunk)
                if not started and b"Rust user shell" in output and SHELL_READY.search(output):
                    if scheduler_banner not in output.splitlines():
                        raise RuntimeError(f"Expected the {scheduler} scheduler banner")
                    guest.stdin.write(f"{program}\n".encode())
                    guest.stdin.flush()
                    started = True
                if started and config is not None and b"[benchmark] CONFIG" in output:
                    guest.stdin.write((config + "\n").encode("ascii"))
                    guest.stdin.flush()
                    config = None
                if followup is not None:
                    reply = output[followup:]
                    if b"RV64 / Sv39 / QEMU virt" in reply and reply.endswith(b">> "):
                        print(f"{scheduler}: {program} and Shell info passed. Serial log: {log_path}")
                        return
                    continue
                if started and output.endswith((b">> ", b">> \n", b">> \r\n")) and (
                    exit_status := SHELL_RESULT.search(output)
                ):
                    if exit_status[1] != b"0" or PROGRAMS[program] not in output:
                        raise RuntimeError(f"{program} failed")
                    if program == "release_tests":
                        followup = len(output)
                        guest.stdin.write(b"info\n")
                        guest.stdin.flush()
                        continue
                    print(f"{scheduler}: Shell and {program} passed. Serial log: {log_path}")
                    return
                if time.monotonic() >= deadline:
                    break
            raise RuntimeError(f"Timed out waiting for the shell or {program}")
        finally:
            if guest.poll() is None:
                try:
                    # QEMU's nographic console escape terminates the emulator.
                    guest.stdin.write(b"\x01x")
                    guest.stdin.flush()
                    guest.wait(timeout=3)
                except (BrokenPipeError, subprocess.TimeoutExpired):
                    try:
                        os.killpg(guest.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    guest.wait()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--log", required=True, type=Path)
    parser.add_argument("--os-dir", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument(
        "--sched",
        choices=("rr", "mlfq", "mlfq-test", "mlfq-accounting-test", "mlfq-runtime",
                 "mlfq-runtime-test", "mlfq-aging", "mlfq-aging-test", "mlfq-runtime-starvation"),
        default="rr",
    )
    parser.add_argument("--program", choices=PROGRAMS, default="baseline_tests")
    parser.add_argument("--trace", action="store_true")
    args = parser.parse_args()
    try:
        run(args.os_dir, args.log, args.sched, args.program, args.trace)
    except (OSError, RuntimeError) as error:
        parser.exit(1, f"{error}. See {args.log}\n")
