# KernelProject v0.11.0 演示与验证

## 现场先讲清楚要优化什么

我们研究单核边缘监测网关的混合计算负载。六个后台进程持续分析历史记录，前台同时发出短查询，每轮还有一个批处理任务。希望短查询尽快得到 CPU，尽快把结果交还给调用者，同时限制后台任务连续就绪却得不到运行的时间。分别观察首次派发、结果返回、后台最大就绪等待和总完成时间。这里模拟计算和进程协作，未接入真实设备、网络或磁盘请求流。

## 启动

| 场合 | 在项目根目录操作 |
| --- | --- |
| 已配置 Windows 和 RustOS WSL 的演示电脑 | 解压整个演示包，双击 `start-demo.cmd` |
| WSL2 / Linux 预编译演示 | `bash run-demo.sh`，默认 `mlfq-aging` |
| 轮转、整 tick、累计时间三组对照 | `bash run-demo.sh rr`、`bash run-demo.sh mlfq`、`bash run-demo.sh mlfq-runtime` |
| 修改源码后编译并运行 | `make demo`，可加 `DEMO_SCHED=rr` |
| 启动刚编译的版本 | `make demo-boot`，保持与编译时相同的 DEMO_SCHED |
| 退出 QEMU | 按 Ctrl+A，松开后按小写 x。`exit` 在该系统里是原有的进程退出测试程序 |

推荐使用支持 UTF-8 和 ANSI 转义的终端，尺寸至少 80 列、26 行。预编译版要求主机已安装 `qemu-system-riscv64`，使用其默认 OpenSBI。没有预编译文件时，脚本自动调用 Make。发行包中可在项目根目录运行 `sha256sum -c demo-bin/SHA256SUMS` 检查文件。修改源码后，应执行 `make demo`，预编译包不会自动更新。

演示参数为 QEMU virt、1 个 hart、128 MiB、`TRACE=1`、`-icount shift=3,align=off,sleep=off` 和 `-snapshot`。普通 `make -C os run` 仍默认为 RR。每次只开一个实例。退出演示后，临时磁盘写入会丢弃。普通构建也会重建文件系统镜像，请把要保留的数据放在工程外。

## 90 秒讲解顺序

| 输入 | 观察位置 | 讲解重点 |
| --- | --- | --- |
| `help` 和 `info` | 中文分类和 policy | 说明当前的单核架构、策略、定时频率和追踪开关 |
| `free` | pages 行中的 USED 和 PEAK USED | 记录启动后的页帧用量 |
| `demo` | ps 的 PID、PPID、STATE 和 LVL 列 | 采样者正在运行，三个计算子进程就绪，Shell 阻塞等待 |
| 同一屏的 `sched` | ready PIDs | 从上表找出三个 PID，核对它们在队列里的位置。两个快照相继读取，任务可在中间切换 |
| `ps` 和 `free` | user_shell、USED 和 PEAK USED | 回收完成后进程消失，本次验收中已用页帧回到原值，峰值保留 |
| `gateway normal` | 四轮各 6 个查询 | 读出中位返回耗时和最慢返回耗时 |
| `gateway burst` | 四轮分别为 12、4、4、4 个查询 | 只改变到达分布，核对 24 个查询和后台校验和 8247587851 |
| `help sched` | 计数器说明 | 解释为什么首次派发更快，仍可能等待父进程回收结果 |

如果评委追问文件系统，可现场输入以下命令，每行回车一次。

```text
write note.txt hello kernel
stat note.txt
cat note.txt
write note.txt OK
stat note.txt
cat note.txt
time hello_world
```

第一次文件长度为 12 字节，第二次为 2 字节。新内容覆盖旧内容，没有尾部残留。`time` 显示从创建子进程到等待返回的虚拟机时间。它包含程序加载和输出开销。

## Shell 命令

| 命令 | 作用和边界 |
| --- | --- |
| `help`、`help 命令名` | 总览、详细用法和字段说明 |
| `info`、`uptime` | 编译版本、架构、策略、时钟、跟踪开关及从虚拟机时基读到的运行时长 |
| `ps`、`sched`、`free` | 从内核取进程树、就绪队列和物理页帧快照 |
| `demo` | 启动 live_tasks，创建三个有时限的子进程。采样后阻塞等待并检查退出状态 |
| `gateway normal`、`gateway burst` | 以相同的模拟工作量给出一轮简报。可在未编译 TRACE 的内核中运行 |
| `ls`、`stat NAME` | easy-fs 单层根目录，文件名最长 27 字节 |
| `write NAME.txt TEXT`、`cat NAME` | 仅新建或覆盖 .txt，写入去掉首尾空格的 ASCII 内容。cat 预览前 512 字节，跳过二进制或非 ASCII 数据 |
| `run APP`、`time APP` | 也可输入 APP 或 ./APP。exec 只接受程序名，尚无 argv、管道和后台作业 |
| `test base`、`test wait` | 基础回归和等待链路。base 会故意触发访存异常和非法指令，并测试单字节 0xff 输出，终端可能显示替代字符。以 ALL PASSED 和退出码 0 为准。wait 需要 TRACE=1，会打印较长日志 |
| `history`、`clear`、`echo TEXT` | 最近 12 条命令、清屏和回显 |

