#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
logs=${1:-$(mktemp -d)}
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
printf 'Logs: %s\n' "$logs"
rustc --version | tee "$logs/environment.log"
qemu-system-riscv64 --version | tee -a "$logs/environment.log"

host_test() {
    local name=$1
    shift
    rustc --edition 2024 -D warnings --test "os/tests/${name}_policy.rs" "$@" -o "$logs/$name-policy"
    "$logs/$name-policy" | tee "$logs/$name-policy.log"
}
host_test rr
host_test mlfq --cfg 'feature="mlfq"' --cfg 'feature="mlfq-test"'
host_test runtime --cfg 'feature="mlfq"' --cfg 'feature="mlfq-runtime"'
host_test aging --cfg 'feature="mlfq"' --cfg 'feature="mlfq-runtime"' --cfg 'feature="mlfq-aging"'

build() {
    make -C os build SCHED="$1" AGING_MS=200 2>&1 | tee "$logs/$1-build.log"
}
guest_test() {
    python3 os/scripts/run-baseline.py --sched "$1" --program "$2" --log "$logs/$3.log"
}

for mode in rr mlfq mlfq-runtime mlfq-aging; do
    build "$mode"
    guest_test "$mode" baseline_tests "$mode-qemu"
done
build mlfq-test
guest_test mlfq-test mlfq_tests mlfq-test-qemu
for mode in mlfq-accounting-test mlfq-runtime-test; do
    build "$mode"
    for repeat in 1 2 3; do
        guest_test "$mode" accounting_tests "$mode-qemu-$repeat"
    done
done
for mode in mlfq-runtime-starvation mlfq-aging-test; do
    build "$mode"
    for repeat in 1 2 3; do
        guest_test "$mode" starvation_tests "$mode-qemu-$repeat"
    done
done
