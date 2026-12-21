#![no_std]
#![no_main]
#[macro_use]
extern crate user_lib;
use user_lib::{clock_us,exit,fork,inspect_abi as abi,snapshot,trace_control,waitpid_blocking,yield_};

fn run(capacity: usize) {
    let op = if capacity == 0 {1} else {0};
    let active = trace_control(op,capacity)==0;
    let start = clock_us();
    let pid = fork();
    assert!(pid>=0);
    if pid==0 {
        for _ in 0..512 { yield_(); }
        exit(0);
    }
    assert_eq!(waitpid_blocking(pid,&mut 0),pid);
    let elapsed = clock_us()-start;
    if active {
        assert_eq!(trace_control(2,0),0);
        assert_eq!(trace_control(3,0),0);
    }
    println!("[trace-cost] capacity={} trace={} elapsed_us={}",capacity,usize::from(active),elapsed);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    print!("[trace-memory] {}",snapshot(abi::RESOURCES).unwrap());
    for capacity in [0,8192,32768] { run(capacity); }
    println!("[trace-mem-probe] ALL PASSED");
    0
}
