#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::hint::black_box;
use user_lib::{exit, get_time, starvation_probe, trace_control, try_waitpid, yield_};

const FRONT_TASKS: usize = 384;
const FRONT_STEPS: usize = 32_768;
const BG_STEPS: usize = 8_192;
const LIMIT_MS: isize = 8_000;
const FRONT_CHECKSUM: u64 = 0x4739be112c40e449;

fn work(mut state: u64, steps: usize) -> u64 {
    for _ in 0..steps {
        state = black_box(state)
            .rotate_left(7)
            .wrapping_mul(0x9e3779b185ebca87)
            .wrapping_add(0x632be59bd9b4e019);
    }
    state
}

fn background(deadline: isize) -> ! {
    let mut state = 0x243f6a8885a308d3;
    for chunks in 1.. {
        state = black_box(work(state, BG_STEPS));
        match starvation_probe(1, chunks) {
            0 => assert!(get_time() < deadline, "background timed out"),
            1 => exit(0),
            _ => panic!("background probe failed"),
        }
    }
    unreachable!()
}

fn foreground(mut remaining: usize, deadline: isize) -> ! {
    while remaining > 1 {
        assert!(get_time() < deadline, "foreground timed out");
        let result = starvation_probe(3, remaining - 1);
        if result == 0 {
            break;
        }
        assert_eq!(result, (remaining - 1) as isize);
        remaining -= 1;
    }
    assert_eq!(work(0x243f6a8885a308d3, FRONT_STEPS), FRONT_CHECKSUM);
    exit(0)
}

fn reap(pid: isize, deadline: isize) {
    let mut code = -1;
    loop {
        match try_waitpid(pid, &mut code) {
            -2 => {
                assert!(get_time() < deadline, "waitpid timed out");
                yield_();
            }
            waited => {
                assert_eq!(waited, pid);
                assert_eq!(code, 0);
                return;
            }
        }
    }
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let trace = trace_control(4, 0) == 1;
    if trace {
        assert_eq!(trace_control(0, 8192), 0);
    }
    let start = get_time();
    let deadline = start + LIMIT_MS;
    let bg = starvation_probe(0, 0);
    assert!(bg >= 0, "use a starvation experiment build");
    if bg == 0 {
        background(deadline);
    }
    let front = loop {
        match starvation_probe(2, FRONT_TASKS) {
            -2 => {
                assert!(get_time() < deadline, "background never became ready in Q2");
                yield_();
            }
            0 => foreground(FRONT_TASKS, deadline),
            pid if pid > 0 => break pid,
            _ => panic!("could not start pressure"),
        }
    };
    reap(front, deadline);
    reap(bg, deadline);
    let complete = loop {
        let now = get_time();
        match starvation_probe(4, 0) {
            0 => break now,
            1 => {
                assert!(get_time() < deadline, "foreground descendants not reaped");
                yield_();
            }
            _ => panic!("foreground pressure validation failed"),
        }
    };
    if trace {
        assert_eq!(trace_control(2, 0), 0);
        assert_eq!(trace_control(3, 0), 0);
    }
    println!(
        "[starvation] front_tasks={} front_steps={} bg_steps={}",
        FRONT_TASKS, FRONT_STEPS, BG_STEPS
    );
    println!("[starvation] ALL PASSED");
    println!("[starvation] total_ms={}", complete - start);
    0
}
