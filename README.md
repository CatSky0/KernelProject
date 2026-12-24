# KernelProject

面向单核 RISC-V 环境的 Rust 操作系统内核项目，围绕混合负载下的进程调度、阻塞唤醒和进程通信开展实现、测试与教学演示。

## 比赛信息

- 学校：山东大学
- 比赛方向：操作系统设计赛 OS 原理赛道：小型内核实现方向
- 队伍编号：T2026104229913348
- 队伍名称：果酱蘸生姜
- 团队成员：李步源、陈森、孙雪琪
- 指导老师：蔡晓军、潘润宇


## 参考

- **内核基础**　我们基于 [rCore-Tutorial-v3 第六章](https://github.com/rcore-os/rCore-Tutorial-v3/tree/ch6)（[GPL-3.0](https://github.com/rcore-os/rCore-Tutorial-v3/blob/main/LICENSE)）开发，沿用并适配了内核启动、内存管理、进程管理、异常与中断处理及 easy-fs 文件系统的代码。轮转调度（RR）保留了 rCore [就绪队列](https://rcore-os.cn/rCore-Tutorial-Book-v3/chapter5/2core-data-structures.html)的队尾入队、队首出队逻辑。
- **调度策略**　我们参考《操作系统导论》中的[多级反馈队列调度](https://pages.cs.wisc.edu/~remzi/OSTEP/cpu-sched-mlfq.pdf)原理，在内核中实现了三级就绪队列和运行预算用尽后的降级规则。

项目使用 [buddy_system_allocator](https://github.com/rcore-os/buddy_system_allocator) 管理内核和用户程序的堆内存，使用 [virtio-drivers](https://github.com/rcore-os/virtio-drivers/tree/4ee80e50babd681869f428ee026167bc12dc6856) 读写 VirtIO 块设备。

详细说明见[代码来源与许可](docs/代码来源与许可.md)和[AI 辅助工具使用说明](docs/competition/AI辅助工具使用说明.md)。

项目的实现也离不开 [Rust 语言](https://www.rust-lang.org/) 及其[生态](https://crates.io/)、[rCore OS 社区](https://github.com/rcore-os) 生态的支持。

**感谢上述开源项目的贡献者、教材作者和社区成员。**

## 主要工作

- 改进进程调度，支持多级反馈队列、运行时间记账和防饥饿处理。
- 实现进程阻塞唤醒、定时休眠和匿名管道通信。
- 增加内核事件追踪与回放，用于观察任务状态和通信过程。
- 设计测试负载并开展性能对照，配套操作系统教学案例。

各模块的设计、实现和实验结果见下方技术文档。

## 项目展示

系统运行截图和核心功能演示见 [docs/image](./docs/image/)，性能优化实验结果见 [性能测试与分析](./docs/性能测试与分析/)。

> **报告视频**　[点击观看 KernelProject 项目报告视频（百度网盘）](https://pan.baidu.com/s/1yT1-cha_gj3EhcgUDAiA9A?pwd=s62m)　提取码：`s62m`
>
> **演示视频**　[点击观看 KernelProject 操作系统演示视频（百度网盘）](https://pan.baidu.com/s/1Ngdrw8jsNg5b2fWMgAFfFQ?pwd=6mua)　提取码：`6mua`

## 文档

### 完整设计文档

**[KernelProject 操作系统总体技术方案](docs/操作系统总体技术方案.md)**

从原始内核和网关负载出发，说明调度、阻塞唤醒与管道通信的设计思路、关键代码和实验结果。

### 项目分模块文档

- [项目概述](docs/项目概述.md)
- [系统总体架构](docs/系统总体架构.md)
- [应用场景与负载设计](docs/应用场景与负载设计.md)
- **进程调度**
  - [原始调度机制与问题分析](docs/进程调度/原始调度机制与问题分析.md)
  - [多级反馈队列调度](docs/进程调度/多级反馈队列调度.md)
  - [CPU 运行时间累计记账](docs/进程调度/处理器运行时间累计记账.md)
  - [Aging 防饥饿机制](docs/进程调度/优先级老化与防饥饿机制.md)
  - [预算到期抢占机制](docs/进程调度/预算到期抢占机制.md)
- **阻塞唤醒与进程通信**
  - [进程阻塞与唤醒机制](docs/阻塞唤醒与进程通信/进程阻塞与唤醒机制.md)
  - [定时休眠与时间管理](docs/阻塞唤醒与进程通信/定时休眠与时间管理.md)
  - [匿名管道与背压机制](docs/阻塞唤醒与进程通信/匿名管道与背压机制.md)
  - [资源管理与回收](docs/阻塞唤醒与进程通信/资源管理与回收.md)
- **性能测试与分析**
  - [Benchmark 设计与评价标准](docs/性能测试与分析/基准测试设计与评价标准.md)
  - [调度策略性能对比](docs/性能测试与分析/调度策略性能对比.md)
  - [阻塞等待与进程通信性能对比](docs/性能测试与分析/阻塞等待与进程通信性能对比.md)
  - [综合优化效果分析](docs/性能测试与分析/综合优化效果分析.md)
- [内核事件追踪与可视化](docs/内核事件追踪与可视化.md)
- [操作系统教学应用](docs/操作系统教学应用.md)
- [功能测试](docs/功能测试.md)
- [环境配置与运行指南](docs/环境配置与运行指南.md)
- [项目开发历程与过程性资料](docs/项目开发历程与过程性资料.md)

[全部技术文档](docs/文档导航.md) · [参赛材料与开发记录](docs/competition/参赛材料导航.md)

## 运行演示

在来宾 Shell 中运行以下命令，可查看系统状态，体验管道通信，并观察 Normal 常规负载和 Burst 突发负载下的进程调度。

```text
info
ps
sched
free
resources
ipc_demo
gateway_demo_normal
gateway_demo_burst
```

## 开发历程

项目从基础教学内核和 RR 调度对照基线出发，逐步实现调度、阻塞等待、进程通信、资源回收及内核追踪，再通过专项实验和综合负载进行验证。以下列出主要阶段，详细提交和实验证据见[项目开发历程与过程性资料](docs/项目开发历程与过程性资料.md)。

| 版本阶段 | 主要工作 |
|---|---|
| v0.1.0 | 建立基础内核与 RR 调度对照基线 |
| v0.3.0—v0.5.0 | 实现多级反馈队列、CPU 累计记账和 Aging 实验 |
| v0.6.0—v0.8.0 | 建立内核事件追踪及阻塞式进程等待实验 |
| v0.12.1 | 对比 RR、MLFQ、Runtime 和 Aging 调度策略 |
| v0.13.0 | 验证预算到期抢占与运行预算精度 |
| v0.14.0 | 实现并测试周期性任务阻塞休眠 |
| v0.15.0—v0.15.1 | 集成匿名管道、背压、资源回收与验证 |
| v1.0.0 | 整合网关综合场景、事件回放与交付资料 |

## 项目结构

```text
KernelProject/
├── os/                         操作系统内核
│   ├── src/scheduler/          调度策略
│   ├── src/task/               任务管理与阻塞唤醒
│   ├── src/timer.rs            时钟中断与休眠唤醒
│   ├── src/timer/              定时事件与预算截止
│   ├── src/fs/                 文件系统与匿名管道
│   └── scripts/                测试与验证脚本
├── user/                       用户态程序与测试负载
├── evaluation/                 实验数据校验与复算
├── visualization/              内核事件可视化
├── docs/                       项目技术文档
├── run-demo.sh                 演示启动脚本
├── run-visualization.sh        可视化启动脚本
└── README.md                   项目说明
```

## 依赖

项目针对 Linux/WSL2 开发和运行。主要依赖为项目指定的 Rust 工具链 1.100.1、`riscv64gc-unknown-none-elf` 目标、Make、QEMU RISC-V 和 Python。Windows 下运行内核需要配置项目使用的 RustOS WSL 环境。回放启动器可使用 Windows Python 3.10 或更高版本。

详细配置见[环境配置与运行指南](docs/环境配置与运行指南.md)。

## 调试运行

在 Linux 或 WSL 终端进入项目根目录，启动综合演示。

```bash
bash run-demo.sh mlfq-aging
```

如需切换调度策略，选择下列命令中的一条重新启动。

```bash
bash run-demo.sh rr
bash run-demo.sh mlfq
bash run-demo.sh mlfq-runtime
bash run-demo.sh mlfq-aging
```

在另一个终端启动本地回放服务，浏览器访问 `http://127.0.0.1:8765/`。

```bash
bash run-visualization.sh --port 8765
```

Windows 环境下可使用项目提供的 `start-demo.cmd` 和 `start-visualization.cmd` 启动器。

**快速功能验收**

```bash
quick=$(mktemp -d)
bash os/scripts/test-v100.sh "$quick" quick
```

**完整功能验收**

```bash
full=$(mktemp -d)
bash os/scripts/test-v100.sh "$full" full
```

`quick` 检查 Normal、Burst 综合场景并生成回放数据。`full` 还运行资源压力、历史功能回归及部分专项试跑。验收脚本用于功能检查，不替代各历史版本的正式性能矩阵。

## 开源协议

项目源码采用 [GPL-3.0](LICENSE.md)，团队文档采用 CC BY-SA 4.0。第三方代码和资料保留其原有授权与来源声明。
