#![no_std]
#![no_main]
//! Interactive serial console. Preserve bare program names and the original
//! prompt suffix / completion line used by the competition regression scripts.
extern crate alloc;
#[macro_use]
extern crate user_lib;

#[path = "../shell/editor.rs"]
mod editor;
#[path = "../shell/files.rs"]
mod files;

use alloc::{format, vec::Vec};
use user_lib::{
    clock_us, exec, exit, file_size, fork, gateway, inspect_abi as abi, show, snapshot, waitpid,
};

const COMMANDS: &[(&str, &str, &str)] = &[
    ("help", "help [命令]", "例如 help sched，会列出各字段含义。"),
    (
        "demo",
        "demo",
        "启动三个限时计算任务，显示进程、队列、回收结果。",
    ),
    (
        "info",
        "info",
        "内核版本、架构、调度策略、定时频率及编译开关。",
    ),
    ("uptime", "uptime", "读取虚拟机时钟，单位为秒和毫秒。"),
    (
        "ps",
        "ps",
        "PID/PPID 为进程和父进程编号。LVL 为队列，DISPATCH 为调度次数。\nCPU(ms) 为进程在 CPU 上累计的时间，包含系统调用。",
    ),
    (
        "sched",
        "sched",
        "MLFQ 中 Q0 优先级最高，RR 只有一队。ready PIDs 按顺序列出，- 代表空。\npreempt 为抢占次数，input_poll 为轮询让出次数。\n按运行时间计费时，另列首次用尽预算的样本数、平均及最大超出量。",
    ),
    (
        "free",
        "free",
        "物理页帧总数、已用、可用和已用峰值。每页 4 KiB。",
    ),
    (
        "gateway",
        "gateway normal | gateway burst",
        "6 个后台进程同时处理历史记录，前台四轮共 24 次查询。\nnormal 每轮 6 次，burst 首轮 12 次。计时从发起到父进程回收。",
    ),
    ("ls", "ls", "列出 easy-fs 根目录的程序和文件，按名称排序。"),
    (
        "stat",
        "stat 文件名",
        "例如 stat hello_world，读取文件的实际字节数。",
    ),
    (
        "cat",
        "cat 文件名",
        "例如 cat note.txt，最多预览 512 字节 ASCII 文本。",
    ),
    (
        "write",
        "write 文件名.txt 文本",
        "例如 write note.txt hello kernel，新建或覆盖文本，不附加换行。",
    ),
    (
        "run",
        "run 程序名",
        "例如 run hello_world，也可直接输入程序名。当前 exec 不传参数。",
    ),
    (
        "time",
        "time 程序名",
        "例如 time hello_world，包含 fork、exec 和等待回收的时间。",
    ),
    (
        "test",
        "test base | test wait",
        "base 运行基础回归，包含预期的异常退出。wait 需 TRACE=1，输出原始日志。",
    ),
    ("echo", "echo 文本", "原样显示 ASCII 文本。"),
    (
        "history",
        "history",
        "查看最近 12 条命令。上下键调取，左右键编辑。",
    ),
    ("clear", "clear", "清屏，保留历史记录。也可按 Ctrl+L。"),
];

fn split(s: &str) -> (&str, &str) {
    s.split_once(' ')
        .map_or((s, ""), |(head, tail)| (head, tail.trim_start()))
}

fn help(topic: &str) {
    if topic.is_empty() {
        println!(
            "\x1b[1;96mKernelProject  /  命令指南                     help 命令  查看用法\x1b[0m"
        );
        println!("  演示    demo                   创建任务、观察调度与回收");
        println!("          gateway normal         均匀查询 + 后台分析");
        println!("          gateway burst          突发查询 + 后台分析");
        println!("  系统    info      版本与配置    uptime    运行时长");
        println!("          ps        进程表        sched     队列与调度计数");
        println!("          free      页帧用量      test base 基础回归");
        println!("  文件    ls        根目录        stat NAME 文件大小");
        println!("          cat NAME  查看文本      write NAME.txt TEXT  覆盖写入");
        println!("  执行    run APP   运行程序      time APP  计时运行");
        println!("          hello_world            也可直接输入程序名");
        println!("  终端    history   命令历史      clear     清屏      echo TEXT");
        println!("  按键    Tab 补全  上下翻历史    左右编辑  Ctrl+U 清行");
        println!("\x1b[93m  试一试  demo   ->   ps   ->   free   ->   gateway burst\x1b[0m");
    } else if let Some((_, usage, description)) = COMMANDS.iter().find(|c| c.0 == topic) {
        println!("\x1b[96m{}\x1b[0m\n{}", usage, description);
    } else {
        println!("没有这条内置命令。输入 help 查看命令，ls 查看程序。");
    }
}