输入限定每行 128 字节 ASCII。输入超长或包含非 ASCII 时整行取消。支持 Tab 补全命令和部分参数，上下键调历史，左右键、Home、End、Delete 和退格编辑，Ctrl+U 清行，Ctrl+L 清屏，Ctrl+C 取消当前输入。Ctrl+C 不能向已经运行的程序发信号。输入被拒绝时可按 Ctrl+U 重新开始。

## 演示时需要留意

- 独立按 Esc 时，终端会继续读取下一字节以识别方向键序列。例如先按 Esc 再输入 `echo test`，可能只收到 `cho test`。取消一行用 Ctrl+C，清空输入用 Ctrl+U。
- 网关简报等待并回收全部任务，检查退出值非负、已发起查询数和后台历史记录校验和。它没有用独立参考算法逐个比对 24 个查询和 4 个批处理的结果。核验这些结果应使用正式 TRACE 和 `gateway-analysis.py`。

## 内核实现与统计边界

- `os/src/inspect_abi.rs` 是内核与用户库共用的接口。1007 读取 INFO、PS、SCHED、FREE、FILES 快照。1008 查询文件长度。1009 读取微秒时钟。每次快照可写入 1 到 8192 字节，成功返回实际长度。参数错误返回 -1，空间不足返回 -2，调用方丢弃不完整数据。
- `os/src/task/monitor.rs` 校验用户页表与写权限，再按页输出。单核系统在一次快照期间不主动切换进程。临时进程引用在系统调用返回前释放。fork 继承程序名并重置新进程计数，exec 更新程序名，保留该进程已有的运行时间。
- `CPU(ms)` 为派发到交还 CPU 的区间累计，包含系统调用、内核处理和输入轮询。`input_poll` 将空闲串口轮询与普通 yield 分开。空闲控制台的调度次数也会增长。`child_wait` 与 `wakeup` 是累计值，等待中的进程尚未对应一次唤醒。
- `free` 统计物理页帧分配器管理的区域，每页 4 KiB，排除固件与内核映像等保留区。TOTAL = USED + FREE。PEAK USED 是本次启动后的历史峰值。
- RR 只有一条就绪队列。三级 MLFQ 的 Q0、Q1、Q2 配额分别为 1、2、4 个 tick，Q0 优先级最高。按运行时间扣减的两种策略显示各队列首次耗尽配额时的样本数、平均超出量及最大超出量。恰好耗尽也计一个零超出样本。剩余配额已经为零时，后续采样不重复计数。统计包含启动和系统调用的影响，不等同于纯中断延迟。
- `os/src/fs/inode.rs` 在查找或创建文件前拒绝只读截断。`baseline_tests` 同时验证带 CREATE 和不带 CREATE 的路径，并比较原有 12000 字节内容。

## 网关数据如何解释

`gateway normal` 与 `gateway burst` 复用原有记录生成、计算、fork 和阻塞回收逻辑。每轮工作量共 2304 条历史记录、24 个查询及 4 个批处理。计时从发起查询前到协调进程收到并识别对应结果，包含排队、运行、退出和等待回收。简报在 Shell 派生进程中运行，调用微秒时钟，不导出逐条事件。

正式追踪使用独立程序 `gateway_normal` 或 `gateway_burst`，需要 `TRACE=1`。用 `os/scripts/gateway-analysis.py` 独立检查各任务校验值、发起和返回顺序及后台重叠。简报和正式采集的进程映像、插桩及计时边界有差异，不能把两种输出拼到同一批统计里。正式比较要固定镜像、策略参数及计时模式，重复测量，同时报告中位数、最慢请求和后台等待。一个场景的一次采样不足以证明某个调度器普遍更快。

## 复验

RC2 在原回归末尾增加 RR 和 MLFQ-Aging 的 mixed 实验及离线分析。只有两种策略各有一条通过分析的 mixed 记录且没有其他记录时，脚本才打印最终 PASS。请查看 `bench/processed/summary.json` 和 `bench/reports/benchmark-summary.md`。重复使用日志目录时，已有的 bench 目录会保留，实际使用的新目录由脚本输出。

```bash
bash os/scripts/test-v011.sh
```

脚本包含历史回归、只读截断、快照跨页及错误边界、时间片记账、四策略的 TRACE 开关组合、Shell 实机交互和八份网关追踪分析。每个模式使用同一条串口自动输入，检查 PID 集合、页帧平衡、文件回读、补全、历史及异常输入。默认将日志写到新建的临时目录。若只复测一个预编译内核，可在演示包根目录运行下列命令。

```bash
python3 os/scripts/test-shell.py --launcher run-demo.sh --trace --sched mlfq-aging --log /tmp/kp-shell.log
```

历史性能文档和 delivery 目录记录以往版本。新增观测会增加少量时钟读取和计数开销，旧版数字只作历史参考。代码来源和 AI 辅助范围见[来源说明](source-attribution.md)。
