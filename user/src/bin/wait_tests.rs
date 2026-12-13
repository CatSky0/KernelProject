#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{exit, fork, get_time, trace_control, try_waitpid, waitpid_blocking};

fn spin_for(ms: usize) {
    let deadline = get_time() + ms as isize;
    while get_time() < deadline {
        core::hint::spin_loop();
    }
}

fn child(delay: usize, status: i32) -> isize {
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        if delay != 0 {
            spin_for(delay);
        }
        exit(status);
    }
    pid
}

fn reap(target: isize, pid: isize, status: i32) {
    let mut code = -99;
    assert_eq!(waitpid_blocking(target, &mut code), pid);
    assert_eq!(code, status);
}

fn cases() -> i32 {
    let mut code = -99;
    assert_eq!(waitpid_blocking(-1, &mut code), -1);
    assert_eq!(waitpid_blocking(999_999, &mut code), -1);
    assert_eq!(code, -99);

    let first = child(0, 31);
    spin_for(55);
    reap(first, first, 31);

    let fast = child(12, 32);
    assert_eq!(fast, first);
    let slow = child(45, 33);
    assert_ne!(slow, fast);
    assert_eq!(try_waitpid(slow, &mut code), -2);
    // The fast sibling must never wake a wait for the slow child.
    reap(slow, slow, 33);
    reap(-1, fast, 32);

    let later = child(35, 34);
    reap(-1, later, 34);

    let fault = fork();
    assert!(fault >= 0);
    if fault == 0 {
        spin_for(35);
        unsafe { core::arch::asm!(".word 0", options(noreturn)) }
    }
    reap(fault, fault, -3);
    assert_eq!(try_waitpid(-1, &mut code), -1);
    0
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(trace_control(0, 8192), 0);
    let parent = fork();
    assert!(parent >= 0);
    if parent == 0 {
        exit(cases());
    }
    reap(parent, parent, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[wait-tests] ALL PASSED");
    0
}
