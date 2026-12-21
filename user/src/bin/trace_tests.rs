#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::hint::black_box;
use user_lib::{exit, fork, trace_control, waitpid, yield_};

fn compute() {
    let mut state = 0x243f6a8885a308d3u64;
    for _ in 0..1_048_576 {
        state = black_box(state)
            .rotate_left(7)
            .wrapping_mul(0x9e3779b185ebca87)
            .wrapping_add(0x632be59bd9b4e019);
    }
    black_box(state);
}

fn reap(pid: isize, status: i32) {
    assert!(pid > 0);
    let mut code = -1;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, status);
}

fn start_worker() -> isize {
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(trace_control(0, 1), -1);
        assert_eq!(trace_control(2, 0), -1);
        assert_eq!(trace_control(3, 0), -1);
        for _ in 0..4 {
            yield_();
        }
        compute();
        exit(7);
    }
    pid
}

fn workload() {
    let first = start_worker();
    let peer = start_worker();
    assert_ne!(first, peer);
    reap(first, 7);
    reap(peer, 7);
    let reused = start_worker();
    assert!(reused == first || reused == peer);
    reap(reused, 7);
}

fn capture(operation: usize, capacity: usize) {
    assert_eq!(trace_control(operation, capacity), 0);
    assert_eq!(trace_control(3, 0), -1);
    workload();
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(2, 0), -1);
    assert_eq!(trace_control(3, 0), 0);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(trace_control(4, 0), 1);
    assert_eq!(trace_control(0, 0), -1);
    assert_eq!(trace_control(0, usize::MAX), -1);
    assert_eq!(trace_control(1, 1), -1);
    assert_eq!(trace_control(999, 0), -1);
    capture(0, 8192);
    capture(1, 0);
    capture(0, 12);
    println!("[trace-tests] ALL PASSED");
    0
}
