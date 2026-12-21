#!/usr/bin/env bash
# Sequential, fresh output only. No retries or substitution for rejected samples.
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
out=${1:-$(mktemp -d)}
stage=${2:-full}
[[ "$stage" == quick || "$stage" == full ]] || { echo 'usage: bash os/scripts/test-v012.sh NEW_DIR [quick|full]' >&2; exit 2; }
mkdir -p "$out"
out=$(cd "$out" && pwd)
[[ -z "$(ls -A "$out")" ]] || { echo "Use an empty directory" >&2; exit 2; }
echo "Output $out"
python3 -c 'import matplotlib; print(matplotlib.__version__)' | tee "$out/matplotlib.txt"
bash os/scripts/test-v011.sh "$out/regression" 2>&1 | tee "$out/regression.log"
rustc --edition 2024 --test os/tests/trace_owner.rs --cfg 'feature="gateway-stats"' \
    --cfg 'feature="mlfq-runtime"' -o "$out/trace-owner-test"
"$out/trace-owner-test" | tee "$out/trace-owner-unit.log"
for policy in rr mlfq mlfq-runtime mlfq-aging; do
    make -C os build "SCHED=$policy" TRACE=1 GATEWAY_STATS=1 > "$out/owner-build-$policy.log" 2>&1
    GATEWAY_STATS=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py --trace --sched "$policy" \
        --program trace_owner_tests --log "$out/owner-$policy.log"
done
step() {
    local name="$1"
    shift
    python3 "os/scripts/$1-gateway-policies.py" "${@:2}" 2>&1 | tee "$out/$name.log"
}
step pilot compare --quick --jobs 1 --seed 202612 --out "$out/quick"
python3 os/tests/gateway_policy_analysis.py --pilot "$out/quick" -v 2>&1 | tee "$out/analysis-tests.log"
step pilot-replay verify "$out/quick" --source-dir .
if [[ "$stage" == full ]]; then
    step matrix compare --runs 10 --jobs 1 --seed 202612 --pilot "$out/quick" --out "$out/formal"
    step charts plot "$out/formal"
    step replay verify "$out/formal" --figures --source-dir .
    step control compare --control --jobs 1 --seed 202612 --out "$out/control"
    step observation verify "$out/quick" --control "$out/control" --source-dir .
else
    step charts plot "$out/quick"
    step replay verify "$out/quick" --figures --source-dir .
fi
echo "Verified legacy and gateway regression ($stage) in $out"
