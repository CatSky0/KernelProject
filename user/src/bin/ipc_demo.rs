#![no_std]
#![no_main]
#[macro_use]
extern crate user_lib;
use user_lib::{close, exit, fork, pipe, read, sleep, waitpid_blocking, write};

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let mut fd=[0;2];
    assert_eq!(pipe(&mut fd),0);
    let [r,w]=fd;
    let pid=fork();
    assert!(pid>=0);
    if pid==0 {
        close(w);
        println!("[ipc-demo] consumer: waiting for a record");
        let mut record=[0;32];
        let n=read(r,&mut record);
        assert_eq!(n,12);
        println!("[ipc-demo] consumer: {}",core::str::from_utf8(&record[..12]).unwrap());
        assert_eq!(read(r,&mut record),0);
        println!("[ipc-demo] consumer: EOF");
        exit(0);
    }
    close(r);
    assert_eq!(sleep(50),0);
    println!("[ipc-demo] producer: writing and closing the stream");
    assert_eq!(write(w,b"sample #0042"),12);
    assert_eq!(close(w),0);
    let mut code=-1;
    assert_eq!(waitpid_blocking(pid,&mut code),pid);
    assert_eq!(code,0);
    println!("[ipc-demo] ALL PASSED");
    0
}
