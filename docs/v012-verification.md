# v0.12.0 工程验收与复现

这份记录配套 `KernelProject-v0.12.0-source.zip` 和 `KernelProject-v0.12.0-results.zip`。前者解压到 `KernelProject-v0.12.0/`，后者解压到 `KernelProject-v0.12.0-results/`。两个目录平级。结论、方法和扩展方案见[性能报告](gateway-policy-comparison.md)。

## 1　来源、复用和工程边界

本轮工作区未取得指定名称的 v0.11.0.zip，改用团队本地 Git 仓库中正式标签 v0.11.0 所指提交 `a7a4f9786ad673ff6de06d507f4992fda16ea344` 的 Git 归档，核对其与远端正式标签指向一致。保留基线全部 173 个文件的路径。未向 GitHub 写入、推送或创建标签。

| 审查位置 | 结论与处置 |
|---|---|
| `os/src/scheduler/`、`task/`、`timer.rs`、`benchmark.rs` | 原有四策略、时间片、老化、调度入口、周期时钟、阻塞 wait 和早期基准均保留。逐字节核对 scheduler、timer、benchmark、task/manager 与基线一致。新增统计仅涉及 task/monitor 与 trace 捕获边界 |
| `os/src/trace/` 和 `os/scripts/analyze-trace.py` | 复用 v1 事件、会话检查、生命周期重建与导出。额外统计在冻结后、KTRACE BEGIN 行之前单独输出，事件格式不变 |
| `run-baseline.py`、`run-benchmarks.py`、`analyze-benchmarks.py`、`benchmark_common.py` | 复用串口驱动、构建镜像、源码指纹、完整性和成功退出检查。正式基线已共用 SHELL_READY 与 SHELL_RESULT，兼容 `>>` 和 `kp[/] >>`。v0.11.0 回归包含 mixed 测试的实际分析 |
| `compare-aging.py`、`gateway-analysis.py`、`analyze-query-return.py` | 参考历史实验编排，复用独立闭式校验、追踪分析及父进程状态分段。查询关联增加场景参数，保持旧调用默认突发场景 |
| `user/src/gateway.rs`、`user/src/bin/gateway_{normal,burst}.rs` 与 Shell | `user/src/` 与基线逐字节相同。保留网关参数、发出和回收逻辑、预览与旧交互。版本号来自 Cargo 清单，锁文件同步更新 |
| `docs/gateway-aging.md`、`query-return-stage1.md`、`v011-shell.md`、`v011-verification.md`、`source-attribution.md` | 历史结果保留原解释，另写本轮报告，注明基线、AI 辅助与许可 |

先核对已有计数再增加观测。原累计峰值和 KTRACE v1 不能还原某次捕获的最大超额。`GATEWAY_STATS=1` 必须与 `TRACE=1` 一起使用，独立的 `-gateway` 构建目录避免覆盖普通追踪内核。`GWEVAL` 记录策略、会话、Aging 配置、两个唤醒开关和时钟间隔。`GWEXCESS` 只在累计用时策略上输出各队列耗尽次数、超额总量和峰值。没有给调度热路径增加读钟、日志或新判断。单核会话快照只隔离统计数组，捕获期间该数组反映会话内计数，结束再合并。采集对照见报告第 6 节。

`run-demo.sh` 在没有预编译演示镜像时从源码构建。Windows 的非登录 WSL 进程可能缺少 Cargo 的 PATH，现仅在找不到 Cargo 时尝试 Rustup 默认目录。原 `start-demo.cmd` 保留，默认面向 RustOS 发行版。正式矩阵走 Make 与 QEMU，未调用演示脚本。

## 2　实际验证记录

采集环境为 WSL2、Rust/Cargo 1.100.1、`riscv64gc-unknown-none-elf`、GNU Make 4.3、Python 3.12.3、Matplotlib 3.11.2、QEMU 8.2.2 和 OpenSBI v1.3。记录见 `formal/environment.json`、`formal/plan.json`、`matplotlib.txt` 及各次 `run.json`。启动时间戳为 UTC，性能表使用客体虚拟时钟。

