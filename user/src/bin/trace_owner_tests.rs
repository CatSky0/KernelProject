//! Regression for owned trace resources on the common process-exit path.
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;
use user_lib::{exit, fork, trace_control, waitpid_blocking};

fn reap(pid: isize, expected: i32) {
    let mut code = -1;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    assert_eq!(code, expected);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    for (operation, capacity, freeze, status) in [
        (0, 64, false, 0),
        (0, 64, false, 7),
        (1, 0, false, 7),
        (0, 64, true, 0),
        (1, 0, true, 0),
    ] {
        let owner = fork();
        assert!(owner >= 0);
        if owner == 0 {
            assert_eq!(trace_control(operation, capacity), 0);
            let child = fork();
            assert!(child >= 0);
            if child == 0 {
                exit(0);
            }
            reap(child, 0);
            assert_eq!(trace_control(0, 64), -1); // The child's exit preserves ownership.
            if freeze {
                assert_eq!(trace_control(2, 0), 0);
            }
            exit(status);
        }
        reap(owner, status);
        // A new owner can use and release the trace immediately in the same boot.
        assert_eq!(trace_control(0, 64), 0);
        assert_eq!(trace_control(2, 0), 0);
        assert_eq!(trace_control(3, 0), 0);
    }
    println!("[trace-owner] ALL PASSED");
    0
}
