//! Run the same frame probe on both release kernels.
#![no_std]
#![no_main]
#[macro_use]
extern crate user_lib;
use user_lib::{exit,fork,inspect_abi as abi,sleep,snapshot,waitpid_blocking};

fn frames() -> usize {
    let text=snapshot(abi::FREE).unwrap();
    text.lines().find_map(|line| {
        let mut fields=line.split_ascii_whitespace();
        if fields.next()?=="pages" { fields.nth(1)?.parse().ok() } else { None }
    }).unwrap()
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let before=frames();
    let child=fork();
    assert!(child>=0);
    if child==0 { exit(0); }
    for _ in 0..10 {
        assert!(sleep(4)>=0);
        let text=snapshot(abi::PS).unwrap();
        if text.lines().any(|line| {
            let cols: alloc::vec::Vec<_>=line.split_ascii_whitespace().collect();
            cols.len()>2 && cols[0].parse::<isize>().ok()==Some(child) && cols[2]=="ZOMBIE"
        }) { break; }
    }
    let text=snapshot(abi::PS).unwrap();
    assert!(text.lines().any(|line| {
        let mut cols=line.split_ascii_whitespace();
        cols.next().and_then(|c| c.parse::<isize>().ok())==Some(child) && cols.nth(1)==Some("ZOMBIE")
    }));
    let zombie=frames();
    assert_eq!(waitpid_blocking(child,&mut 0),child);
    let reaped=frames();
    assert_eq!(before,reaped);
    assert!(zombie>reaped);
    println!("[zombie-probe] before={} zombie={} reaped={}",before,zombie,reaped);
    0
}

extern crate alloc;