| 已执行项目 | 实测与证据（路径相对结果包） |
|---|---|
| Rust 宿主策略测试 | 4 + 5 + 5 + 15 = 29 项通过。`regression/v070/regression/*-policy.log` |
| 历史 Python 单测 | 12 + 10 + 9 + 5 = 36 项通过，含提示符兼容。`regression.log` |
| 完整 v0.11.0 回归 | `test-v011.sh` 返回成功。17 次策略/基线、8 次追踪、4 次 wait、8 次 Shell、8 次网关和 2 次 mixed 共 47 次 QEMU 启动。四策略 wait 各验证 3 条阻塞至回收链，两组 mixed 均由分析器判定 success |
| 新增 Python 测试 | 9 项通过，含真实试跑日志的两组变异测试。`analysis-tests.log` 中的 incomplete 为故意破坏的副本 |
| 额外命令行拒绝测试 | 在临时副本中截断一个日志并同步摘要，另一个只改字节。分析进程退出 1，记录两条原因，所有副本原样保留。非空输出路径被拒绝，退出 2。见 `audit.log` |
| 历史数据兼容 | 8 份 v0.11.0 网关串口记录独立回放成功。见 `history/` 和 `legacy.log`。其构建元数据不齐全，未纳入正式统计 |
| 现场入口 | WSL 通过 `run-demo.sh` 串口测试。Windows 下在全新副本实际执行 `start-demo.cmd`，从源码编译，进入 v0.12.0、执行 `sched`、返回提示符并正常退出。见 `launcher.log` 和 `win-demo.log`。未测试不同 Windows 主机或手工双击窗口外观 |
| 离线一致性 | 从计划和 raw 在临时目录重建 80 次派生结果，逐文件 SHA-256 一致。核验 10 对 PNG/SVG、SVG 结构、文件哈希以及 145 行绘图输入。见 `replay.log` |

| 矩阵 | 计划 | 成功 | 失败 | 有效 | 汇总入口 |
|---|---:|---:|---:|---:|---|
| 快速试跑 | 8 | 8 | 0 | 8 | `quick/processed/summary.json` |
| 第一阶段正式 | 80 | 80 | 0 | 80 | `formal/processed/summary.json` |
| 关闭新增观测的对照 | 8 | 8 | 0 | 8 | `control/processed/summary.json` |

每次正式启动都含 35 个任务生命周期、24 条查询、6 个后台任务、4 个批处理和 4 轮。合计 2,800 条任务、1,920 条查询、320 轮。KTRACE 每次保存 517–672 条事件，容量 8,192，没有丢失。每次 24 条查询的 RUN 均与至少一个已开始且未退出的后台任务生命周期重叠，这是单核交错执行。所有固定观察窗口都在 END 前结束。三个矩阵均保留 `processed/failures.csv`，本次只有表头。

## 3　每次实验如何验收

1. 固定种子 202612，单作业。在每个区组中打乱场景与策略的笛卡尔积。启动前写 `plan.json`，为所有运行预建有编号的目录与待执行状态。未设置自动重试或替换样本。正式采集前复算试跑，核对源码、工具、负载、镜像、内核和参数。验收凭据见 `formal/pilot-accepted.json`。
2. 只用 `make fs-img` 构造基盘，按策略构建四个不同 ELF。构建参数为 `SCHED=<策略> TRACE=1 BENCH=0 AGING_MS=200 WAIT_WAKE_PRIORITY=0 WAIT_WAKE_Q0_DEMOTION=0 ICOUNT=1 SNAPSHOT=1 GATEWAY_STATS=1 INIT=initproc`，并清空 TARGET_SUFFIX。启动命令与 Make 展开结果逐参数比对。独立 QEMU、`-machine virt -smp 1 -m 128M -bios default -icount shift=3,align=off,sleep=off -snapshot`。启动前核对 ELF 与磁盘，返回后复核磁盘。
3. 交叉核对 OpenSBI、页表自检、内核版本与策略、Shell 配置及实际程序、GWEVAL、KTRACE 元数据、成功标记、退出码和返回提示符。只接收正式命令，拒绝空格形式的 Shell 预览。对串口原始字节重新计算 SHA-256。
4. 检查单会话、序号、边界、溢出、事件顺序与区间。独立推导每个任务的校验和，核对任务身份、各类编号、进度检查点、回收者、查询发出到结果标记、轮间屏障、父进程状态区间、重叠和固定窗口。检查各次 35 个 CREATE/EXIT/REAP，派发与停止成对，阻塞与唤醒计数相符。
5. 单次失败保留 `raw/<id>/` 和原因。处理器以非零状态退出，失败列表写入 `processed/failures.csv` 及 `summary.json`，制图拒绝不完整矩阵。构建阶段失败见 `build/` 和相应的错误输出。修复后应另开目录并保留原记录。

