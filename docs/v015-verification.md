# KernelProject v0.15.0 验收与复现

开发基线为完整 v0.14.0 源码包，SHA-256 为 `f214116a5123877e25b161c832d934e5a0c3d19252efcdb342f0b0e4235b2188`。本机仓库标签 v0.14.0 指向 `3b1b6185d022a91bb9bc52d00b97cf9bf2b8781f`。在独立目录开发。正式实验的构建源码指纹为 `c9b8780c5ef4f28b7f4c8844600a51fc4acb4d481423bb07fb98053dac165aed`。指纹覆盖四个构建子工程和根工具链配置。根说明与 docs 放在源码归档内，可独立更新说明。

| 工作 | 修改位置与实测 |
|---|---|
| Pipe 和用户态接口 | `os/src/fs/{pipe,ring}.rs`、共享 ABI、文件系统 syscall、用户 syscall。环形队列主机单测通过，六种调度配置的跨页、大于容量、EOF、方向错误、错误地址、断管、满写、空读、多读写者、fork 和 exec 验证通过。刻意制造的来宾非法指令触发写端回收 |
| 调度与内核资源 | `os/src/task/`、`os/src/mm/`、`os/src/trace/`。阻塞和唤醒预算字段逐对比较，阻塞期间无 RUN。每种配置的功能追踪中 46 次读阻塞和 4 次写阻塞全部恢复，两条流中不存在重复 wake。源码中保留睡眠、子进程 wait 和 WFI 路径；v0.14.0 quick 组重新通过 |
| 描述符和页框 | `resource_tests` 触发并恢复 32 条管道的准入上限，重复 96 轮资源创建与回收。`zombie_probe` 两版实际测量，待回收进程额外保留 7 → 2 页。细节见 [资源管理](resource-management.md) |
| 追踪与宿主诊断 | KTRACE v3 明确区分 IPC 事件。每种配置的七种损坏日志变体都被宿主拒绝。旧解析器语义通过 v0.12.1 80 次、v0.13.0 80 次和 v0.14.0 40 次历史数据离线复算。旧版完整数据沿用原档案 |
| 新工作负载 | `user/src/ipc_gateway.rs` 四个入口，`os/scripts/ipc-experiment.py` 采集、分析和图表。试跑 8/8，正式 40/40，原始数据复算一致，960 条记录通过校验。详见 [网关对照](gateway-ipc-evaluation.md) |
| Shell | `ipc_demo` 实际输出生产、消费与 EOF，`resources` 提供资源快照，`ps` 和 `sched` 显示管道等待与计数；旧 Shell、文件系统和调度回归通过 |

两类调度对照的数据各自独立。正式网关脚本保持原先调度参数，三个策略的调度器基础数据结构延续前版。能用作 v1.0.0 系统集成的候选功能版本，后续仍建议独立复核实机、应用死锁边界和更广泛的输入。Pipe 接口具备有界单核阻塞字节流语义，详见 [管道定义](ipc.md)。

## 启动和验证

Windows 在已配置 RustOS 的设备解压后双击 `start-demo.cmd`。在 WSL/Linux 源码根目录运行 `bash run-demo.sh`，看到 `kp[/] >>` 即可使用 `ipc_demo`、`pipe_tests`、`resources` 和 `sched`。演示开预算到期模式使用 `make demo DEMO_SCHED=mlfq-aging DEADLINE_PREEMPT=1`。普通内核默认 RR，预算到期默认关闭。

环境需要 Rustup、GNU Make、QEMU RISC-V、Python 3.11+、unzip 与 GNU readelf。从 WSL2/Linux 的源码根目录运行以下命令。

```bash
rustup toolchain install 1.100.1 --profile minimal --target riscv64gc-unknown-none-elf
python3 -m venv "$HOME/.venvs/kp015"
source "$HOME/.venvs/kp015/bin/activate"
python3 -m pip install -r os/scripts/requirements-benchmarks.txt
bash os/scripts/test-v015.sh "$(mktemp -d)" quick

out=$(mktemp -d)
bash os/scripts/test-v015.sh "$out" full
python3 os/scripts/ipc-experiment.py verify "$out/quick" --source-dir .
python3 os/scripts/ipc-experiment.py verify "$out/formal" --source-dir .
```

如需在同一轮复测 v0.14.0 的僵尸页框占用，给 full 命令附上基线 ZIP 路径作为第三个参数。full 包含资源探针与图表，读取 `memory/{sections,boot-profiles}.csv`、`formal/figures/`。先复制整个正式目录到临时目录再运行绘图，绘图会写文件。

```bash
copy=$(mktemp -d)/formal
cp -r "$out/formal" "$copy"
python3 os/scripts/ipc-experiment.py plot "$copy"
```

每次正式运行的串口和身份记录位于 `formal/raw/<id>/`，计划包含构建命令、虚拟机参数、工作量、随机种子和各构建指纹。`formal/processed/failures.csv` 记录未通过的样本。验证器检查日志 SHA-256、任务生命周期、记录顺序、校验、每次真实读写与唤醒及源码指纹。最终 8 个试跑、40 个正式样本均通过。开发中早期构建与负向调试另有日志，不属于正式样本。交付为单一源码 ZIP，完整采集记录在项目实施目录中保留，可按上述命令生成自己的结果目录。

源码许可与已有版权信息保留。设计和报告沿用 CC BY-SA 4.0。
