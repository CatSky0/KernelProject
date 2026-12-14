# KernelProject

山东大学「果酱蘸生姜队」的 RISC-V 64 小型操作系统内核。当前源码为 **v0.10.0 阶段二**，基于阶段一提交 `4b072ad` 和 rCore-Tutorial-v3 第六章，使用 Rust 在 QEMU `virt` 单核环境运行。

内核支持用户态 Shell、系统调用、用户地址空间隔离、定时器抢占、fork/exec/wait、PID 回收及 easy-fs 文件系统。调度选项为 RR、整 tick MLFQ、累计用时 MLFQ 和累计用时 MLFQ 加 Aging，默认选择 RR。

## 工程结构

| 路径 | 职责 |
| --- | --- |
| `os/src/scheduler/` | 调度策略接口、RR 和三级 MLFQ |
| `os/src/task/` | 进程控制块、PID、状态转换、就绪队列适配和上下文切换 |
| `os/src/trap/`、`os/src/timer.rs`、`os/src/syscall/` | 陷入、时钟、系统调用与调度入口 |
| `os/src/mm/`、`os/src/fs/`、`os/src/drivers/` | SV39 内存管理、文件访问、VirtIO 块设备 |
| `user/` | 用户库、initproc、Shell 和用户态测试程序 |
| `easy-fs/`、`easy-fs-fuse/` | 文件系统库、宿主机镜像生成器 |
| `os/tests/`、`os/scripts/` | 宿主机策略测试和 QEMU 测试入口 |
| `os/src/trace/` | 四种策略共用的内存追踪、捕获控制和串口导出 |
| `os/src/benchmark.rs`、`user/src/bin/benchmark_tests.rs` | 实验模式中的固定工作量、测量边界和内存计数 |
| `docs/` | [调度架构](docs/scheduler.md)、[MLFQ 设计与验证](docs/mlfq.md)、[累计用时实验](docs/accounting.md)、[代码来源及许可](docs/source-attribution.md) |

## 编译与运行

在 WSL2/Linux 中准备 Rustup、GNU Make、QEMU RISC-V 和 Python 3.8+。根目录的 `rust-toolchain.toml` 固定 Rust 1.100.1 与 `riscv64gc-unknown-none-elf`。下列命令从仓库根目录运行。

```bash
make -C os run SCHED=rr
make -C os run SCHED=mlfq
make -C os run SCHED=mlfq-runtime
make -C os run SCHED=mlfq-aging AGING_MS=200
```

各命令分别启动 QEMU 并打印当前策略。看到 Shell 的 `>>` 后输入 `baseline_tests`，预期输出 `[baseline] ALL PASSED`，退出码为 0，随后返回 Shell。按 Ctrl+A，再按 X 退出 QEMU。

`SCHED=rr` 使用 Cargo 默认策略。`SCHED=mlfq` 使用 v0.3.0 的整 tick 配额。`SCHED=mlfq-runtime` 用 RISC-V 时间计数器扣减实际派发区间。各模式的内核产物位于各自的 `os/target/<模式>/` 目录。用户程序和文件系统镜像共用路径，请顺序构建和测试。

## WSL2 完整验收

```bash
logs=$(mktemp -d)
bash os/scripts/test-v070.sh "$logs"
bash os/scripts/test-wait.sh "$logs/wait"
```

该入口执行 v0.7.0 主机分析测试及原 `test-all.sh` 和 `test-trace.sh`。追踪事件格式、统计口径和单独运行方法见 [调度事件追踪](docs/trace.md)。以下保留原回归的手动命令。

