#!/usr/bin/env bash
# Verify the two deadline policies before collecting a randomized comparison.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
out=${1:?usage: bash os/scripts/test-v013.sh NEW_DIR [quick|full]}
stage=${2:-full}
[[ $stage == quick || $stage == full ]]
mkdir -p "$out"
out=$(cd "$out" && pwd)
[[ -z $(ls -A "$out") ]] || { echo 'Choose an empty output directory' >&2; exit 2; }
unset DEADLINE_PREEMPT DEADLINE_METRICS GATEWAY_STATS WAIT_WAKE_PRIORITY WAIT_WAKE_Q0_DEMOTION
step() {
    python3 "os/scripts/$1-gateway-policies.py" "${@:2}"
}

rustc --edition 2024 --test os/tests/deadline_timer.rs -o "$out/deadline-unit"
"$out/deadline-unit" | tee "$out/deadline-unit.log"
bash os/scripts/test-v011.sh "$out/legacy" | tee "$out/legacy.log"

for policy in mlfq-runtime mlfq-aging; do
    make -C os build SCHED="$policy" TRACE=1 GATEWAY_STATS=1 DEADLINE_PREEMPT=1 \
        DEADLINE_METRICS=1 ICOUNT=1 SNAPSHOT=1 > "$out/$policy-deadline-build.log" 2>&1
    for program in trace_tests wait_tests trace_owner_tests; do
        log="$out/$policy-$program.log"
        DEADLINE_PREEMPT=1 DEADLINE_METRICS=1 GATEWAY_STATS=1 ICOUNT=1 SNAPSHOT=1 \
            python3 os/scripts/run-baseline.py --trace --sched "$policy" --program "$program" --log "$log"
    done
    python3 os/scripts/analyze-trace.py "$out/$policy-trace_tests.log" \
        --allow-incomplete --out "$out/$policy-trace"
    python3 os/tests/wait_trace.py "$out/$policy-wait_tests.log" | tee "$out/$policy-wait-check.log"
done

step compare --deadline-compare --quick --jobs 1 --seed 202612 --out "$out/quick" | tee "$out/pilot.log"
step verify "$out/quick" --source-dir . | tee "$out/pilot-replay.log"
python3 os/tests/gateway_policy_analysis.py --pilot "$out/quick" -v 2>&1 | tee "$out/analysis-tests.log"
if [[ $stage == full ]]; then
    step compare --deadline-compare --runs 10 --jobs 1 --seed 202612 \
        --pilot "$out/quick" --out "$out/formal" | tee "$out/formal.log"
    step verify "$out/formal" --source-dir . | tee "$out/formal-replay.log"
    python3 os/scripts/report-gateway-deadlines.py "$out/formal"
fi
