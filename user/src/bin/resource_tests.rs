#![no_std]
#![no_main]
#[macro_use]
extern crate user_lib;
use user_lib::{close, exit, fork, inspect_abi as abi, pipe, read, sleep, snapshot, waitpid_blocking, write};

fn sample(key: &str, s: &str) -> usize {
    s.split_ascii_whitespace().find_map(|chunk| {
        let (k,v) = chunk.split_once('=')?;
        if k==key { v.parse().ok() } else { None }
    }).unwrap()
}

fn round() {
    let mut fds = [0;2];
    assert_eq!(pipe(&mut fds),0);
    let [r,w] = fds;
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(close(r),0);
        assert_eq!(write(w,b"0123456789"),10);
        exit(0);
    }
    assert_eq!(close(w),0);
    let mut buf = [0;10];
    assert_eq!(read(r,&mut buf),10);
    assert_eq!(&buf,b"0123456789");
    assert_eq!(read(r,&mut buf),0);
    assert_eq!(close(r),0);
    let mut status = -1;
    assert_eq!(waitpid_blocking(pid,&mut status),pid);
    assert_eq!(status,0);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let mut ends = [[0;2];32];
    for fds in &mut ends { assert_eq!(pipe(fds),0); }
    let mut failed = [usize::MAX;2];
    assert_eq!(pipe(&mut failed),-1);
    assert_eq!(failed,[usize::MAX;2]);
    for [r,w] in ends { assert_eq!(close(r),0); assert_eq!(close(w),0); }

    // The allocator and PID free lists are warmed before measuring stability.
    round();
    round();
    let base = snapshot(abi::RESOURCES).unwrap();
    for _ in 0..96 { round(); }
    assert_eq!(sleep(2),0);
    let end = snapshot(abi::RESOURCES).unwrap();
    print!("[resources] before {}",base);
    print!("[resources] after {}",end);
    for key in ["frames_used","pids","timed_waiters","pipes"] {
        assert_eq!(sample(key,&base),sample(key,&end));
    }
    assert!(sample("heap_actual",&end) <= sample("heap_actual",&base) + 4096);
    assert_eq!(sample("pipe_blocks",&end)-sample("pipe_blocks",&base),
               sample("pipe_wakes",&end)-sample("pipe_wakes",&base));
    println!("[resource-tests] ALL PASSED");
    0
}
