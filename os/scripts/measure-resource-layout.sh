#!/usr/bin/env bash
# Measure released frames and the exact trace representation in a fixed guest.
set -euo pipefail
cd "$(dirname "$0")/../.."
root=$PWD
out=$(realpath -m "${1:?new output directory}")
baseline=${2:-}
mkdir "$out"
export PYTHONDONTWRITEBYTECODE=1
for layout in off compact wide; do
    trace=1
    wide=0
    if [[ "$layout" == off ]]; then trace=0; fi
    if [[ "$layout" == wide ]]; then wide=1; fi
    make -C os build SCHED=mlfq-aging TRACE="$trace" TRACE_WIDE="$wide" \
        DEADLINE_PREEMPT=1 ICOUNT=1 SNAPSHOT=1 > "$out/$layout-build.log" 2>&1
    args=()
    if [[ "$trace" == 1 ]]; then args+=(--trace); fi
    for run in 1 2 3; do
        TRACE_WIDE="$wide" DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py \
            --sched mlfq-aging "${args[@]}" --program trace_mem_probe --log "$out/$layout-$run.log"
    done
    target=mlfq-aging
    if [[ "$trace" == 1 ]]; then target="$target-trace"; fi
    target="$target-deadline"
    if [[ "$wide" == 1 ]]; then target="$target-wide"; fi
    cp "os/target/$target/riscv64gc-unknown-none-elf/release/os" "$out/$layout.elf"
done
DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py --sched mlfq-aging \
    --trace --program zombie_probe --log "$out/zombie-v015.log"

if [[ -n "$baseline" ]]; then
    baseline=$(realpath "$baseline")
    expected=f214116a5123877e25b161c832d934e5a0c3d19252efcdb342f0b0e4235b2188
    hash=$(sha256sum "$baseline")
    [[ ${hash%% *} == "$expected" ]]
    scratch=$(mktemp -d)
    unzip -q "$baseline" -d "$scratch"
    old="$scratch/KernelProject-v0.14.0"
    cp user/src/bin/zombie_probe.rs "$old/user/src/bin/"
    make -C "$old/os" build SCHED=mlfq-aging TRACE=1 DEADLINE_PREEMPT=1 \
        ICOUNT=1 SNAPSHOT=1 > "$out/v014-build.log" 2>&1
    DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 "$root/os/scripts/run-baseline.py" \
        --os-dir "$old/os" --sched mlfq-aging --trace --program zombie_probe --log "$out/zombie-v014.log"
    cp "$old/os/target/mlfq-aging-trace-deadline/riscv64gc-unknown-none-elf/release/os" "$out/v014.elf"
fi
python3 - "$out" <<'PY'
from pathlib import Path
from statistics import median
import csv, hashlib, re, subprocess, sys
out=Path(sys.argv[1])
rows=[]
for elf in sorted(out.glob("*.elf")):
    sections=subprocess.check_output(["readelf","-W","-S",elf],text=True)
    headers=subprocess.check_output(["readelf","-W","-l",elf],text=True)
    info={k:int(v,16) for k,v in re.findall(r"\]\s+\.(text|data|bss)\s+\S+\s+\S+\s+\S+\s+([0-9a-f]+)",sections)}
    load=[int(l.split()[5],16) for l in headers.splitlines() if l.lstrip().startswith("LOAD ")]
    rows.append(dict(layout=elf.stem,elf_bytes=elf.stat().st_size,**info,load_mem_bytes=sum(load),
                     sha256=hashlib.sha256(elf.read_bytes()).hexdigest()))
with (out/"sections.csv").open("w",newline="") as f:
    writer=csv.DictWriter(f,rows[0]);writer.writeheader();writer.writerows(rows)
profile=[]
for name in ("off","compact","wide"):
    datasets=[]
    for run in range(1,4):
        raw=(out/f"{name}-{run}.log").read_text(errors="replace")
        line=next(x for x in raw.splitlines() if x.startswith("[trace-memory] "))
        d={k:int(v) for k,v in re.findall(r"(\w+)=(\d+)",line)}
        times={f"elapsed_{cap}_us":int(us) for cap,flag,us in
               re.findall(r"\[trace-cost\] capacity=(\d+) trace=(\d+) elapsed_us=(\d+)",raw)}
        assert len(times)==3
        datasets.append(dict(**d,**times))
    profile.append(dict(layout=name,**{k:median(d[k] for d in datasets) for k in datasets[0]}))
with (out/"boot-profiles.csv").open("w",newline="") as f:
    writer=csv.DictWriter(f,profile[0]);writer.writeheader();writer.writerows(profile)
record={}
for fn in sorted(out.glob("zombie-*.log")):
    line=next(x for x in fn.read_text(errors="replace").splitlines() if x.startswith("[zombie-probe] "))
    values={k:int(v) for k,v in re.findall(r"(\w+)=(\d+)",line)}
    assert values["before"]==values["reaped"]
    record[fn.stem]=values["zombie"]-values["reaped"]
print(record)
if len(record)==2:
    assert record["zombie-v015"]<record["zombie-v014"]
PY
