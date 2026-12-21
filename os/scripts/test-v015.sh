#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
out=$(realpath -m "${1:?usage: bash os/scripts/test-v015.sh NEW_DIR quick|full [v0.14-source.zip]}")
mode=${2:-quick}
[[ "$mode" == quick || "$mode" == full ]]
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || { echo 'Choose an empty output directory' >&2; exit 2; }
unset TRACE_WIDE DEADLINE_PREEMPT DEADLINE_METRICS GATEWAY_STATS SLEEP_TEST_ALIGN
unset WAIT_WAKE_PRIORITY WAIT_WAKE_Q0_DEMOTION
rustc --edition 2024 --test os/tests/pipe_ring.rs -o "$out/ring-unit"
"$out/ring-unit" | tee "$out/ring-unit.log"
bash os/scripts/test-v014.sh "$out/legacy" quick > "$out/legacy.log" 2>&1
mkdir "$out/pipes"
for item in rr:0 mlfq:0 mlfq-runtime:0 mlfq-runtime:1 mlfq-aging:0 mlfq-aging:1; do
    policy=${item%:*}
    deadline=${item#*:}
    name="$policy-$deadline"
    make -C os build SCHED="$policy" TRACE=1 DEADLINE_PREEMPT="$deadline" ICOUNT=1 SNAPSHOT=1 \
        > "$out/pipes/$name-build.log" 2>&1
    DEADLINE_PREEMPT="$deadline" SNAPSHOT=1 python3 os/scripts/run-baseline.py --trace \
        --sched "$policy" --program pipe_tests --log "$out/pipes/$name.log"
    python3 os/scripts/check-pipe-trace.py "$out/pipes/$name.log" | tee -a "$out/negative-traces.log"
done
DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py --trace --sched mlfq-aging \
    --program resource_tests --log "$out/resources.log"
DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py --trace --sched mlfq-aging \
    --program ipc_demo --log "$out/ipc-demo.log"
python3 os/scripts/ipc-experiment.py collect "$out/quick" | tee "$out/pilot.log"
if [[ "$mode" == full ]]; then
    python3 os/scripts/ipc-experiment.py collect "$out/formal" --pilot "$out/quick" | tee "$out/formal.log"
    python3 os/scripts/ipc-experiment.py plot "$out/formal" | tee "$out/plot.log"
    bash os/scripts/measure-resource-layout.sh "$out/memory" "${3:-}" | tee "$out/memory.log"
fi
echo "Verified v0.15.1 ($mode)"
