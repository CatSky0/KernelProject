#!/usr/bin/env bash
# Source checkout: build on demand. Release archive: use the tested guest files.
set -euo pipefail
cd "$(dirname "$0")"
policy=${1:-mlfq-aging}
case "$policy" in
    rr|mlfq|mlfq-runtime|mlfq-aging) ;;
    *) echo "Usage: bash run-demo.sh [rr|mlfq|mlfq-runtime|mlfq-aging]" >&2; exit 2 ;;
esac
if ! command -v qemu-system-riscv64 >/dev/null; then
    echo "需要 qemu-system-riscv64。请在已安装 QEMU RISC-V 的 WSL2/Linux 终端运行。" >&2
    exit 1
fi
if [[ ! -f demo-bin/"$policy".elf || ! -f demo-bin/initproc.img ]]; then
    exec make demo DEMO_SCHED="$policy"
fi
echo "KernelProject v0.11.0  |  $policy  |  snapshot  |  Ctrl+A then x to exit"
exec qemu-system-riscv64 -machine virt -m 128M -smp 1 -nographic -bios default \
    -kernel "demo-bin/$policy.elf" -global virtio-mmio.force-legacy=true \
    -drive file=demo-bin/initproc.img,if=none,format=raw,id=x0 \
    -device virtio-blk-device,drive=x0,bus=virtio-mmio-bus.0 \
    -icount shift=3,align=off,sleep=off -snapshot
