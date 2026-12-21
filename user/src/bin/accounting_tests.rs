#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::hint::black_box;
use user_lib::{exit, finish_accounting_experiment, start_accounting_experiment, wait, yield_};

const BATCHES: usize = 256;
const STEPS: usize = 8192;
const CHECKSUM: u64 = 0x3e3e8d47b6c111bd;

fn work(frequent_yield: bool) {
    let mut state = 0x243f6a8885a308d3u64;
    for batch in 0..BATCHES {
        for _ in 0..STEPS {
            state = black_box(state)
                .rotate_left(7)
                .wrapping_mul(0x9e3779b185ebca87)
                .wrapping_add(0x632be59bd9b4e019);
        }
        if frequent_yield && batch + 1 < BATCHES {
            assert_eq!(yield_(), 0);
        }
    }
    assert_eq!(state, CHECKSUM);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    for reverse in [false, true] {
        match start_accounting_experiment(reverse) {
            0 => {
                work(false);
                exit(0);
            }
            1 => {
                work(true);
                exit(0);
            }
            2 => {}
            _ => panic!("run with an MLFQ accounting test kernel"),
        }
        for _ in 0..2 {
            let mut code = -1;
            assert!(wait(&mut code) > 0);
            assert_eq!(code, 0);
        }
        let first = if reverse { "yielding" } else { "continuous" };
        println!(
            "[accounting] first={} batches={} steps={} checksum={:016x}",
            first, BATCHES, STEPS, CHECKSUM
        );
        assert_eq!(finish_accounting_experiment(), 0);
    }
    println!("[accounting] ALL PASSED");
    0
}