### 本次采集的 SHA-256

`source_sha256` 由 `benchmark_common.py` 对四个子工程和 `rust-toolchain.toml` 的相对路径及内容计算，排除 target、缓存和 Git。根目录说明、演示启动脚本与 docs 不在该指纹范围内。完整归档另有独立清单和摘要。ELF 含调试信息，在不同构建目录重建可能影响字节哈希。要在同一轮试跑与正式采集间保持构建环境和路径不变。

| 对象 | SHA-256 |
|---|---|
| 源码指纹 | `f5085f87992249bbc1296c23c78806bedf4a84e80255201c3fcbfa82f349be9b` |
| user/src/gateway.rs | `8aba123303fa6d4af19f831afd9d8d25c1b4744d8a5e185d805ae9d53cf94d4f` |
| initproc.img | `cb4e17b9d7a5d253783fb1d32c3a15af90629b116ed8e78b867ee7c875dfd8c5` |
| rr | `0eccfc1e5ee35c8a22ac93b472210bb3bc1dffa19a31e5dcdcd2d0e8c564ea62` |
| mlfq | `e80cc31cc8499885fc00e21d19e5776820e77883507d1bd3edfec1e8f3f79801` |
| mlfq-runtime | `44c32c99a21482f0989925ae4696756a4da4ab1d33837108eb1b0fded5d480e3` |
| mlfq-aging | `c61b2f5f8b78c49cfb6dc5ce470ca5c7dd83c749521c4a653a639b74b9da2780` |

## 4　从交付包离线复核

在两个 ZIP 所在位置用 WSL2/Linux 执行。先准备 Python 3.11+ 和 unzip。核验原始数据与现有图表只依赖 Python 标准库。归档旁的两个文件清单与 SHA256SUMS 放在同一目录。`verify` 用临时目录重建数据。`--control` 还会生成对照 CSV，以下操作使用副本。

```bash
set -euo pipefail
sha256sum -c KernelProject-v0.12.0-SHA256SUMS.txt
work=$(mktemp -d)
unzip -q KernelProject-v0.12.0-source.zip -d "$work"
unzip -q KernelProject-v0.12.0-results.zip -d "$work"
cd "$work/KernelProject-v0.12.0"
export PYTHONDONTWRITEBYTECODE=1
r="$work/KernelProject-v0.12.0-results"
python3 os/scripts/verify-gateway-policies.py "$r/formal" --figures
cp -r "$r/control" "$work/control-copy"
python3 os/scripts/verify-gateway-policies.py "$r/quick" --control "$work/control-copy"
cmp "$r/control/observation.csv" "$work/control-copy/observation.csv"
python3 os/tests/gateway_policy_analysis.py --pilot "$r/quick" -v
python3 os/scripts/analyze-gateway-policies.py "$r/history/raw" --legacy-out "$work/history-replay"
cmp "$r/history/historical-only.csv" "$work/history-replay/historical-only.csv"
```

`--legacy-out` 接收旧版验证目录中 `<策略>-<场景>/serial.log` 的 8 份原始串口，输出到全新路径。缺少本版观测的数据留空。旧版 benchmark 继续走 `analyze-benchmarks.py`。用原打包环境中的 Python 3.12.3 可最大限度避免浮点序列化版本差异。

## 5　在 WSL2 重新编译与采集

以下从源码根目录运行。Ubuntu 需要 GNU Make、C 链接工具、Rustup、Git、QEMU RISC-V、Python 3.11+ 和 venv。首次安装依赖需要可用的网络或现有离线缓存。其余步骤在 WSL 的 Linux 文件系统中执行。先按需安装系统依赖。

