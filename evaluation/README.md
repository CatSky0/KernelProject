# 历史证据索引

工程过程资料按[版本与提交](../docs/competition/版本与提交索引.md)定位，以下目录专用于实际实验归档。`index/archives.json` 记录 51 份原始 ZIP 的名称、SHA-256、版本、成员数及逐字节重复关系。`index/archive-members.csv` 索引每个成员、长度、CRC 和类别。`index/plans.json` 保留 42 份原始计划，含已有源码指纹、随机化轮次、负载、构建配置、环境和原日志相对路径。早期源码包的 ZIP SHA-256 与实验计划中的源码树指纹采用不同范围，分别保留。

以下路径以对应历史 ZIP 成员为准。计划列出的变量和运行次数优先用于复现，缺失的信息按档案实际标注。

| 专项 | 来源、版本与原始证据 | 设置与可得结论 | 验证状态 |
| --- | --- | --- | --- |
| v0.3.0 · 三级调度正确性 | `v0.3.0-c5cdf6d.zip`，提交 `c5cdf6d`，[0.3.0-多级反馈队列与时钟节拍配额](../docs/过程性资料/专项实验/0.3.0-多级反馈队列与时钟节拍配额.md)、`os/tests/mlfq_policy.rs` | 队列选择、粒度、配额耗尽降级。各历史单次开机原串口未单独定位。 | 历史源码、说明；项目验收时重新运行了调度策略用例。 |
| v0.4.0 · 累计 CPU 与 yield | `v0.4.0.zip`，提交 `4de9d97`，[0.4.0-运行时间累计记账实验](../docs/过程性资料/专项实验/0.4.0-运行时间累计记账实验.md)、`accounting_tests.rs` | 相同前后台测试，以反复让出时累计扣费及最终队列为指标。对应历史独立日志包未定位。 | 历史源码、说明；项目验收包含启用预算到期配置的记账用例。 |
| v0.5.0 · Aging | `v0.5.0-test-logs.zip`，提交 `d467d2c`，`environment.log`、`aging-policy.log` 和 `mlfq-aging*-qemu.log` | FIFO READY 驻留与阈值提升；后台任务在前台压力下获得运行。相比早期短回归，不同专项使用不同构建特性。 | 原日志索引；项目验收时重新运行了压力用例。 |
| v0.7.0 · 基础策略性能 | `v0.7.0-benchmarks.zip`，提交 `83858db`，`artifacts/benchmarks/{plan.json,raw/,processed/,reports/}` | 按计划区分 mixed、pressure、计时/追踪模式，指标包括响应、周转、READY、进度和追踪扰动。 | 原始日志与统计保留；项目验收时重新运行了功能测试和混合负载基准样本。 |
| v0.8.0 · wait 轮询与阻塞 | `v0.8.0-benchmarks.zip`，提交 `1dd137b`，`formal/{plan.json,raw/,summary.csv}` | 四策略 × 两种 wait，每格 10 轮；同任务数及计算量。轮询可产生无效运行和让权，阻塞可减少等待阶段活动。 | 保留正式日志、各策略与诊断档案；项目验收时重新运行了 `wait` 测试。 |
| v0.9.0 · 网关及 Aging 阈值 | `v0.9.0-benchmarks.zip`，提交 `611c79c`，`formal/{plan.json,raw/,summary.csv}` | pressure 与 burst 的阈值单独比较，观察前台延迟、后台等待和累计进度。阈值结论依赖到达和压力。 | 原正式、试跑与基线分别保存。 |
| v0.10.0 · 查询与唤醒 | stage1、stage2、q0-wake、fixed-arrival 系列，基线 `62df560`，阶段一 `4b072ad` | 查询返回链分解、Q1 和 Q0 唤醒对照、实际到达匹配预验收。Q0 正式 20 次和试跑 2 次重新分析；固定到达未通过，见 `pilot/gate.json`。 | Q0 复算通过；到达匹配失败。 |
| v0.12.1 · 四策略 | `v0.12.1-results.zip`，`formal/{plan.json,raw/,processed/,figures/}`，发布代码历史 `e690c76` | Normal/Burst × RR/MLFQ/Runtime/Aging × 10 轮。另有 `quick/` 和 `control/` 用于观察扰动控制。 | 80 正式轮及源指纹复算，10 对 SVG/PNG 与 145 个图表输入核验。 |
| v0.13.0 · 预算到期 | `v0.13.0-results.zip`，`formal/{plan.json,raw/,processed/,deadline-report/}`，发布代码历史 `eebf369` | Normal/Burst × Runtime/Aging × 周期/到期 × 10 轮。同任务与文件镜像、核对超期、前台与后台指标。 | 80 正式轮及归档源码指纹复算；60 个对照统计与 9 项报告指纹核验。 |
| v0.14.0 · 周期与阻塞休眠 | `v0.14.0-results.zip`，`formal/{plan.json,raw/,processed/,figures/}`，发布代码历史 `3b1b618` | A/B × 轮询/阻塞 × 周期/到期 × 5 轮。Aging 固定。测量等待 CPU、唤醒误差、迟延和 WFI。预验收的缓冲溢出资料仍在原包。 | 40 正式轮及源码指纹复算。 |
| v0.15.0 · IPC 与开销 | `v0.15.0-results.zip`，`formal/{plan.json,raw/,processed/,figures/}`、`memory/` | 两场景各比较 Aging 轮询、Aging 阻塞、Runtime 阻塞、RR 阻塞。每格 5 轮。另有同版追踪布局与页框对照。 | 40 正式轮及源码指纹复算，资源表保留原始构建与采样文件。 |
| v0.15.1 · IPC、资源与可靠性 | `v0.15.1-results.zip`，`pressure/`、`quick/{pipes/,quick/}`，正式提交 `b6857e0` | 原 IPC 正式对照来自 v0.15.0。本版验证分配失败、文件系统回滚、跨页 ELF 与 IPC 试跑。 | 8 试跑轮与源码指纹复算；项目验收时重新运行了压力和管道用例。 |

近期正式组的原始计划给出 QEMU 8.2.2、单核 virt、128 MiB、OpenSBI、Rust 1.100.1、固定 icount 与磁盘快照。每份计划保留自身时钟、追踪、配置校验及种子。缺少原始证据的历史概要沿用文档标注。

交付结果包保留新跑的验证日志、代表性的历史原始回放、正式统计和图表输入。按版本完整实验、旧源码、二进制、失败与大型原始数据位于独立 history 包。成员索引可以定位 CSV、原始日志和二进制指纹，无需解开全部 ZIP。
