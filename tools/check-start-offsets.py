#!/usr/bin/env python3
"""Sensitivity check with a pre-capture guest delay and the exact formal kernels."""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT/"os/scripts"))
from benchmark_common import load_neighbor, read_json, sha256, source_hash, write_json
from gateway_policy import RUNTIME, TIMER_MODES, VERSION, build_key, measure, require, serial, write_csv

runner = load_neighbor("run-baseline")

DELAYS_US = (2500, 5000, 7500)


def run(formal, out):
    plan = read_json(formal/"plan.json")
    require(plan["version"] == VERSION and plan["phase"] == "formal"
            and plan["timer_modes"] == list(TIMER_MODES)
            and plan["source_sha256"] == source_hash(ROOT), "requires the matching v0.13.0 formal source")
    out.mkdir()
    builds = {}
    for policy in RUNTIME:
        for mode in TIMER_MODES:
            key = build_key(policy, mode)
            entry = plan["builds"][key]
            kernel = formal.parent/"binaries"/f"{key}.elf"
            require(sha256(kernel) == entry["kernel_sha256"], f"wrong kernel: {key}")
            builds[key] = (kernel, entry)
    write_json(out/"plan.json", dict(formal_plan_sha256=sha256(formal/"plan.json"), delays_us=DELAYS_US,
                                    workload="gateway_burst with an external pre-capture delay",
                                    builds=plan["builds"], source_sha256=plan["source_sha256"]))
    rows = []
    with tempfile.TemporaryDirectory(prefix="kp-offset-") as path:
        src = Path(path)/"src"
        shutil.copytree(ROOT, src, ignore=shutil.ignore_patterns("target", "__pycache__", ".git"))
        guest = src/"user/src/gateway.rs"
        text = guest.read_text(encoding="utf-8")
        anchor = "pub fn run(burst: bool) -> i32 {"
        require(text.count(anchor) == 1, "guest fixture anchor changed")
        guest.write_text(text.replace(anchor, anchor + """
    let minimum: usize = env!("KP_START_DELAY_US").parse().unwrap();
    let start = crate::clock_us();
    let mut now = start;
    while now - start < minimum {
        now = crate::clock_us();
    }""").replace('    println!("[gateway] ALL PASSED");',
    '    println!("STARTDELAY requested={} elapsed={} clock_us={}", minimum, now - start, now);\n'
    '    println!("[gateway] ALL PASSED");'), encoding="utf-8")
        fixture_sha = source_hash(src)
        shutil.copy2(guest, out/"gateway-delay-fixture.rs")
        osdir = src/"os"
        for delay in DELAYS_US:
            folder = out/f"{delay}us"
            folder.mkdir()
            with (folder/"image-build.log").open("wb") as log:
                subprocess.run(["make", "-C", str(osdir), "fs-img"],
                               env={**os.environ, "KP_START_DELAY_US": str(delay)},
                               stdout=log, stderr=subprocess.STDOUT, check=True)
            for key, (kernel, build) in builds.items():
                policy, mode = key.rsplit("-", 1)
                dest = folder/key
                dest.mkdir()
                raw = dest/"serial.log"
                cmd = build["boot_command"].copy()
                cmd[cmd.index("-kernel")+1] = str(kernel.resolve())
                drive = cmd[cmd.index("-drive")+1].split(",")[0]
                image = osdir/drive.removeprefix("file=")
                disk = sha256(image)
                runner.run(osdir, raw, policy, "gateway_burst", True, command=cmd)
                require(sha256(image) == disk, "supplemental base disk changed")
                digest = sha256(raw)
                text = serial(raw.read_bytes(), dict(policy=policy, program="gateway_burst",
                              serial_sha256=digest), True, VERSION)
                markers = [re.fullmatch(r"STARTDELAY requested=(\d+) elapsed=(\d+) clock_us=(\d+)", line)
                           for line in text.splitlines() if line.startswith("STARTDELAY")]
                match, = markers
                require(match is not None, "missing start-delay marker")
                requested, elapsed, clock = map(int, match.groups())
                require(requested == delay and elapsed >= delay, "unexpected guest delay")
                result, _ = measure(text, "burst", policy, dest/"processed", True, mode)
                row = dict(delay_us=delay, elapsed_delay_us=elapsed, end_clock_us=clock, policy=policy,
                           timer_mode=mode, fixture_sha256=fixture_sha, kernel_sha256=sha256(kernel),
                           filesystem_sha256=disk, serial_sha256=digest, command=cmd, **result)
                write_json(dest/"run.json", row)
                rows.append(row)
    write_csv(out/"runs.csv", rows)
    print(f"Verified {len(rows)} supplemental boots across three pre-capture delays")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("formal", type=Path, help="formal result directory with sibling binaries/")
    parser.add_argument("out", type=Path, help="new output directory")
    args = parser.parse_args()
    run(args.formal.resolve(), args.out.resolve())
