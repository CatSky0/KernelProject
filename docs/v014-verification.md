# KernelProject v0.14.0 验收与复现

基线是团队正式提交 `eebf369ead77ed0ddfeccc83e886244c170c99d9`。本地 Git 中的正式提交与此前 v0.13.0 交付源码的唯一内容差异为旧性能文档中的一处行尾空白。本次从提交导出，保留其空白修正。核心设计、API 和追踪事件见[阻塞休眠和周期任务](sleep.md)。

## 验收范围

| 检查 | 实测结果 | 证据路径 |
|---|---|---|
| 基础单测 | 6 项定时队列、时基换算和比较器测试，1 项追踪所有者计数恢复测试 | `sleep-core.log`、`trace-owner-unit.log` |
| 历史核心回归 | 29 项 Rust 策略单测和 36 项历史 Python 测试通过。`test-v011.sh` 的 47 次 QEMU 运行通过，含 Shell、阻塞 wait、四策略旧网关和两次混合基准 | `legacy/`、`legacy.log` |
| 六种配置的休眠验证 | 全部通过。每个启动确认 25 对阻塞及唤醒、31 次 WFI 返回和 24 次仅休眠到期事件，包含所有用户任务阻塞后复苏。断言相同截止时间的两个任务同次唤醒、睡眠期间无 RUN、保存的预算一致。累计记账策略下频繁休眠的 worker 仍按消耗预算触发降级 | `sleep-qemu/`、`sleep-qemu.log` |
| 旧用户态 sleep 接口 | `sleep_simple` 与 30 个子进程的 `forktest2` 通过 | `sleep-qemu/sleep_simple.log`、`sleep-qemu/forktest2.log` |
| 三类事件同到期 | 测试专用内核将周期、运行预算和已入队的睡眠任务对齐到同一硬件时基，QEMU 真实处理中断。`triple=1`，验证睡眠唤醒与当前任务预算耗尽抢占。正式二进制不含此测试开关 | `sleep-qemu/tie.log` |
| 开启预算到期模式后的专项回归 | 累计 CPU 记账回归通过。Aging 压力测试中 384 个前台任务全部退出并回收，后台实际发生 5 次提升 | `sleep-qemu/mlfq-runtime-test.log`、`sleep-qemu/mlfq-aging-test.log` |
| v0.13 网关兼容 | 对现有 normal / burst 在 Runtime、Aging 的两种时间模式共跑 8 次，通过并严格复算 | `gateway-compat/`、`gateway-compat.log` |
| 历史数据复算 | 用 v0.14.0 宿主解析器重新验证 v0.12.1、v0.13.0 各 80 份原始日志和对应源码指纹 | `historical-replay.log` |
| 周期实验 | 8 次试跑及 40 次正式采集全通过，正式共 480 个执行实例，0 失败。三组图输出 PNG 和 SVG | `quick/`、`formal/` |
| 交付空白检查 | 对正式基线与最终源码运行 `git diff --check` 通过 | `diff-check.log` |

调试预跑中，8,192 条容量不足以追踪一个 B 场景轮询样本，保留了其 1,871 条丢失的日志。新工作负载改用 32,768 容量后再开展正式试跑，采集中的最大记录数为 10,054 条，40 次正式记录均无丢失。预检另保留两份脚本调试失败记录。成功样本和这几次预检分目录保存。

## 正式对照

同一份 v0.14.0 源码，同一份只读初始镜像，两个 Aging 内核分别使用周期模式和预算到期模式。两种休眠算法通过不同的来宾命令选择，计算、释放计划和校验和一致。每次 QEMU 独立启动并使用快照。本轮环境为 WSL2、QEMU 8.2.2、OpenSBI v1.3、Rust 1.100.1、virt 单核 128 MiB、10 MHz 时基、100 Hz 周期中断、`-icount shift=3,align=off,sleep=off` 和固定种子 202614。每组的 5 个启动用于描述固定虚拟环境。派发、READY、抢占及阻塞事件的顺序在 8 个配置中的 7 个各只有一种，B 轮询到期模式有两种。数据用于复现和机制对照，外推需要更多输入。

下表各格是 5 次启动各自算出指标后的中位数。P95 在每次启动的 8 个（A）或 16 个（B）执行实例上用 0.95×(n−1) 线性插值。

| 场景 / 定时模式 | 等待阶段 yield | 等待阶段任务 CPU（ms） | 完成 P95（ms） | 200 ms 窗口后台记录 |
|---|---:|---:|---:|---:|
| A / 周期 | 1,918 → 0 | 16.015 → 0.082 | 157.31 → 77.71 | 480 → 544 |
| A / 到期 | 1,799 → 0 | 18.032 → 0.099 | 113.17 → 23.33 | 496 → 576 |
| B / 周期 | 2,119 → 0 | 17.733 → 0.148 | 88.58 → 88.57 | 432 → 512 |
| B / 到期 | 3,213 → 0 | 32.019 → 0.189 | 89.50 → 33.00 | 416 → 544 |

