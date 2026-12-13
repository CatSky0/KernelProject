#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
logs=${1:-$(mktemp -d)}
mkdir -p "$logs"
for policy in rr mlfq mlfq-runtime mlfq-aging; do
    make -C os build SCHED="$policy" TRACE=1 ICOUNT=1 2>&1 | tee "$logs/$policy-build.log"
    python3 os/scripts/run-baseline.py --sched "$policy" --trace --program wait_tests \
        --log "$logs/$policy-wait.log"
    python3 os/tests/wait_trace.py "$logs/$policy-wait.log" | tee "$logs/$policy-events.log"
done
