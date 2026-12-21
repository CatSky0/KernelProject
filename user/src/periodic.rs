//! Open-loop synthetic gateway workloads with absolute release times.
use crate::{clock_us, exit, fork, sleep_polling_until_us, sleep_until_us,
            trace_control, trace_mark, waitpid_blocking};
use core::hint::black_box;

const BACKGROUND: usize = 6;
const RECORDS: usize = 384;
const CHECKPOINT: usize = 16;
const BG_PASSES: usize = 8192;
const PERIOD: usize = 40_000;
const RELEASES: usize = 4;
const FRONT_RECORDS: usize = 8;
const FRONT_PASSES: usize = 2048;

fn mark(tag: usize, value: usize) {
    assert_eq!(trace_mark(tag, value), 0);
}

fn compute(seed: usize, records: usize, passes: usize, background: bool) -> u32 {
    let mut sum = 0u32;
    for i in 0..records {
        let first = (seed as u32 + 1).wrapping_mul(i as u32 + 17);
        let step = 2 * i as u32 + 1;
        let mut value = first;
        for _ in 0..passes {
            value = black_box(value).wrapping_add(step);
        }
        sum = sum.wrapping_add(value);
        if background && (i + 1) % CHECKPOINT == 0 {
            mark(22, i + 1);
        }
    }
    sum & 0x7fff_ffff
}

fn front(index: usize, burst: bool, block: bool, origin: usize) -> i32 {
    mark(23, index);
    let stagger = if burst { 0 } else { index * 20_000 };
    let mut checksum = 0u32;
    for job in 0..RELEASES {
        let release = origin + stagger + job * PERIOD;
        mark(24, job);
        let result = if block { sleep_until_us(release) } else { sleep_polling_until_us(release) };
        assert_eq!(result, 0);
        mark(25, job);
        let value = compute(100 + index * RELEASES + job, FRONT_RECORDS, FRONT_PASSES, false);
        mark(26, job);
        mark(28, value as usize);
        checksum = checksum.wrapping_add(value);
    }
    (checksum & 0x7fff_ffff) as i32
}

fn coordinate(burst: bool, block: bool) -> i32 {
    let origin = clock_us() + 36_000;
    mark(20, origin);
    let count = if burst { 4 } else { 2 };
    for index in 0..count {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            exit(front(index, burst, block, origin));
        }
    }
    for index in 0..BACKGROUND {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            mark(21, index);
            exit(compute(index, RECORDS, BG_PASSES, true) as i32);
        }
    }
    for _ in 0..(count + BACKGROUND) {
        assert!(waitpid_blocking(-1, &mut 0) > 0);
    }
    mark(29, count * RELEASES);
    0
}

/// Run one periodic scene with either absolute blocking or absolute yield waits.
pub fn run(burst: bool, block: bool) -> i32 {
    assert_eq!(trace_control(0, 32768), 0);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        exit(coordinate(burst, block));
    }
    let mut code = -1;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    assert_eq!(code, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[periodic] ALL PASSED");
    0
}
