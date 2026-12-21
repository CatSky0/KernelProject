#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{exec, exit, fork, trace_control, waitpid};

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(trace_control(0, 8192), 0);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        exec("mlfq_tests\0");
        exit(1);
    }
    let mut code = -1;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[trace-priority] ALL PASSED");
    0
}
