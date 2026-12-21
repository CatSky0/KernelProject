# 代码来源及许可

## 基础版本和授权

KernelProject 基于 [rCore-Tutorial-v3 第六章](https://github.com/rcore-os/rCore-Tutorial-v3/tree/ch6)。现有来源记录及源码头标注的上游提交为 `47bbec297476f0009b8b3ac99fc9fb11743bd837`。本阶段核对了公开的 ch6 分支标注和上游许可证文本，固定提交的内容未能通过远程访问复核。仓库保留完整 [GPL-3.0](../LICENSE) 文本、原作者字段和文件内的来源声明。[上游 LICENSE](https://github.com/rcore-os/rCore-Tutorial-v3/blob/main/LICENSE)

本阶段直接比较的基础版本是 KernelProject `v0.1.0`（`1d7cc05`）。该版本的注释和原来源记录标明的复用或适配范围包括启动汇编、链接脚本、控制台、SBI、构建配置、块设备、文件系统和宿主机镜像工具。进程、陷入、切换及内存管理也沿用 rCore 第六章基础实现。其使用目的为启动 RISC-V 内核、运行与隔离用户进程、访问文件与块设备。原来源记录将 `main.rs`、`lang_items.rs`、`Cargo.toml` 和 `Makefile` 列为新增或适配文件。

## v0.2.0 复用与增量

| 内容 | 来源及用途 |
| --- | --- |
| `os/src/scheduler/round_robin.rs` 的 FIFO 操作 | 从 v0.1.0 的 `os/src/task/manager.rs` 迁出并泛型化，保留 rCore 就绪队列的队尾插入和队头移除行为。[rCore 队列实现说明](https://rcore-os.cn/rCore-Tutorial-Book-v3/chapter5/2core-data-structures.html) |
| `os/src/task/manager.rs`、`os/src/task/mod.rs`、`os/src/trap/mod.rs`、`os/src/main.rs` | 在现有 rCore 派生实现上接入策略和入队原因。进程状态、切换方式和时钟触发设置沿用基线 |
| `os/src/scheduler/mod.rs`、`os/tests/rr_policy.rs`、`os/scripts/run-baseline.py` | 本阶段新增策略接口、RR 单元回归和 Shell 自动化验证，源码遵循项目 GPL-3.0 |
| `README.md`、`docs/scheduler.md` 和本文新增文字 | 本队项目结构、设计、验证与来源记录，按 CC BY-SA 4.0 发布 |

## v0.3.0 复用与增量

本次直接基于团队提交 `61a9c7d`（v0.2.0）的源码快照。保留上述 rCore 派生代码和声明。进程生命周期与上下文切换沿用现有实现，本阶段增加调度接口的时钟、退出挂接以及编译期策略选择。

三级就绪队列、优先级与用尽配额后的降级属于经典 MLFQ。团队增量是 `os/src/scheduler/mlfq.rs` 中面向本内核的实现、主机测试、QEMU 验证程序与工程集成，采用项目 GPL-3.0。原理参考教材，策略代码使用本工程原有的 Rust 数据结构与接口编写。[OSTEP《Scheduling: The Multi-Level Feedback Queue》](https://pages.cs.wisc.edu/~remzi/OSTEP/cpu-sched-mlfq.pdf)

本阶段新增的 README 与调度设计文字采用 CC BY-SA 4.0。

## v0.4.0 增量

基于团队 v0.3.0（`c5cdf6d`）快照，增加基于现有 RISC-V 时间计数器的累计扣费、注入时间的单元测试和 QEMU 两任务对照实验。队列优先级和配额延续既有 MLFQ 实现，累计 CPU 用时属于常见调度记账技术。本阶段源码遵循仓库 GPL-3.0，新增实验说明采用 CC BY-SA 4.0。

## v0.5.0 增量

本阶段基于团队 v0.4.0 源码包，沿用 rCore 派生的任务生命周期、时钟中断和上下文切换。按等待时间提升优先级属于经典 Aging 技术。团队增量为就绪队列驻留时间统计、在现有 MLFQ 上接入的提升规则、确定性单测及 QEMU 前后台对照实验。新增源码遵循仓库 GPL-3.0，新增实验说明采用 CC BY-SA 4.0。

## v0.6.0 增量

基于团队 v0.5.0 源码，新增统一生命周期事件、固定容量捕获、单核区间校验和跨策略对照。继续使用仓库 GPL-3.0 许可证。新增实验文档采用 CC BY-SA 4.0。

参考工程为用户提供的 `project3331746-427059-main.zip`，其附带 GPL-3.0 许可证。本次阅读了 `kernel/rcore-ch6/os/src/task/trace.rs` 和 `scripts/test_scheduler.py`，借鉴预分配、冻结后统一导出和宿主汇总的做法。v0.6.0 的事件结构、权限检查、生命周期标识、完整性检查、区间重建和测试代码均在主工程中独立编写。

## v0.7.0 增量

以用户提供的 `KernelProject-v0.6.0.zip` 为基础，继续复用 rCore 任务生命周期、时钟及 RISC-V 上下文切换，和本队此前实现的调度策略、内存追踪、捕获分析器以及饥饿压力程序。实验模式的计数与工作负载、宿主运行矩阵、统计校验和绘图脚本为本版本新增。Jain 指数、分位数与随机化区组为已有统计方法。Matplotlib 是宿主机绘图依赖，按其自身许可证分发，源码归档中未附第三方绘图库源码。原有许可证及版权信息保留，本队新增设计文档采用 CC BY-SA 4.0。

## v0.8.0 增量

基线为用户提供的 KernelProject v0.7.0 源码。进程表、用户地址检查、僵尸进程回收、异常退出、重设父进程和上下文切换沿用原工程及其 rCore 来源。本版新增子进程等待条件和唤醒处理、阻塞期间的配额保存、真实 BLOCK/WAKEUP 事件、生命周期归因计数和实验脚本。阻塞等待是标准操作系统机制。新增实现和文档分别沿用 GPL-3.0 与 CC BY-SA 4.0。

## v0.9.0 增量

基线为上传的 KernelProject v0.8.0 源码 `1dd137b`。调度队列、累计 CPU 记账、Aging 机制、进程等待和事件缓冲沿用原工程。新增模拟网关、应用事件标记、固定窗口统计和结果核验脚本。历史记录由程序公式生成。新增实现按 GPL-3.0 分发，新增设计文档采用 CC BY-SA 4.0。

## v0.10.0 与 v0.11.0 增量

v0.10.0 基线来自团队提供的 KernelProject 压缩包，与 `62df560fbe81784b8e95e23dc2c7f4d824fbf72a` 的项目文件一致。既有查询返回分析、唤醒实验和历史记录保留在工程内。

v0.11.0 根据团队提出的调度观测与答辩演示需求，由 OpenAI Codex（GPT-6）辅助编写内核统计、系统调用、Shell、模拟网关简报、只读截断修复、测试、启动脚本及说明，并在 WSL2 中执行验证。Shell 沿用本项目原版用户态程序启动流程与 rCore 用户库。模拟网关工作量与轨迹分析源于本项目既有实现。新增代码沿用 GPL-3.0，新增文档采用 CC BY-SA 4.0。该说明记录本次辅助范围，团队提交时请结合实际复核、修改和测试记录更新。

RC2 由 OpenAI Codex 根据团队提供的 ChatGPT 审查文字独立复现并修复主机端完成判定，追加测试和复验材料。修复以原 v0.11.0 源码包为基线，未使用另一份修复包，未改 Rust 实现。

## v0.12.0 增量

本轮可用的正式基线是项目 v0.11.0 标签指向的 `a7a4f9786ad673ff6de06d507f4992fda16ea344`。从团队本地 Git 仓库只读导出，核对了远端标签所指提交。没有取得这次要求中同名 ZIP 的独立副本，不能据此宣称两个归档逐字节一致。

内核启动、内存管理、进程和 easy-fs 的基础沿用 rCore-Tutorial-v3 第六章及上述历次改动。团队既有的调度策略、Aging、阻塞 wait、KTRACE、网关模拟、计时和 Shell 保留。团队提出网关应用场景、四策略对照问题、固定参数、分阶段验证和交付要求。OpenAI Codex（GPT-6）辅助审阅源码、编写本版捕获边界统计、实验编排、分析与可视化、异常测试和说明，在 WSL2 中运行回归、采集 QEMU 串口日志、离线复算并整理结果。数据来自实际程序运行。分位数、Jain 指数和随机区组为已有方法。两项扩展负载仅为后续设计。

新增工程代码沿用 GPL-3.0，新增说明和报告采用 CC BY-SA 4.0。既有版权及第三方许可保留。发布前由团队结合自行复核与后续修改更新贡献记录。

## v0.12.1 维护修订

基于团队 v0.12.0 源码交付包，按团队提供的审查意见修正资源释放、离线核验与演示入口。OpenAI Codex 辅助实现、编写回归测试、运行 QEMU 并整理验收记录。调度算法、网关工作负载、上游版权及许可沿用前版。

## v0.14.0 阻塞休眠与周期实验

基于团队正式提交 `eebf369ead77ed0ddfeccc83e886244c170c99d9`。团队提出四策略兼容、三类定时事件、空闲恢复和开环释放实验。OpenAI Codex 辅助编写休眠 ABI、定时等待、定时器协调、Shell 观测、KTRACE 兼容解析、功能测试和周期工作负载，并在 WSL2/QEMU 环境运行对照、复算和制图。既有 rCore 教学代码、团队调度及网关实现的来源和许可继续沿用。

## v0.15.0 管道与资源回收

从团队已验收的 v0.14.0 完整源码包开发。匿名管道、字节环缓冲区和阻塞唤醒都是经典机制。团队工作包括把这些机制与既有单核调度器和描述符生命周期集成、提早释放用户页表、紧凑存储追踪记录、构造网关协作负载及实验验证。OpenAI Codex 协助实现、编写测试与文档，并在 WSL2/QEMU 执行回归和实验。保留 rCore、其他上游组件与原团队的版权和许可记录。

## 外部依赖

`virtio-drivers` 由 `os/Cargo.toml` 固定到 `4ee80e5`，锁文件解析为 `4ee80e50babd681869f428ee026167bc12dc6856`，用于 VirtIO 块设备驱动，许可为 MIT。[随包许可证](licenses/virtio-drivers-MIT.txt) · [上游许可证](https://github.com/rcore-os/virtio-drivers/blob/4ee80e50babd681869f428ee026167bc12dc6856/LICENSE)

其他 Rust 依赖的解析版本和取包来源见各子工程的 `Cargo.toml` 与 `Cargo.lock`，许可声明随各自上游包发布。QEMU 用于宿主机启动验证。

本文新增和改写的说明采用 [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/)。

## v1.0.0 交付整合

候选版从正式 v0.15.1 提交 `b6857e0a577d2498d10235d466eb18b7ca5e9ba2` 开始。沿用其许可和上游归属。新增带查询的综合负载、回放工具、证据索引和交付文档由 OpenAI Codex 根据团队提供的交付要求协助完成。教学回放直接使用已有 KTRACE 校验器与 QEMU 实测数据。本次新增 Web 代码采用浏览器原生 API，Python 启动器使用标准库。新增源码沿用 GPL-3.0，新增设计说明采用 CC BY-SA 4.0。
