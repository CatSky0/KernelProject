# 系统架构

QEMU virt 提供单核 RV64、128 MiB 内存和 VirtIO 块设备。OpenSBI 将控制权交给 Rust 内核。内核初始化 Sv39、陷入入口、定时器和文件系统，由 initproc 启动用户 Shell。宿主机镜像工具将 RISC-V ELF 写入 easy-fs 镜像，分析工具在宿主机处理串口文件。

```mermaid
flowchart TB
    U["用户态：Shell · 模拟网关 · 测试"] --> T["S 态：陷入、系统调用与时间入口"]
    T --> S["一 · 差异化进程调度"]
    T --> B["二 · 事件驱动的阻塞与唤醒"]
    T --> I["三 · 进程协作与资源管理"]
    B --> S
    I --> B
    I --> FS["Sv39 / easy-fs / VirtIO"]
    S --> V["四 · 内核可观察性与教学验证"]
    B --> V
    I --> V
    V --> L["QEMU 串口日志"]
    L --> P["Python 校验与重建"]
    P --> W["JSON / CSV → 本地浏览器 / 图表"]
```

| 模块 | 入口与边界 |
| --- | --- |
| 差异化进程调度 | `os/src/scheduler/` 和 `os/src/task/manager.rs` 管理就绪策略及入队原因，`timer.rs` 协调周期和预算到期事件。计费发生于实际运行区间。 |
| 事件驱动的阻塞与唤醒 | `os/src/task/{mod,sleep_queue,processor}.rs` 和 `os/src/fs/pipe.rs` 保存等待条件、停止运行并在事件满足后重新入队。 |
| 进程协作与资源管理 | `os/src/{task,mm,fs,syscall,trap}/` 管理进程与相关资源。两级管道的网关负载在 `user/src/ipc_gateway.rs`。 |
| 内核可观察性与教学验证 | `os/src/{trace,benchmark,task/monitor.rs}` 及用户 Shell 记录事件和状态。`analyze-trace.py` 校验序号、生命周期及单核运行区间，`visualization/` 消费校验通过的回放。 |

进程身份由捕获中的生命周期编号标识。PID 可以复用。追踪会话只覆盖所有者在本会话中新建的后代。READY 队列成员、阻塞原因和运行区间可重建。全局队列位置和范围外运行区间缺少完整记录。
