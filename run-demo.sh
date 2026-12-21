#!/usr/bin/env bash
# Source demos build the current checkout, even when old guest binaries exist.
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
# Windows starts WSL with a non-login shell. Rustup may not be on PATH.
if ! command -v cargo >/dev/null; then
    cargo_home=${CARGO_HOME:-"$HOME/.cargo"}
    if [[ -x "$cargo_home/bin/cargo" ]]; then
        export PATH="$cargo_home/bin:$PATH"
    else
        echo "源码演示需要在当前 Linux/WSL 发行版安装 Rustup 和 Cargo。" >&2
        exit 1
    fi
fi
exec make demo DEMO_SCHED="$policy"