fn enabled(flag: &str) -> bool {
    snapshot(abi::INFO).is_ok_and(|s| s.split_ascii_whitespace().any(|word| word == flag))
}

fn launch(name: &str, timed: bool, preview: Option<bool>) {
    let name = name.strip_prefix("./").unwrap_or(name);
    if !files::valid(name) || matches!(name, "initproc" | "user_shell") {
        println!("请输入单个可执行程序名，例如 run hello_world");
        return;
    }
    let path = format!("{}\0", name);
    if preview.is_none() {
        if file_size(&path) < 0 {
            println!("找不到 {}。输入 help 查看命令，ls 查看程序。", name);
            return;
        }
        if matches!(
            name,
            "gateway_normal"
                | "gateway_burst"
                | "gateway_demo_normal"
                | "gateway_demo_burst"
                | "gateway_ipc_normal"
                | "gateway_ipc_burst"
                | "gateway_ipc_normal_poll"
                | "gateway_ipc_burst_poll"
                | "periodic_a_block"
                | "periodic_a_poll"
                | "periodic_b_block"
                | "periodic_b_poll"
                | "sleep_tests"
                | "sleep_align_tests"
                | "trace_owner_tests"
                | "wait_tests"
                | "trace_tests"
                | "trace_priority_tests"
        ) && !enabled("trace=true")
        {
            println!("{} 需要 TRACE=1。可用 gateway burst 演示。", name);
            return;
        }
        if name == "benchmark_tests" && !enabled("bench=true") {
            println!("benchmark_tests 需要 BENCH=1 和配套测试脚本。");
            return;
        }
        let required = match name {
            "mlfq_tests" | "trace_priority_tests" => &["mlfq-test"][..],
            "accounting_tests" => &["mlfq-accounting-test", "mlfq-runtime-test"][..],
            "starvation_tests" => &["mlfq-runtime-starvation", "mlfq-aging-test"][..],
            _ => &[][..],
        };
        if !required.is_empty() && !required.iter().any(|p| enabled(&format!("policy={}", p))) {
            println!("{} 需要专用测试内核，例如 SCHED={}", name, required[0]);
            return;
        }
    }
    let start = clock_us();
    let pid = fork();
    if pid == 0 {
        if let Some(burst) = preview {
            exit(gateway::preview(burst));
        }
        exec(&path);
        println!("无法执行 {}，请确认它是用户程序。", name);
        exit(-4);
    }
    if pid < 0 {
        println!("创建进程失败");
        return;
    }
    let mut code = -1;
    if waitpid(pid as usize, &mut code) != pid {
        println!("等待进程失败");
        return;
    }
    let duration = clock_us() - start;
    println!("Shell: Process {} exited with code {}", pid, code);
    if timed {
        println!("elapsed {}.{:03} ms", duration / 1000, duration % 1000);
    }
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    println!("\n\x1b[1;96m  Rust user shell    /    进程与调度实验台\x1b[0m");
    show(abi::INFO);
    println!(
        "\x1b[93m  help\x1b[0m  命令指南     \x1b[93mdemo\x1b[0m  调度演示     \x1b[93mgateway burst\x1b[0m  突发查询"
    );
    println!("  ps    进程表       sched 队列统计     free  物理内存     ls  文件");
    println!("  Tab 补全  |  上下键历史  |  例如 help sched  |  QEMU 退出 Ctrl+A 再按 X\n");
    let mut history = Vec::new();
    loop {
        let line = editor::read_line(&mut history);
        let (cmd, args) = split(line.trim());
        match cmd {
            "" => (),
            "help" => help(args),
            "echo" => println!("{}", args),
            "stat" | "cat" | "write" => files::command(cmd, args),
            "gateway" => match args {
                "normal" | "burst" => launch("gateway", false, Some(args == "burst")),
                _ => help(cmd),
            },
            "test" => match args {
                "base" => launch("baseline_tests", false, None),
                "wait" => launch("wait_tests", false, None),
                _ => help(cmd),
            },
            "time" | "run" if !args.is_empty() => launch(args, cmd == "time", None),
            "time" | "run" => help(cmd),
            _ if !args.is_empty() => help(cmd),
            "demo" => launch("live_tasks", false, None),
            "ps" => show(abi::PS),
            "sched" => show(abi::SCHED),
            "free" => show(abi::FREE),
            "resources" => show(abi::RESOURCES),
            "info" => show(abi::INFO),
            "uptime" => {
                let ms = clock_us() / 1000;
                println!("up {}.{:03} s", ms / 1000, ms % 1000);
            }
            "ls" => files::list(),
            "clear" => print!("\x1b[2J\x1b[H"),
            "history" => {
                for (i, entry) in history.iter().enumerate() {
                    println!("{:>3}  {}", i + 1, entry);
                }
            }
            _ => launch(cmd, false, None),
        }
    }
}
