# 使用与复现指南

## Windows 与 WSL2

在 Windows PowerShell 进入解压后的源码目录。内核启动器使用团队的 RustOS 发行版。回放启动器使用 Windows 中已有的 Python 3.10 或更新版本。

```powershell
.\start-demo.cmd
.\start-visualization.cmd
Start-Process 'http://127.0.0.1:8765/'
```

在自己配置的 WSL2/Linux 环境，使用现有的 Make、QEMU RISC-V、Python 3.11+ 和 Rust 1.100.1。用 `rustup target list --installed` 检查 `riscv64gc-unknown-none-elf`。已有 Cargo 缓存时可以设置 `CARGO_NET_OFFLINE=true`。仅在重绘原报告图表时使用 `os/scripts/requirements-benchmarks.txt` 中的依赖。

```bash
make -C os build SCHED=mlfq-aging TRACE=1
bash run-demo.sh mlfq-aging
# RR 对照
bash run-demo.sh rr
# 开启精确预算到期抢占的演示
make demo DEMO_SCHED=mlfq-aging DEADLINE_PREEMPT=1
# 教学平台
bash run-visualization.sh --port 8765
```

从 Windows 浏览器打开 [回放面板](http://127.0.0.1:8765/)。若 WSL 本机转发不可用，用 Windows 启动器。端口已被占用时为启动器指定 `--port 8766` 并打开对应端口。

## QEMU Shell

进入 `kp[/] >>` 输入以下命令。用 Ctrl+A 后按 X 退出 QEMU。

```text
info
ps
sched
free
ls
ipc_demo
gateway_demo_normal
gateway_demo_burst
```

演示结束后串口会出现 `[gateway-demo] records=24 queries=8 ALL PASSED` 和退出码 0。Pipe 阻塞、端点关闭和唤醒可运行 `pipe_tests`，定时休眠可运行 `sleep_tests`。教学模式在冻结追踪后导出较多串口记录。正式性能组使用各自采集计划中的编译选项、负载和观测边界。

## 功能验收、回放导入与离线复算

```bash
quick=$(mktemp -d)
full=$(mktemp -d)
bash os/scripts/test-v100.sh "$quick" quick
bash os/scripts/test-v100.sh "$full" full
python3 -B visualization/replay.py "$quick/gateway-burst.log" --gateway --out "$quick/replay.json"
python3 -B os/scripts/analyze-trace.py "$quick/gateway-burst.log" --out "$quick/analysis"
python3 -B evaluation/history.py verify ../KernelProject-v1.0.0-history/archives
```

在回放页选择「导入 JSON」，打开生成的 `replay.json`。其它符合 KTRACE v1/v2/v3 格式的串口日志，省略 `--gateway` 后可导入一般时间线。捕获溢出、截断或生命周期校验失败会显示诊断，相关区间留空。平台本机绑定 `127.0.0.1`，以离线回放为主要使用方式。

正式历史数据运行在各版本的对应源码上。复算使用配套源码 ZIP 做指纹核验。复算包括 v0.12.1 四策略、v0.13.0 预算到期、v0.14.0 周期任务、v0.15.0 IPC、v0.15.1 IPC 试跑及 v0.10.0 Q0 唤醒。独立采集时按对应版本文档运行 `test-v013.sh DIR full`、`test-v014.sh DIR full` 或 `test-v015.sh DIR full`。候选版 `full` 用于完整功能验收，正式历史性能需要原版本的环境和参数。

重建图表输入以及档案索引：

```bash
archives=../KernelProject-v1.0.0-history/archives
python3 -B evaluation/history.py charts "$archives" --out visualization/web/data/performance.json
python3 -B evaluation/history.py inventory "$archives" --out evaluation/index
```

如历史包内按 SHA-256 去重，重建原始上传清单时应按 `evaluation/index/archives.json` 中的 `duplicate_of` 还原同内容文件名。
