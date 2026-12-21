#!/usr/bin/env bash
# Build and validate before the randomized performance matrix.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
out=$(realpath -m "${1:?usage: bash os/scripts/test-v014.sh NEW_DIR quick|full}")
mode=${2:-quick}
[[ "$mode" == quick || "$mode" == full ]]
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || { echo 'Choose an empty output directory' >&2; exit 2; }
unset DEADLINE_PREEMPT DEADLINE_METRICS GATEWAY_STATS SLEEP_TEST_ALIGN WAIT_WAKE_PRIORITY WAIT_WAKE_Q0_DEMOTION

rustc --edition 2024 --test os/tests/sleep_core.rs -o "$out/sleep-core"
"$out/sleep-core" | tee "$out/sleep-core.log"
rustc --edition 2024 --test os/tests/trace_owner.rs --cfg 'feature="gateway-stats"' \
    --cfg 'feature="mlfq-runtime"' -o "$out/trace-owner-test"
RUST_MIN_STACK=16777216 "$out/trace-owner-test" | tee "$out/trace-owner-unit.log"
python3 os/tests/gateway_policy_analysis.py -v 2>&1 | tee "$out/gateway-unit.log"
bash os/scripts/test-v011.sh "$out/legacy" > "$out/legacy.log" 2>&1
bash os/scripts/test-sleep-qemu.sh "$out/sleep-qemu" | tee "$out/sleep-qemu.log"
python3 os/scripts/periodic-experiment.py collect "$out/quick" | tee "$out/pilot.log"
if [[ "$mode" == full ]]; then
    python3 os/scripts/periodic-experiment.py collect "$out/formal" --pilot "$out/quick" | tee "$out/formal.log"
    python3 os/scripts/periodic-experiment.py plot "$out/formal" | tee "$out/plot.log"
fi
echo "Verified v0.14.0 ($mode)"
