#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
out=$(realpath -m "${1:?new output directory required}")
mkdir -p "$out"
export PYTHONDONTWRITEBYTECODE=1
for item in rr:0 mlfq:0 mlfq-runtime:0 mlfq-runtime:1 mlfq-aging:0 mlfq-aging:1; do
    policy=${item%:*}
    deadline=${item#*:}
    name="$policy-$deadline"
    make -C os build SCHED="$policy" TRACE=1 GATEWAY_STATS=1 DEADLINE_METRICS=1 \
        DEADLINE_PREEMPT="$deadline" SNAPSHOT=1 ICOUNT=1 > "$out/build-$name.log" 2>&1
    GATEWAY_STATS=1 DEADLINE_METRICS=1 DEADLINE_PREEMPT="$deadline" SNAPSHOT=1 \
        python3 os/scripts/run-baseline.py --trace --sched "$policy" --program sleep_tests \
        --log "$out/$name.log"
    python3 os/scripts/check-sleep-trace.py "$out/$name.log"
    if [[ "$name" == rr-0 ]]; then
        for program in sleep_simple forktest2; do
            GATEWAY_STATS=1 DEADLINE_METRICS=1 SNAPSHOT=1 \
                python3 os/scripts/run-baseline.py --trace --sched "$policy" --program "$program" \
                --log "$out/$program.log"
        done
    fi
done
common=(SCHED=mlfq-aging TRACE=1 GATEWAY_STATS=1 DEADLINE_METRICS=1 DEADLINE_PREEMPT=1 SNAPSHOT=1 ICOUNT=1)
make -C os build "${common[@]}" SLEEP_TEST_ALIGN=1 > "$out/build-tie.log" 2>&1
SLEEP_TEST_ALIGN=1 GATEWAY_STATS=1 DEADLINE_METRICS=1 DEADLINE_PREEMPT=1 SNAPSHOT=1 \
    python3 os/scripts/run-baseline.py --trace --sched mlfq-aging --program sleep_align_tests --log "$out/tie.log"
python3 os/scripts/check-sleep-trace.py "$out/tie.log" --tie
for case in mlfq-runtime-test:accounting_tests mlfq-aging-test:starvation_tests; do
    policy=${case%:*}
    program=${case#*:}
    make -C os build SCHED="$policy" TRACE=1 DEADLINE_PREEMPT=1 ICOUNT=1 SNAPSHOT=1 > "$out/build-$policy.log" 2>&1
    DEADLINE_PREEMPT=1 SNAPSHOT=1 python3 os/scripts/run-baseline.py \
        --trace --sched "$policy" --program "$program" --log "$out/$policy.log"
    if [[ "$program" == starvation_tests ]]; then
        python3 os/scripts/analyze-trace.py "$out/$policy.log" --out "$out/$policy"
    fi
done