```bash
sudo apt-get update
sudo apt-get install -y build-essential git qemu-system-misc python3 python3-venv unzip
```

已安装 Rustup 后，运行下列命令。一键脚本也会执行 v0.11.0 全套回归，建议预留足够的编译空间。

```bash
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
export PYTHONDONTWRITEBYTECODE=1
rustup toolchain install 1.100.1 --profile minimal --target riscv64gc-unknown-none-elf
rustc --version
qemu-system-riscv64 --version
python3 -m venv "$HOME/.venvs/kp012"
source "$HOME/.venvs/kp012/bin/activate"
python3 -m pip install -r os/scripts/requirements-benchmarks.txt 'matplotlib==3.11.2'
out=$(mktemp -d)
bash os/scripts/test-v012.sh "$out" full
printf 'Results in %s\n' "$out"
```

只做快速验证时另跑 `bash os/scripts/test-v012.sh "$(mktemp -d)" quick`。保持镜像构建串行，不要在同一份源码并发运行其他 Make 或实验命令。若仅需手工操作各个步骤，使用下面的独立目录。

```bash
set -euo pipefail
exp=$(mktemp -d)
python3 os/scripts/compare-gateway-policies.py --quick --jobs 1 --seed 202612 --out "$exp/quick"
python3 os/tests/gateway_policy_analysis.py --pilot "$exp/quick" -v
python3 os/scripts/verify-gateway-policies.py "$exp/quick"
python3 os/scripts/compare-gateway-policies.py --runs 10 --jobs 1 --seed 202612 \
  --pilot "$exp/quick" --out "$exp/formal"
python3 os/scripts/analyze-gateway-policies.py "$exp/formal"
python3 os/scripts/plot-gateway-policies.py "$exp/formal"
python3 os/scripts/verify-gateway-policies.py "$exp/formal" --figures
python3 os/scripts/compare-gateway-policies.py --control --jobs 1 --seed 202612 --out "$exp/control"
python3 os/scripts/verify-gateway-policies.py "$exp/quick" --control "$exp/control"
```

省略 `--pilot` 时，正式命令会先将试跑放到输出中的独立 `pilot/`，验收通过才启动正式矩阵。只调试部分组合可用以下命令，子集与完整正式结果分开保存。

```bash
python3 os/scripts/compare-gateway-policies.py --quick --policy rr mlfq-aging \
  --scenario burst --jobs 1 --seed 202612 --out "$(mktemp -d)"
```

## 6　如何从图追到日志

- `formal/figures/manifest.json` 记录图表及依赖文件摘要。`inputs.csv` 的每行含图名、指标、数值和启动编号。图 01–07 比较首次派发及首次 READY、返回均值和中位、尾部、后台等待、进度、整批时间与调度计数。图 08 按轮，图 09 是一次真实调度时间线，图 10 的横纵坐标分别取组内中位数。
- `formal/processed/runs.csv` 每次启动一行。`summary.csv`、`counts.csv` 和 `summary.json` 给出总体统计与不同轨迹数，`rounds.csv`、`round-summary.csv` 保留分轮结果。`tasks.csv` 与 `queries.csv` 是逐任务和逐查询数据。`queues.csv`、`intervals.csv`、`coordinator.csv` 用于分析抢占、派发和回收等待。
- `formal/processed/runs/<id>/events.csv` 对应单次捕获事件，`timeline.txt` 对应事件顺序。使用查询序号列与时间戳回查 `formal/raw/<id>/serial.log`。正式串口原字节和元数据不经过路径替换。`run.json` 中有串口和二进制摘要、构建及启动命令。主机总日志仅将本机工作目录前缀缩写为 `<results>` 或 `<workspace>`。旧版回归目录的四个宿主测试可执行文件不随包分发，已保留其日志。
- `analyze-gateway-policies.py` 和 `plot-gateway-policies.py` 会重建传入目录的派生文件。对归档复算时建议只复制 `plan.json` 与 `raw/` 到新目录，再在那里运行分析、绘图和校验。不同绘图库或字体可能改变图片字节，数据应先比对 `inputs.csv`。不要把不同版本或构建环境的记录合并。

本文采用 CC BY-SA 4.0。