方向为轮询到阻塞。阻塞组的 WAIT 到 START 区间仍包括发出系统调用、返回和记录开始前的运行时间，因此其等待阶段任务 CPU 不等于零。真正阻塞的区间内，被休眠任务没有 RUN 区间。WAKE 到再次派发也不算该任务 CPU。

| 场景 / 模式 | 捕获任务切换 | 用户态进入的定时中断 | SBI 定时器设置次数 | 整批完成（ms） |
|---|---:|---:|---:|---:|
| A / 周期 | 1,961 → 52 | 79 → 81 | 79 → 81 | 794.90 → 768.99 |
| A / 到期 | 1,781 → 55 | 104 → 109 | 1,069 → 125 | 796.29 → 769.36 |
| B / 周期 | 2,165 → 55 | 80 → 79 | 80 → 79 | 804.72 → 776.20 |
| B / 到期 | 3,262 → 61 | 110 → 105 | 1,734 → 124 | 824.70 → 776.60 |

捕获任务切换按 DISPATCH 记录中前驱与当前任务身份不同计数。定时次数与 SBI 请求次数采用同一捕获会话范围。本批正式实验一直有业务可执行，无 WFI 等待，空闲恢复的证据见功能测试。到期模式中轮询引发的频繁让出会改变预算到期候选，使比较器反复重设。计数反映操作频率，未测量独立的调度器 CPU 运行时间，也未测量实机延迟或能耗。

### 为什么 B 场景周期模式的 P95 基本持平

所有 185 个实际阻塞样本的定时 READY 迟延都是约 0.5–0.6 µs，另有 55 个周期模式的等待请求提交时已到截止，按接口立即返回。只对有实质阻塞的样本计算唤醒迟延。在 `b-block-periodic-r01` 中，worker 3 的首个实例在 202700 µs 到期、202700.5 µs READY，292126.7 µs 才恢复运行，最终延迟约 90.09 ms。这说明案例中的慢点主要位于就绪队列。仅睡眠事件到期时，当前运行任务沿用现有抢占规则。开启预算到期抢占之后，同一编号的执行实例完成延迟约 33.53 ms，实际计划原点和执行轨迹有所变化。

前台完成、最大漂移、后台最长 READY 等其他数值保存在 `formal/processed/summary.csv`，完整计划、各实例的实际 READY、计算起止、轮询计数等见 `formal/processed/jobs.csv`。周期任务的绝对释放计划保持 40 ms 间隔，漂移指标是开始时刻相对计划的变化。A 场景周期组的最大绝对漂移约 80 ms，两种休眠接近。到期模式下 A、B 两个场景的漂移在阻塞组较小。后台窗口进度提高，周期模式最长 READY 等待仍约 210 ms。

## 复现

Windows 可解压源码并双击 `start-demo.cmd`。在 WSL/Linux 也可运行 `bash run-demo.sh`。运行后用 `info` 或 `sched` 核对模式，在 `ps` 里查看阻塞原因。预算到期模式从源码根目录执行 `make demo DEMO_SCHED=mlfq-aging DEADLINE_PREEMPT=1`。

在 WSL2/Linux 源码根目录，准备 Rustup、GNU Make、QEMU RISC-V、Python 3.11+，以及 `os/scripts/requirements-benchmarks.txt` 中的绘图依赖。安装与重跑命令如下。

```bash
rustup toolchain install 1.100.1 --profile minimal --target riscv64gc-unknown-none-elf
python3 -m venv "$HOME/.venvs/kp014"
source "$HOME/.venvs/kp014/bin/activate"
python3 -m pip install -r os/scripts/requirements-benchmarks.txt
out=$(mktemp -d)
bash os/scripts/test-v014.sh "$out" full
```

将 `full` 换成 `quick` 可执行历史回归、功能测试、8 组试跑与复算。若只需要复核已交付数据，把源码和结果 ZIP 放在同一父目录解压并按下列命令运行。复算不需要 QEMU。

```bash
cd KernelProject-v0.14.0
export PYTHONDONTWRITEBYTECODE=1
r=../KernelProject-v0.14.0-results
python3 os/scripts/periodic-experiment.py verify "$r/quick" --source-dir .
python3 os/scripts/periodic-experiment.py verify "$r/formal" --source-dir .
(cd "$r/binaries" && sha256sum -c SHA256SUMS.txt)
```

`formal/plan.json` 包含采集参数、源码指纹和二进制摘要，`raw/<id>/` 包含每次开机的串口与元数据。统一的失败记录在各矩阵 `processed/failures.csv`。如需重新制图，先复制整个 formal 目录到临时目录，再对副本运行 `python3 os/scripts/periodic-experiment.py plot "$copy"`。在相同绘图环境可按 `figures/manifest.json` 核对每张图。

本说明以及新设计文档沿用 CC BY-SA 4.0，源代码和上游版权说明沿用仓库许可证。
