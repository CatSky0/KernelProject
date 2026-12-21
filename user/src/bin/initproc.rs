#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{exec, fork, starvation_probe, wait, yield_};

#[unsafe(no_mangle)]
fn main() -> i32 {
    if fork() == 0 {
        exec("user_shell\0");
    } else {
        // Successful reaps appear in the pressure workload's final report.
        let quiet_reaping = starvation_probe(5, 0) == 1;
        loop {
            let mut exit_code: i32 = 0;
            let pid = wait(&mut exit_code);
            if pid == -1 {
                yield_();
                continue;
            }
            if !quiet_reaping || exit_code != 0 {
                println!(
                    "[initproc] Released a zombie process, pid={}, exit_code={}",
                    pid, exit_code,
                );
            }
        }
    }
    0
}
