#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{
    OpenFlags, close, exit, fork, get_time, open, read, scheduler_test_snapshot, waitpid, write,
};

const SHORT_DONE: &str = "mlfq_short_done\0";
const TIMEOUT_MS: isize = 8_000;

struct Snapshot {
    level: usize,
    remaining: usize,
    full_dispatches: usize,
    priority_preemptions: usize,
}

fn snapshot() -> Snapshot {
    let bits = scheduler_test_snapshot();
    assert!(bits >= 0, "start the kernel with SCHED=mlfq-test");
    let bits = bits as usize;
    Snapshot {
        level: bits & 3,
        remaining: (bits >> 2) & 7,
        full_dispatches: (bits >> 5) & 7,
        priority_preemptions: bits >> 8,
    }
}

fn spin_until(check: &str, mut predicate: impl FnMut(&Snapshot) -> bool) -> Snapshot {
    let start = get_time();
    loop {
        let state = snapshot();
        if predicate(&state) {
            return state;
        }
        assert!(
            get_time() - start < TIMEOUT_MS,
            "{check} timed out at Q{}, ticks left {}, completed dispatches {:03b}",
            state.level,
            state.remaining,
            state.full_dispatches,
        );
        for _ in 0..256 {
            core::hint::spin_loop();
        }
    }
}

fn reap(task: isize) {
    let mut code = -1;
    assert_eq!(waitpid(task as usize, &mut code), task);
    assert_eq!(code, 0);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let _ = snapshot();
    let file = open(
        SHORT_DONE,
        OpenFlags::CREATE | OpenFlags::TRUNC | OpenFlags::WRONLY,
    );
    assert!(file >= 0);
    assert_eq!(close(file as usize), 0);

    let worker = fork();
    assert!(worker >= 0);
    if worker == 0 {
        // This worker never creates another Q0 task while running.
        spin_until("worker full dispatches", |state| {
            state.full_dispatches == 0b111
        });
        exit(0);
    }

    // The fork can interrupt the parent's first Q1 dispatch. Q2 repeats and
    // can be checked independently while the worker traverses all levels.
    spin_until("parent Q2 dispatch", |state| {
        state.full_dispatches & 0b100 != 0
    });
    reap(worker);
    println!("[mlfq] worker completed uninterrupted 1, 2 and 4 tick dispatches");
    println!("[mlfq] CPU-bound parent completed a full Q2 dispatch");

    // Start with a fresh Q2 slice so the next tick can request priority
    // preemption before expiry. A new child enters Q0.
    let before_fork = spin_until("fresh Q2 slice", |state| {
        state.level == 2 && state.remaining == 4
    })
    .priority_preemptions;
    let short = fork();
    assert!(short >= 0);
    if short == 0 {
        let state = snapshot();
        // A pending tick can exhaust Q0 before the first user instruction.
        assert!(state.level == 0 || state.full_dispatches & 1 != 0);
        let file = open(SHORT_DONE, OpenFlags::WRONLY);
        assert!(file >= 0);
        assert_eq!(write(file as usize, b"x"), 1);
        assert_eq!(close(file as usize), 0);
        exit(0);
    }
    spin_until("Q2 priority preemption", |state| {
        state.priority_preemptions > before_fork
    });
    let file = open(SHORT_DONE, OpenFlags::RDONLY);
    assert!(file >= 0);
    let mut marker = [0];
    assert_eq!(read(file as usize, &mut marker), 1);
    assert_eq!(&marker, b"x");
    assert_eq!(close(file as usize), 0);
    reap(short);
    println!("[mlfq] a Q0 child ran before its preempted Q2 parent resumed");
    println!("[mlfq] ALL PASSED");
    0
}
