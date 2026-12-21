# KernelProject v0.12.1 修订与验收

本版从 v0.12.0 完整源码包开发。基线 ZIP 的 SHA-256 为 `647d4add5e1e5da123e733cac2abc0e836f6e7a3e8a157c2893481c00f75c373`。v0.12.1 使用独立目录重新编译和采集。正式实验的内核、用户库及客体启动横幅均标为 v0.12.1。

## 启动

Windows 解压源码包，打开 `KernelProject-v0.12.1` 目录，双击 `start-demo.cmd`。该命令使用团队已配置的 RustOS WSL 发行版。在 WSL2 或 Linux 的源码根目录，执行 `bash run-demo.sh`。首次启动会编译内核、用户程序和文件系统镜像。演示默认 mlfq-aging，`bash run-demo.sh rr` 可切换 RR。见到 `kp[/] >>` 后，输入 `info` 核对版本，输入 `sched` 查看策略。按 Ctrl+A、松开、再按 x 退出。

## 三处修复

| 位置 | 行为和验收 |
|---|---|
| `os/src/task/mod.rs`、`os/src/trace/{buffer,mod}.rs` | 所有者进入统一退出路径后，先结算最后的 CPU 区间，再按稳定的任务身份清除会话和活动标记。普通工作进程退出保留其父进程的会话。未结束的记录直接丢弃，已冻结的记录释放。捕获开始前保存的超额统计用 Option 表示，冻结或提前退出时取出并合并一次。恢复统计时调度器的退出借用已经释放。正常显式结束和释放仍沿用原流程。 |
| `os/scripts/verify-gateway-policies.py` | 新增 `--source-dir DIR`，以采集器相同算法比较源码指纹，同时比对 `user/src/gateway.rs` 的 SHA-256。指定 `--control` 时核对两个计划。一键脚本在试跑、正式矩阵、观测对照验收中启用严格检查。可用旧版源码目录核验旧版数据。文件排序统一使用区分大小写的相对路径组件，在本机 Windows 与 WSL 得到一致指纹。 |
| `run-demo.sh`、`os/scripts/test-shell.py` | 源码演示调用 Make 的 demo 目标，构建当前内核与文件系统。启动测试读取客体内核自身的版本横幅。实测将 v0.11.0 预编译 ELF 和镜像放在测试副本的 `demo-bin/`，通过 Windows `start-demo.cmd` 正常进入 v0.12.1 并执行 `sched`。旧镜像仍保留在原位置。 |

`--source-dir` 的指纹范围是四个构建子工程与根目录 `rust-toolchain.toml`。实验记录使用这个范围。ZIP 旁的文件清单另列 README、根目录演示脚本、文档等全部交付文件的摘要。

## 测试与记录

结果包根目录包含以下记录。

| 项目 | 结果 | 证据 |
|---|---|---|
| 历史回归 | 29 项 Rust 策略测试、36 项 Python 测试、47 次 QEMU 回归通过，含四种策略、Shell 与 mixed 完整分析 | `regression.log`、`regression/` |
| 会话恢复计数 | 宿主 Rust 回归在活动、禁用记录及冻结状态检查快照内容、恢复次数、非所有者、重复释放和再次开始 | `trace-owner-unit.log` |
| 会话持有者退出 | 四策略各启动一个 QEMU，每个启动内测试 5 种组合，检查普通任务退出、持有者以 0 或非零状态提前返回、冻结后退出、同次开机重新开启会话 | `owner-*.log` |
| 异常路径覆盖范围 | 新增客体用例走普通退出和非零退出。已有 wait 回归覆盖用户态异常导致的进程退出。用户态异常走同一个内核退出处理函数，新增用例未单独制造持有者硬件异常 | `regression/wait/`、`os/src/trap/mod.rs`（源码包） |
| 网关分析测试 | 10/10，含源码修改、独立负载摘要不匹配和损坏日志 | `analysis-tests.log` |
| 历史兼容 | 使用 v0.12.1 验证器、v0.12.0 源码与 v0.12.0 正式计划验证 80/80；换成修订源码时正确报错退出。旧试跑日志通过分析测试 | `historical-replay.log`、`mismatch.log`、`historical-tests.log` |
| Windows 演示 | 留有旧镜像的源码副本中，v0.12.1 启动并回到第二个 Shell 提示符 | `win-demo.log` |
| 修订版新实验 | 试跑 8/8，正式 80/80，关闭额外观测对照 8/8。正式实验 0 失败；80 次全量离线复算、10 对 PNG / SVG、145 项图表输入通过核验 | `quick/`、`formal/`、`control/`、`replay.log`、`observation.log` |

## v0.12.1 正式结果摘录

统计口径为先对一次运行内的查询求指标，再取同一配置 10 次启动的中位数。时间均为单核 QEMU 虚拟毫秒。每个配置观察到一条不同的派发路径。调度策略实现、现有网关程序与时间片配额相对 v0.12.0 保持一致。完整数据见 `formal/processed/`。

| 场景 | 策略 | 返回中位 ms | 返回 P95 ms | 后台最长就绪等待 ms |
|---|---|---:|---:|---:|
| 普通 | rr | 118.237 | 119.576 | 55.413 |
| 普通 | mlfq | 6.113 | 124.217 | 220.173 |
| 普通 | mlfq-runtime | 6.168 | 184.216 | 270.170 |
| 普通 | mlfq-aging | 5.874 | 184.228 | 210.018 |
| 突发 | rr | 117.964 | 119.559 | 59.130 |
| 突发 | mlfq | 6.395 | 12.230 | 220.072 |
| 突发 | mlfq-runtime | 95.061 | 189.484 | 270.427 |
| 突发 | mlfq-aging | 95.101 | 189.550 | 210.018 |

**时间片超额的分母**。每次先用各级预算首次耗尽的总超额除以对应的样本数。合并 Q0/Q1/Q2 的平均超额在普通 Runtime、普通 Aging、突发 Runtime、突发 Aging 中依次为 9.296、9.385、9.167、9.326 ms。只选 Q0 时依次为 8.210、8.971、8.339、9.095 ms。RR 与整 tick MLFQ 没有同口径采样。10 ms 为周期 tick 和 Q0 的名义配额。应用端返回延迟及调度器执行成本应分别测量。

## 复核交付包

两个 ZIP 解压到同一父目录，从 `KernelProject-v0.12.1` 源码根目录执行。实验源码指纹为 `e6fde925400353e5ecc89e10dc93bb7f9c7b1c3157fabad2c1304f928e9d5757`。

```bash
r=../KernelProject-v0.12.1-results
python3 os/scripts/verify-gateway-policies.py "$r/formal" --source-dir . --figures
(cd "$r/binaries" && sha256sum -c SHA256SUMS.txt)
```

`binaries/` 提供正式矩阵的四个 ELF 及同一份初始磁盘，其五个摘要也可对照 `formal/plan.json`。如果两份源码分别用于复核两个版本的数据，应令 `--source-dir` 指向各自采集时的源码。普通离线回放仅需 Python 3.11+ 和标准库。

安装项目指定 Rust、QEMU、Make 和 Python 绘图环境后，可在新的空目录重新采集。

```bash
out=$(mktemp -d)
bash os/scripts/test-v012.sh "$out" full
```

许可沿用工程 GPL-3.0 和新增文档 CC BY-SA 4.0。
