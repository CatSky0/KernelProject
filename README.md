# KernelProject v1.0.0 交付候选版

山东大学「果酱蘸生姜队」在 rCore-Tutorial-v3 第六章基础上实现面向模拟边缘网关的调度、进程协作与观测工具。内核以 Rust 编写，运行于 RISC-V RV64 / Sv39、QEMU virt 单核和 OpenSBI，使用 easy-fs 与 VirtIO 块设备。候选包以正式 v0.15.1（`b6857e0a577d2498d10235d466eb18b7ca5e9ba2`）为基线。来宾 `info` 继续显示内核基线版本 v0.15.1。

## 系统架构与技术贡献

| 模块 | 工程实现 |
| --- | --- |
| 差异化进程调度 | RR、三级 MLFQ、累计 CPU 记账、Aging 和基于预算到期的抢占 |
| 事件驱动的阻塞与唤醒 | 阻塞 wait、相对与绝对时间 sleep、定时队列、WFI 及管道阻塞读写 |
| 进程协作与资源管理 | fork / exec / wait / exit、两级管道、描述符与地址空间管理、easy-fs、失败回滚 |
| 内核可观察性与教学验证 | Shell 状态查看、KTRACE、自动基准、串口复算和本地教学回放 |

**应用场景。** 模拟采集进程经 Pipe A 向处理进程传送记录，处理结果经 Pipe B 送往校验进程，同时运行短查询和后台计算。Normal 按周期释放记录，Burst 集中释放。两组综合演示均在 QEMU 验证了 24 条记录、8 次查询以及后台计算结果。真实设备、实机时序和能耗尚未验证。

## 启动

Windows 已有 RustOS WSL 发行版时，在源目录执行 `.start-demo.cmd`。可视化使用 Windows Python，单独执行 `.start-visualization.cmd`，打开 [本机回放面板](http://127.0.0.1:8765/)。回放无需启动 QEMU。

在 WSL2 或 Linux 用已有的 Rust 1.100.1（含 `riscv64gc-unknown-none-elf` 目标）、Make、QEMU RISC-V 和 Python 3.11+ 执行：

~~~bash
make -C os build SCHED=mlfq-aging TRACE=1
bash run-demo.sh mlfq-aging
~~~

进入 `kp[/] >>` 后输入 `info`、`ps`、`sched`、`free`、`ls`，然后运行 `gateway_demo_normal` 或 `gateway_demo_burst`。如需用预算到期模式演示，执行 `make demo DEMO_SCHED=mlfq-aging DEADLINE_PREEMPT=1`。退出 QEMU 用 Ctrl+A，松开后按 X。

~~~bash
bash run-visualization.sh
bash os/scripts/test-v100.sh "$(mktemp -d)" full
python3 -B evaluation/history.py verify ../KernelProject-v1.0.0-history/archives
~~~

`test-v100.sh` 的 `quick` 运行两组综合演示并生成回放数据。`full` 另跑资源压力、历史功能回归及周期与 IPC 试跑。离线复算命令假定历史归档已解压到源目录旁。正式历史矩阵的采集命令见[复现指南](docs/guide.md)。

## 实验结果

- v0.13.0 网关 Burst 的 MLFQ-Aging 对照中，配额超期最大值的跨轮中位数由 9,993.1 µs 降到 574.5 µs，每种模式 10 次。
- v0.14.0 周期场景 B 的 Aging 预算到期模式中，等待 CPU 时间由轮询的 32,018.9 µs 降到阻塞的 188.5 µs，每种方式 5 次。
- v0.15.0 IPC Aging 对照中，阻塞降低两场景 I/O 窗口 CPU 时间。生成至结果 P95 在 Burst 下降，在 Normal 上升。指标定义与配置见[统一性能评估](docs/evaluation.md)。
- 各数字来自同一小组内的历史对照。候选版新增综合演示用于正确性和教学验证。v0.10.0 固定到达 A/B 的预验收失败记录随历史包保留。

## 文档与证据

| 内容 | 入口 |
| --- | --- |
| 架构、研究报告与模拟工作负载 | [架构](docs/architecture.md) · [技术报告](docs/technical-report.md) · [应用场景](docs/scenario.md) |
| 调度、IPC 与资源生命周期 | [调度](docs/scheduler.md) · [IPC](docs/ipc.md) · [资源](docs/resource-management.md) |
| 现场演示、回归与历史复算 | [使用与复现](docs/guide.md) · [答辩提纲](docs/demo-outline.md) · [统一验收](docs/acceptance.md) |
| 按版本索引证据 | [实验清单](evaluation/README.md) · [开发历史](docs/development-history.md) |
| 工程审核与许可 | [源码审核](docs/audit.md) · [开源归属](docs/source-attribution.md) · [GPL-3.0](LICENSE) |

项目贡献是经典操作系统机制在这一 rCore 内核中的实现、工程改进、实验验证和教学集成。源码分发沿用 GPL-3.0，团队设计与说明采用 CC BY-SA 4.0。已知限制包括单核运行、捕获范围仅为记录者新建的后代、队列全局顺序和动态剩余预算观测不完整、全任务互等且无定时任务时可能空转。
