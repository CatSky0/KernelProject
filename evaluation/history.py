#!/usr/bin/env python3
"""Inventory local archives, validate archived experiments and export chart data."""

import argparse
import csv
import hashlib
import io
import json
import re
import runpy
import stat
import subprocess
import sys
import tempfile
from pathlib import Path, PurePosixPath
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parents[1]
PREFIX = "KernelProject-v"


def archive(v, category):
    return f"{PREFIX}{v}-{category}.zip"


def digest(path):
    with path.open("rb") as data:
        return hashlib.file_digest(data, "sha256").hexdigest()


def write_json(path, data):
    path.write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")


def inventory(directory, output):
    output.mkdir(parents=True, exist_ok=True)
    archives, plans, known = [], [], {}
    with (output / "archive-members.csv").open("w", newline="", encoding="utf-8") as file:
        listing = csv.writer(file, lineterminator="\n")
        listing.writerow(["archive", "member", "bytes", "crc32", "kind"])
        for path in sorted(directory.glob("*.zip")):
            sha = digest(path)
            with ZipFile(path) as zipped:
                bad = zipped.testzip()
                if bad:
                    raise ValueError(f"{path.name}: CRC failed for {bad}")
                files = [m for m in zipped.infolist() if not m.is_dir()]
                archives.append(dict(file=path.name, sha256=sha, bytes=path.stat().st_size,
                                     version=(re.search(r"v(\d+\.\d+\.\d+)", path.name) or [None, None])[1],
                                     members=len(files), duplicate_of=known.get(sha)))
                known.setdefault(sha, path.name)
                for member in files:
                    name = member.filename
                    suffix = PurePosixPath(name).suffix.lower()
                    kind = {
                        ".log": "log", ".csv": "statistics", ".json": "metadata", ".md": "documentation",
                        ".png": "figure", ".svg": "figure", ".img": "built-image", ".rs": "source",
                        ".py": "tool", ".sh": "tool", ".patch": "patch",
                    }.get(suffix, "other")
                    listing.writerow([path.name, name, member.file_size, f"{member.CRC:08x}", kind])
                    if name.endswith("/plan.json") or name == "plan.json":
                        try:
                            plan = json.loads(zipped.read(member))
                        except (ValueError, UnicodeError) as error:
                            plans.append(dict(archive=path.name, member=name, error=str(error)))
                        else:
                            base = name.removesuffix("plan.json")
                            raw = [m.filename for m in files if m.filename.startswith(base + "raw/")
                                   and m.filename.endswith(".log")]
                            plans.append(dict(archive=path.name, member=name, raw_logs=raw, plan=plan))
    write_json(output / "archives.json", archives)
    write_json(output / "plans.json", plans)
    print(f"{len(archives)} readable archives; {len(plans)} embedded experiment plans")


def extract(path, directory):
    with ZipFile(path) as zipped:
        for member in zipped.infolist():
            name = PurePosixPath(member.filename)
            if (name.is_absolute() or ".." in name.parts or "\\" in member.filename
                    or any(":" in part for part in name.parts)
                    or stat.S_ISLNK(member.external_attr >> 16)):
                raise ValueError(f"unsafe ZIP path: {name}")
            if not member.is_dir():
                output = directory.joinpath(*name.parts)
                output.parent.mkdir(parents=True, exist_ok=True)
                with output.open("xb") as target, zipped.open(member) as data:
                    while chunk := data.read(1024 * 1024):
                        target.write(chunk)


def verify(directory):
    jobs = {
        "0.12.1": ("verify-gateway-policies.py", ("formal",), ("--figures",)),
        "0.13.0": ("verify-gateway-policies.py", ("formal",), ()),
        "0.14.0": ("periodic-experiment.py", ("formal",), ()),
        "0.15.0": ("ipc-experiment.py", ("formal",), ()),
        "0.15.1": ("ipc-experiment.py", ("quick/quick",), ()),
    }
    failures = []
    for version, (script, matrices, flags) in jobs.items():
        with tempfile.TemporaryDirectory(prefix="kernel-history-") as temp:
            temp = Path(temp)
            extract(directory / archive(version, "source"), temp)
            extract(directory / archive(version, "results"), temp)
            source = temp / (PREFIX + version)
            results = temp / (PREFIX + version + "-results")
            for matrix in matrices:
                print(f"== v{version} / {matrix} ==", flush=True)
                operation = ["verify"] if script.endswith("experiment.py") else []
                result = subprocess.run([sys.executable, "-B", str(ROOT / "os/scripts" / script),
                                         *operation, str(results / matrix), "--source-dir",
                                         str(source), *flags], check=False)
                if result.returncode:
                    failures.append(f"v{version}/{matrix}")
                elif version == "0.13.0":
                    verify_deadline_report(results / matrix)
            if version == "0.12.1":
                # Exercise the optional parser regression with an actual pilot.
                subprocess.run([sys.executable, "-B", str(ROOT / "os/tests/gateway_policy_analysis.py"),
                                "--pilot", str(results / "quick"), "-v"], check=True)
    if failures:
        raise ValueError("offline replay failed: " + ", ".join(failures))
    with tempfile.TemporaryDirectory(prefix="kernel-q0-") as temp:
        temp = Path(temp)
        extract(directory / archive("0.10.0", "q0-wake-results"), temp)
        extract(directory / archive("0.10.0", "q0-wake-analysis-fix-src"), temp)
        source = temp / (PREFIX + "0.10.0-q0-wake-analysis-fix")
        for phase in ("pilot", "formal"):
            print(f"== v0.10.0 / Q0 wake / {phase} ==", flush=True)
            subprocess.run([sys.executable, "-B", str(source / "os/scripts/replay-wait-wake-q0.py"),
                            str(temp / phase), "--out", str(temp / (phase + "-recomputed"))], check=True)


