#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export PYTHONDONTWRITEBYTECODE=1
out=$(realpath -m "${1:?usage: bash os/scripts/test-v0151.sh NEW_DIR}")
mkdir -p "$out"
[[ -z $(ls -A "$out") ]] || { echo 'Choose an empty output directory' >&2; exit 2; }
cargo test --manifest-path easy-fs/Cargo.toml | tee "$out/easy-fs.log"
make -C user build > "$out/user-build.log" 2>&1
(cd user && cargo build --release --locked --features release-pressure-test --bin release_tests) \
    >> "$out/user-build.log" 2>&1
mkdir "$out/src" "$out/apps"
release=$PWD/user/target/riscv64gc-unknown-none-elf/release
for app in initproc user_shell baseline_tests release_tests; do
    touch "$out/src/$app.rs"
    ln -s "$release/$app" "$out/apps/$app"
done
python3 - "$out" <<'PY_EOF'
import pathlib
import struct
import sys

root = pathlib.Path(sys.argv[1])
# A standalone RV64 program returning exit status 42. Its first instruction
# spans two pages. The second program header has no bytes to load.
entry, offset = 0x1ffe, 0xffe
code = struct.pack("<III", 0x02A00513, 0x05D00893, 0x00000073)
header = struct.pack("<16sHHIQQQIHHHHHH", b"\x7fELF\x02\x01\x01", 2, 243, 1,
                     entry, 64, 0, 0, 64, 56, 2, 0, 0, 0)
load = struct.pack("<IIQQQQQQ", 1, 5, offset, entry, entry, len(code), len(code), 4096)
for name, size in [("elf_offset", 0), ("elf_invalid", 1)]:
    empty = struct.pack("<IIQQQQQQ", 1, 4, offset, entry + 2, entry + 2, size, 0, 1)
    (root / "src" / (name + ".rs")).touch()
    (root / "apps" / name).write_bytes((header + load + empty).ljust(offset, b"\0") + code)
PY_EOF
(
    cd easy-fs-fuse
    cargo run --release --locked -- -s "$out/src/" -t "$out/apps/" --blocks 4096 --output "$out/pressure.img"
) > "$out/image-build.log" 2>&1
for policy in rr mlfq-aging; do
    deadline=0
    [[ $policy != mlfq-aging ]] || deadline=1
    make -C os kernel RELEASE_PRESSURE_TEST=1 SCHED="$policy" DEADLINE_PREEMPT="$deadline" \
        > "$out/$policy-build.log" 2>&1
    RELEASE_PRESSURE_TEST=1 DEADLINE_PREEMPT="$deadline" FS_IMG="$out/pressure.img" SNAPSHOT=1 \
        python3 os/scripts/run-baseline.py --sched "$policy" --program release_tests --log "$out/$policy.log"
done
