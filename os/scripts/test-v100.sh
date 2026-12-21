#!/usr/bin/env bash
set -euo pipefail
out=$(realpath -m "${1:?usage: bash os/scripts/test-v100.sh NEW_DIR [quick|full]}")
mode=${2:-quick}
case "$mode" in quick|full) ;; *) echo 'Choose quick or full' >&2; exit 2 ;; esac
cd "$(dirname "$0")/../.."
for command in cargo rustc make python3 qemu-system-riscv64; do
    command -v "$command" >/dev/null || {
        echo "Missing $command in this WSL/Linux environment" >&2
        exit 1
    }
done
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || { echo 'Choose an empty output directory' >&2; exit 2; }
export PYTHONDONTWRITEBYTECODE=1
unset TRACE_WIDE DEADLINE_METRICS GATEWAY_STATS SLEEP_TEST_ALIGN WAIT_WAKE_PRIORITY WAIT_WAKE_Q0_DEMOTION
export DEADLINE_PREEMPT=1 SNAPSHOT=1
make -C os build SCHED=mlfq-aging TRACE=1 ICOUNT=1 > "$out/demo-build.log" 2>&1 || {
    tail -40 "$out/demo-build.log" >&2
    exit 1
}
for scene in normal burst; do
    python3 os/scripts/run-baseline.py --trace --sched mlfq-aging \
        --program "gateway_demo_$scene" --log "$out/gateway-$scene.log"
    python3 visualization/replay.py "$out/gateway-$scene.log" --gateway \
        --out "$out/gateway-$scene.json"
done
sha256sum os/target/mlfq-aging-trace-deadline/riscv64gc-unknown-none-elf/release/os \
    user/target/riscv64gc-unknown-none-elf/release/gateway_demo_{normal,burst} \
    user/target/riscv64gc-unknown-none-elf/release/initproc.img > "$out/demo-SHA256SUMS.txt"
unset DEADLINE_PREEMPT SNAPSHOT
if [[ "$mode" == full ]]; then
    bash os/scripts/test-v0151.sh "$out/pressure"
    bash os/scripts/test-v015.sh "$out/regression" quick
fi
echo "KernelProject v1.0.0 candidate verification ($mode) passed"