```bash
set -e
test_dir=$(mktemp -d)
rustc --edition 2024 --test os/tests/rr_policy.rs -o "$test_dir/rr-policy"
"$test_dir/rr-policy"
rustc --edition 2024 --test os/tests/mlfq_policy.rs \
  --cfg 'feature="mlfq"' --cfg 'feature="mlfq-test"' -o "$test_dir/mlfq-policy"
"$test_dir/mlfq-policy"
rustc --edition 2024 --test os/tests/runtime_policy.rs \
  --cfg 'feature="mlfq"' --cfg 'feature="mlfq-runtime"' -o "$test_dir/runtime-policy"
"$test_dir/runtime-policy"

for mode in rr mlfq mlfq-runtime; do
  make -C os build SCHED="$mode"
  python3 os/scripts/run-baseline.py --sched "$mode" --log "$test_dir/$mode-qemu.log"
done

make -C os build SCHED=mlfq-test
python3 os/scripts/run-baseline.py --sched mlfq-test --program mlfq_tests \
  --log "$test_dir/mlfq-test-qemu.log"

for mode in mlfq-accounting-test mlfq-runtime-test; do
  make -C os build SCHED="$mode"
  for run in 1 2 3; do
    python3 os/scripts/run-baseline.py --sched "$mode" --program accounting_tests \
      --log "$test_dir/$mode-qemu-$run.log"
  done
done
printf '测试日志目录 %s\n' "$test_dir"
```

对照实验使用相同的计算负载与 QEMU 指令计时参数。测量口径、预期与观测结果见[累计用时实验](docs/accounting.md)。

## 独立实验 Q0 唤醒后降到 Q1

新模式 `WAIT_WAKE_Q0_DEMOTION=1` 默认关闭，须关闭阶段二的 `WAIT_WAKE_PRIORITY` 才能启用。历史轨迹、A/B 结果及复现命令见 [Q0 唤醒降级实验](docs/q0-wake-demotion-experiment.md)。

## v0.10.0 阶段二 Q1 等待唤醒实验

实验仅在 `SCHED=mlfq-aging WAIT_WAKE_PRIORITY=1` 下启用，默认关闭。实测结论、验证和复现命令见 [Q1 子进程唤醒优先实验](docs/wait-wake-stage2.md)。

## v0.9.0 边缘监测网关与 Aging

网关有 `gateway_normal` 和 `gateway_burst` 两种逻辑到达计划。它们执行相同的查询、记录批处理和历史分析，通过追踪导出请求发出、首次获派和结果返回时间。普通内核保留 200 ms 默认 Aging 阈值。四档对照保留相同的调度配额和累计 CPU 记账。

```bash
python3 os/scripts/compare-aging.py --quick --out artifacts/aging-quick
python3 os/scripts/compare-aging.py --runs 10 --jobs 6 --out artifacts/aging-full
```

详见 [网关负载与 Aging 实测](docs/gateway-aging.md)。

## v0.8.0 等待机制对照

普通内核的 `wait` 和 `waitpid` 使用阻塞等待。原 `try_waitpid` 继续报告 `-2` 表示子进程未退出。等待专项覆盖四策略以及真实阻塞与唤醒的串口事件顺序。以下实验从仓库根目录运行，需要 Python 3.11+。

```bash
python3 os/scripts/compare-wait.py --policy mlfq --runs 10 --out artifacts/wait-mlfq
python3 os/scripts/compare-wait.py --runs 10 --jobs 6 --out artifacts/wait-all
```

混合负载归因、等待语义、实测与数据路径参见 [等待路径与性能](docs/wait-performance.md)。

## v0.7.0 调度实验入口与图表

统一实验入口需要 Python 3.11 或更新版本。以下命令运行全矩阵快速验证、生成报告和图表，并验证 PNG/SVG 产物。输出目录请选用尚未使用的路径。

```bash
python3 -m venv .venv-bench
source .venv-bench/bin/activate
python -m pip install -r os/scripts/requirements-benchmarks.txt
out=artifacts/benchmarks-quick
python os/scripts/run-benchmarks.py --quick --out "$out"
python os/scripts/analyze-benchmarks.py "$out"
python os/scripts/plot-benchmarks.py "$out"
python os/tests/benchmark_figures.py "$out"
```

正式矩阵使用 `python os/scripts/run-benchmarks.py --runs 10 --out artifacts/benchmarks`。每轮保留构建与运行配置、内核哈希、原始串口日志及失败原因。各负载参数、统计定义与复现实验步骤详见 [实验平台](docs/benchmarks.md)。本版实测见 [性能分析](docs/performance-analysis.md)，图表说明见 [可视化](docs/visualization.md)。

内核及本阶段代码采用仓库 [GPL-3.0](LICENSE) 许可，第三方组件遵循各自许可。本文及本队新增的设计文字采用 [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)。
