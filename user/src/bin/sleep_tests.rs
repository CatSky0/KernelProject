//! End-to-end timer wait correctness, with a fully blocked single hart.
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{clock_us, exit, fork, sleep, sleep_blocking_ms, sleep_until_us, trace_control,
               trace_mark, waitpid_blocking};

fn reap(pid: isize, expected: i32) {
    let mut code = -1;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    assert_eq!(code, expected);
}

fn spin_for(us: usize) {
    let end = clock_us() + us;
    while clock_us() < end {
        core::hint::spin_loop();
    }
}

fn suite() -> i32 {
    assert_eq!(sleep(0), 0);
    assert_eq!(sleep_until_us(clock_us()), 0);
    assert_eq!(sleep_blocking_ms(usize::MAX), -1);
    assert_eq!(sleep_until_us(usize::MAX), -1);

    // Every other process is waiting on a child when this process sleeps.
    trace_mark(90, 1);
    for delay in [1, 2, 28] {
        let start = clock_us();
        assert_eq!(sleep_blocking_ms(delay), 0);
        assert!(clock_us() >= start + delay * 1000);
    }

    let origin = clock_us() + 40_000;
    let mut workers = [0; 4];
    for (index, offset) in [1_000, 0, 0, 3_000].into_iter().enumerate() {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            trace_mark(91, index);
            assert_eq!(sleep_until_us(origin + offset), 0);
            assert!(clock_us() >= origin + offset);
            exit(11 + index as i32);
        }
        workers[index] = pid;
    }
    for (index, pid) in workers.into_iter().enumerate() {
        reap(pid, 11 + index as i32);
    }

    let repeated = fork();
    assert!(repeated >= 0);
    if repeated == 0 {
        trace_mark(92, 0);
        for _ in 0..18 {
            spin_for(1_000);
            assert_eq!(sleep_blocking_ms(1), 0);
        }
        exit(37);
    }
    reap(repeated, 37);
    assert_eq!(waitpid_blocking(-1, &mut 0), -1);
    0
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(trace_control(0, 8192), 0);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        exit(suite());
    }
    reap(pid, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[sleep-tests] ALL PASSED");
    0
}
