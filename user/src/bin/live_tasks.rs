#![no_std]
#![no_main]
//! A finite workload so a judge can inspect READY tasks without a job daemon.
#[macro_use]
extern crate user_lib;
use user_lib::{exit, fork, get_time, inspect_abi as abi, show, waitpid_blocking, yield_};

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    println!("\x1b[96m[1/3] ps     三个计算子进程竞争一个 CPU，父进程负责采样\x1b[0m");
    let mut children = [0; 3];
    for pid in &mut children {
        *pid = fork();
        if *pid == 0 {
            let start = get_time();
            while get_time() - start < 450 {
                for _ in 0..256 {
                    core::hint::spin_loop();
                }
            }
            exit(0);
        }
    }
    let start = get_time();
    while get_time() - start < 85 {
        yield_();
    }
    show(abi::PS);
    println!("\x1b[96m[2/3] sched  对照上表 PID，查看各队列中的就绪进程\x1b[0m");
    show(abi::SCHED);
    let mut done = 0;
    for pid in children {
        let mut status = -1;
        if pid > 0 && waitpid_blocking(pid, &mut status) == pid && status == 0 {
            done += 1;
        }
    }
    println!(
        "\x1b[96m[3/3] wait   已成功回收 {}/3 个子进程，输入 ps 可复查\x1b[0m",
        done
    );
    if done == 3 { 0 } else { 1 }
}
