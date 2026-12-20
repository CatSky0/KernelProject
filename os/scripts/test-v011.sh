#!/usr/bin/env bash
# All modes share the easy-fs image. Build/run them serially.
set -euo pipefail
cd "$(dirname "$0")/../.."
logs=${1:-$(mktemp -d)}
mkdir -p "$logs"
logs=$(cd "$logs" && pwd)
export PYTHONDONTWRITEBYTECODE=1
echo "v0.11.0 logs in $logs"
bash os/scripts/test-v070.sh "$logs/v070"
bash os/scripts/test-wait.sh "$logs/wait"
for analysis in query_return_analysis wait_wake_summary; do
    python3 "os/tests/$analysis.py" 2>&1 | tee "$logs/$analysis.log"
done
for policy in rr mlfq mlfq-runtime mlfq-aging; do
    for trace in 0 1; do
        flags=()
        if [[ $trace == 1 ]]; then flags+=(--trace); fi
        # Existing base and wait tests already built these kernels.
        python3 os/scripts/test-shell.py --sched "$policy" "${flags[@]}" \
            --log "$logs/shell-$policy-$trace.log"
    done
    for scenario in normal burst; do
        dest="$logs/$policy-$scenario"
        mkdir -p "$dest"
        python3 os/scripts/run-baseline.py --sched "$policy" --trace --program "gateway_$scenario" \
            --log "$dest/serial.log"
        python3 os/scripts/gateway-analysis.py "$dest/serial.log" "$scenario" "$dest"
    done
done
# Keep plan.json, run.json and raw logs together so the analysis is replayable.
bench="$logs/bench"
if [[ -e "$bench" ]]; then
    bench=$(mktemp -d "$logs/bench-XXXXXXXX")
fi
python3 os/scripts/run-benchmarks.py --quick --policy rr mlfq-aging --scenario mixed \
    --jobs 1 --out "$bench"
python3 os/scripts/analyze-benchmarks.py "$bench"
python3 - "$bench/processed/summary.json" <<'PY'
import json
from pathlib import Path
import sys

summary = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
observed = sorted((r["scene"], r["policy"], r["mode"], r["repeat"], r["status"])
                  for r in summary["runs"])
expected = [("mixed", p, "trace-on", 1, "success") for p in ("mlfq-aging", "rr")]
if summary["status_counts"] != {"success": 2} or observed != expected:
    raise SystemExit(f"Unexpected mixed benchmark results: {observed}")
print(f"PASS mixed analysis: rr + mlfq-aging ({sys.argv[1]})")
PY
echo "PASS v0.11.0"
