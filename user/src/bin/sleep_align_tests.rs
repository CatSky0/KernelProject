//! Real timer delivery with a test-only exact three-way comparator tie.
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;
use user_lib::{clock_us, exit, fork, inspect_abi, sleep_until_us, trace_control,
               waitpid_blocking, yield_};

fn align() -> isize {
    let ret: isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") 3isize => ret, in("a1") 0usize, in("a2") 0usize,
                         in("a7") inspect_abi::SLEEP);
    }
    ret
}

fn exercise() -> i32 {
    let at = clock_us() + 8_000;
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(sleep_until_us(at), 0);
        assert!(clock_us() >= at);
        exit(13);
    }
    yield_();
    assert_eq!(align(), 0);
    while clock_us() < at + 2_000 {
        core::hint::spin_loop();
    }
    let mut code = 0;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    assert_eq!(code, 13);
    0
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(trace_control(0, 8192), 0);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        exit(exercise());
    }
    let mut code = -1;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    assert_eq!(code, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[sleep-align] ALL PASSED");
    0
}
