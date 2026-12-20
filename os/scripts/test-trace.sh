#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
logs=${1:-$(mktemp -d)}
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
printf 'Trace test logs: %s\n' "$logs"
PYTHONDONTWRITEBYTECODE=1 python3 os/tests/trace_analysis.py 2>&1 | tee "$logs/analyzer-unit.log"

for mode in rr mlfq mlfq-runtime mlfq-aging; do
    make -C os build TRACE=1 SCHED="$mode" 2>&1 | tee "$logs/$mode-build.log"
    repeats=1
    if [[ $mode = rr ]]; then repeats=3; fi
    for ((run=1; run<=repeats; run++)); do
        python3 os/scripts/run-baseline.py --trace --sched "$mode" --program trace_tests \
            --log "$logs/$mode-trace-$run.log"
        python3 os/scripts/analyze-trace.py "$logs/$mode-trace-$run.log" \
            --out "$logs/$mode-trace-$run" --allow-incomplete
    done
done

make -C os build TRACE=1 SCHED=mlfq-aging-test AGING_MS=200 2>&1 | tee "$logs/mlfq-aging-test-build.log"
python3 os/scripts/run-baseline.py --trace --sched mlfq-aging-test --program starvation_tests \
    --log "$logs/aging-promotion-qemu.log"
python3 os/scripts/analyze-trace.py "$logs/aging-promotion-qemu.log" --out "$logs/aging-promotion"

make -C os build TRACE=1 SCHED=mlfq-test 2>&1 | tee "$logs/mlfq-test-trace-build.log"
python3 os/scripts/run-baseline.py --trace --sched mlfq-test --program trace_priority_tests \
    --log "$logs/higher-priority-qemu.log"
python3 os/scripts/analyze-trace.py "$logs/higher-priority-qemu.log" --out "$logs/higher-priority"
PYTHONDONTWRITEBYTECODE=1 python3 os/tests/trace_guest_report.py "$logs" | tee "$logs/trace-validation.log"
