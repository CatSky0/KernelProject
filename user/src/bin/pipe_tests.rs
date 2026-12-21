#![no_std]
#![no_main]
#[macro_use]
extern crate user_lib;
use user_lib::{close, exec, exit, fork, inspect_abi as abi, pipe, pipe_try_read, pipe_try_write,
               read, sleep, trace_control, waitpid_blocking, write};

fn make() -> [usize; 2] {
    let mut fd = [usize::MAX; 2];
    assert_eq!(pipe(&mut fd), 0);
    fd
}

fn reap(pid: isize) -> i32 {
    assert!(pid > 0);
    let mut code = -99;
    assert_eq!(waitpid_blocking(pid, &mut code), pid);
    code
}

fn raw(id: usize, a: usize, b: usize, c: usize) -> isize {
    let n: isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") a => n, in("a1") b, in("a2") c, in("a7") id);
    }
    n
}

#[repr(align(4096))]
struct Pages([u8; 8192]);
static mut BUFFER: Pages = Pages([0; 8192]);

fn transfer() {
    let [r,w] = make();
    assert_eq!(raw(abi::PIPE, usize::MAX - 7, 0, 0), -1);
    assert_eq!(raw(abi::PIPE, 1, 0, 0), -1);
    assert_eq!(raw(63, r, usize::MAX - 2, 8), -1);
    assert_eq!(raw(64, w, 1, 8), -1);
    assert_eq!(read(usize::MAX, &mut [0]), -1);
    assert_eq!(close(usize::MAX), -1);
    assert_eq!(read(w, &mut [0]), -1);
    assert_eq!(write(r, b"x"), -1);
    assert_eq!(read(r, &mut []), 0);
    assert_eq!(write(w, &[]), 0);
    assert_eq!(pipe_try_read(r, &mut [0]), abi::PIPE_WOULD_BLOCK);

    let pid = fork();
    assert!(pid >= 0);
    let page = unsafe { &mut (*core::ptr::addr_of_mut!(BUFFER)).0 };
    let bytes = &mut page[4091..5092];
    if pid == 0 {
        assert_eq!(close(r),0);
        assert_eq!(sleep(6),0);
        for (i, byte) in bytes.iter_mut().enumerate() { *byte = (i % 251) as u8; }
        let mut pos = 0;
        while pos < bytes.len() {
            let n = write(w, &bytes[pos..]);
            assert!(n > 0);
            pos += n as usize;
        }
        // Normal exit closes the last writer.
        exit(37);
    }
    assert_eq!(close(w),0);
    let mut pos = 0;
    loop {
        let mut extra = [0];
        let end = (pos + 43usize).min(bytes.len());
        let dst = if pos == bytes.len() { &mut extra[..] } else { &mut bytes[pos..end] };
        let n = read(r, dst);
        assert!(n >= 0);
        if n == 0 { break; }
        pos += n as usize;
        assert!(pos <= bytes.len());
    }
    assert_eq!(pos,bytes.len());
    assert!(bytes.iter().enumerate().all(|(i,b)| *b == (i % 251) as u8));
    assert_eq!(close(r),0);
    assert_eq!(reap(pid),37);
}

fn peer_closes() {
    let [r,w] = make();
    assert_eq!(write(w,&[1;256]),256);
    assert_eq!(pipe_try_write(w,&[1]),abi::PIPE_WOULD_BLOCK);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(close(r),0);
        assert_eq!(write(w,b"blocked"),abi::PIPE_BROKEN);
        exit(41);
    }
    assert_eq!(close(w),0);
    assert_eq!(sleep(12),0);
    assert_eq!(close(r),0);
    assert_eq!(reap(pid),41);

    let [r,w] = make();
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(close(r),0);
        assert_eq!(sleep(3),0);
        // Deliberate user-mode trap to verify descriptor cleanup on fault.
        unsafe { core::arch::asm!(".word 0", options(noreturn)); }
    }
    assert_eq!(close(w),0);
    assert_eq!(read(r,&mut [0]),0);
    assert_eq!(close(r),0);
    assert_eq!(reap(pid),-3);
}

fn many_ends() {
    let [r,w] = make();
    let mut readers = [0;2];
    for p in &mut readers {
        *p = fork();
        assert!(*p >= 0);
        if *p == 0 {
            assert_eq!(close(w),0);
            let mut seen = 0;
            let mut byte = [0];
            loop {
                match read(r,&mut byte) {
                    0 => break,
                    1 => {
                        let bit=1 << byte[0];
                        assert_eq!(seen & bit,0);
                        seen |= bit;
                    }
                    _ => panic!("reader"),
                }
            }
            exit(seen);
        }
    }
    let mut writers = [0;2];
    for (i,p) in writers.iter_mut().enumerate() {
        *p = fork();
        assert!(*p >= 0);
        if *p == 0 {
            assert_eq!(close(r),0);
            for value in i*10..i*10+10 {
                assert_eq!(write(w,&[value as u8]),1);
                assert_eq!(sleep(1),0);
            }
            exit(0);
        }
    }
    assert_eq!(close(w),0);
    assert_eq!(close(r),0);
    for pid in writers { assert_eq!(reap(pid),0); }
    let a = reap(readers[0]);
    let b = reap(readers[1]);
    assert_eq!(a & b,0);
    assert_eq!(a | b,(1<<20)-1);
}

fn exec_inherits() {
    let [r,w] = make();
    assert_eq!((r,w),(3,4));
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(close(r),0);
        exec("pipe_exec_probe\0");
        exit(100);
    }
    assert_eq!(close(w),0);
    let mut word = [0; 4];
    assert_eq!(read(r,&mut word),4);
    assert_eq!(&word,b"exec");
    assert_eq!(read(r,&mut word),0);
    assert_eq!(close(r),0);
    assert_eq!(reap(pid),0);
}

fn suite() -> i32 {
    transfer();
    peer_closes();
    many_ends();
    exec_inherits();
    0
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let captured = trace_control(0,8192) == 0;
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 { exit(suite()); }
    assert_eq!(reap(pid),0);
    if captured {
        assert_eq!(trace_control(2,0),0);
        assert_eq!(trace_control(3,0),0);
    }
    println!("[pipe-tests] ALL PASSED");
    0
}