def verify_deadline_report(root):
    sys.path.insert(0, str(ROOT / "os/scripts"))
    report = runpy.run_path(str(ROOT / "os/scripts/report-gateway-deadlines.py"))
    _, pairs, summary = report["summarize"](root)
    with tempfile.TemporaryDirectory(prefix="kernel-deadline-") as temp:
        for name, rows in (("paired-runs.csv", pairs), ("summary.csv", summary)):
            generated = Path(temp) / name
            report["write_csv"](generated, rows)
            archived = root / "deadline-report" / name
            if generated.read_text(encoding="utf-8") != archived.read_text(encoding="utf-8"):
                raise ValueError(f"recomputed v0.13.0 deadline-report/{name} differs")
    manifest = json.loads((root / "deadline-report/manifest.json").read_text(encoding="utf-8"))
    for name, expected in manifest.items():
        if digest(root / name) != expected:
            raise ValueError(f"v0.13.0 deadline report checksum mismatch: {name}")
    print(f"Verified {len(summary)} recomputed deadline statistics and {len(manifest)} manifest hashes")


def csv_member(directory, filename, suffix):
    with ZipFile(directory / filename) as zipped:
        matches = [name for name in zipped.namelist() if name == suffix or name.endswith("/" + suffix)]
        if len(matches) != 1:
            raise ValueError(f"{filename}: expected one {suffix}")
        with zipped.open(matches[0]) as entry:
            data = list(csv.DictReader(io.TextIOWrapper(entry, encoding="utf-8-sig")))
        return data, f"{filename} / {matches[0]}"


def charts(directory, output):
    series = []

    def add(group, version, category, member, title, workload, unit, metric, limit,
            filters, labels, values=("median",), scale=1):
        rows, source = csv_member(directory, archive(version, category), member)
        filtered = [r for r in rows if all(r[k] == v for k, v in filters.items())
                    and (metric is None or r["metric"] == metric)]
        bars = [dict(label=" · ".join([*(r[k] for k in labels), *([v] if len(values) > 1 else [])]),
                     value=float(r[v]) / scale, n=int(r["n"]) if "n" in r else None)
                for r in filtered for v in values]
        if not bars:
            raise ValueError(f"no rows for {group}: {source}")
        series.append(dict(group=group, title=title, workload=workload, unit=unit,
                           metric=metric or values[0], source=source, limit=limit, bars=bars))

    gateway = "formal/processed/summary.csv"
    add("调度策略", "0.12.1", "results", gateway, "前台查询完成延迟 P95", "网关 Burst",
        "ms", "return_p95_ms", "每次开机先计算 P95，再取各轮中位数。QEMU 虚拟时间。",
        {"scene": "burst"}, ["policy"])
    add("调度策略", "0.12.1", "results", gateway, "后台最长 READY 等待", "网关 Burst",
        "ms", "bg_max_wait_ms", "同批四策略；等待时间从 READY 到派发。",
        {"scene": "burst"}, ["policy"])
    add("时间管理", "0.13.0", "results", "formal/deadline-report/summary.csv", "配额超期最大值",
        "网关 Burst · MLFQ-Aging", "µs", "overrun_max_us",
        "每种模式是各轮最大值的中位数，n 表示配对轮数。虚拟时间。",
        {"scene": "burst", "policy": "mlfq-aging"}, [], ("periodic", "deadline"))
    add("等待机制", "0.14.0", "results", gateway, "等待阶段 CPU 时间", "周期负载 B · Aging · deadline",
        "µs", "wait_cpu_us", "只对比同一计时模式的轮询与阻塞，每配置五次。",
        {"scene": "b", "timer_mode": "deadline"}, ["method"])
    for metric, title, unit, scale in [
        ("io_window_cpu_us", "I/O 窗口任务 CPU 时间", "ms", 1000),
        ("latency_p95_us", "记录生成至结果 P95", "ms", 1000),
        ("records_per_s", "整批吞吐量", "条/s", 1),
    ]:
        for scene in ("normal", "burst"):
            add("IPC 协作", "0.15.0", "results", gateway, title, f"网关 {scene} · Aging · 周期时钟",
                unit, metric, "同批 24 条记录，组值为五轮中位数，固定指令计时的路径存在重复。",
                {"scene": scene, "policy": "mlfq-aging"}, ["mode"], scale=scale)
    add("资源开销", "0.15.0", "results", "memory/boot-profiles.csv", "启动空闲页框",
        "Aging · 预算到期 · 启动快照", "页", None,
        "4 KiB 一页。每种构建导出一行来宾快照；该指标未发布独立重复次数。",
        {}, ["layout"], ("frames_free",))
    write_json(output, series)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("operation", choices=("inventory", "verify", "charts"))
    cli.add_argument("archives", type=Path)
    cli.add_argument("--out", type=Path)
    args = cli.parse_args()
    if args.operation == "verify":
        verify(args.archives)
    else:
        if not args.out:
            cli.error("--out is required")
        (inventory if args.operation == "inventory" else charts)(args.archives, args.out)


if __name__ == "__main__":
    main()
