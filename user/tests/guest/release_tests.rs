#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::arch::asm;
use user_lib::{OpenFlags, close, exec, exit, fork, getpid, open, pipe, read, sleep, waitpid_blocking, write, yield_};

fn pressure(op: usize, value: usize) -> isize {
    let result: isize;
    unsafe {
        asm!("ecall", inlateout("a0") op => result, in("a1") value, in("a7") 1100);
    }
    result
}

fn wait(pid: isize) -> i32 {
    let mut status = -1;
    assert!(pid > 0);
    assert_eq!(waitpid_blocking(pid, &mut status), pid);
    status
}

fn memory() {
    // Measure a successful fork while the child keeps its entire address space.
    let before = pressure(3, 0);
    let mut gate = [0; 2];
    assert_eq!(pipe(&mut gate), 0);
    let pid = fork();
    if pid == 0 {
        assert_eq!(close(gate[1]), 0);
        assert_eq!(read(gate[0], &mut [0]), 1);
        exit(0);
    }
    assert!(pid > 0);
    let almost_enough = before - pressure(3, 0) - 1;
    assert!(almost_enough > 12);
    assert_eq!(write(gate[1], b"x"), 1);
    assert_eq!(wait(pid), 0);
    assert_eq!(close(gate[0]), 0);
    assert_eq!(close(gate[1]), 0);
    assert_eq!(pressure(3, 0), before);

    for remaining in [0, 1, 4, 12, almost_enough] {
        assert_eq!(pressure(0, remaining as usize), remaining);
        let pid = getpid();
        assert_eq!(fork(), -1);
        assert_eq!(pressure(3, 0), remaining);
        if remaining <= 12 {
            assert_eq!(exec("baseline_tests\0"), -1);
            assert_eq!(pressure(3, 0), remaining);
        }
        assert_eq!(getpid(), pid);
        assert_eq!(pressure(2, 0), 0);
        assert_eq!(pressure(3, 0), before);
    }

    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    let [reader, writer] = fds;
    let pid = fork();
    if pid == 0 {
        assert_eq!(close(writer), 0);
        let mut byte = [0];
        assert_eq!(read(reader, &mut byte), 1);
        exit(i32::from(byte[0]));
    }
    assert!(pid > 0);
    assert_eq!(close(reader), 0);
    yield_();
    let taken = pressure(1, 2);
    // Save results and release pressure before printing assertion diagnostics.
    let mut failed = [usize::MAX; 2];
    let pipe_result = pipe(&mut failed);
    let fork_result = fork();
    if fork_result == 0 { exit(0); }
    let exec_result = exec("baseline_tests\0");
    let sent = write(writer, &[42]);
    let child_status = if sent == 1 { wait(pid) } else { -1 };
    assert_eq!(pressure(2, 0), 0);
    assert!(taken > 100_000);
    assert_eq!(pipe_result, -1);
    assert_eq!(failed, [usize::MAX; 2]);
    assert_eq!(fork_result, -1);
    assert_eq!(exec_result, -1);
    assert_eq!(child_status, 42);
    assert_eq!(close(writer), 0);
    assert_eq!(pressure(4, 0), 0);
    assert_eq!(pressure(3, 0), before);
    assert_eq!(pipe(&mut fds), 0);
    assert_eq!(close(fds[0]), 0);
    assert_eq!(close(fds[1]), 0);
    assert_eq!(sleep(2), 0);
    println!("[release] frame rollback 0/1/4/12/{} free pages, kernel heap held {} bytes, child woke and exited under pressure", almost_enough, taken);
}

fn elf() {
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    let frames = pressure(3, 0);
    let pid = getpid();
    assert_eq!(exec("elf_invalid\0"), -1);
    assert_eq!(getpid(), pid);
    assert_eq!(pressure(3, 0), frames);
    assert_eq!(write(fds[1], b"E"), 1);
    let mut byte = [0];
    assert_eq!(read(fds[0], &mut byte), 1);
    assert_eq!(&byte, b"E");
    assert_eq!(close(fds[0]), 0);
    assert_eq!(close(fds[1]), 0);

    let child = fork();
    if child == 0 {
        assert_eq!(exec("elf_offset\0"), 0);
        exit(1);
    }
    assert_eq!(wait(child), 42);
    println!("[release] ELF empty segment, cross-page unaligned load, failed exec preserves descriptors");
}

#[repr(align(4096))]
struct Aligned([u8; 4096]);
static BLOCK: Aligned = Aligned([0x5a; 4096]);

fn disk() {
    let recovery = open("recover\0", OpenFlags::CREATE | OpenFlags::RDWR);
    assert!(recovery >= 0);
    let fd = open("fill\0", OpenFlags::CREATE | OpenFlags::RDWR);
    assert!(fd >= 0);
    let mut filled = 0;
    loop {
        let count = write(fd as usize, &BLOCK.0);
        if count < 0 { break; }
        assert_eq!(count, 4096);
        filled += count;
    }
    while write(fd as usize, &BLOCK.0[..512]) == 512 {
        filled += 512;
    }
    assert!(filled > 0);
    assert_eq!(user_lib::file_size("fill\0"), filled);
    assert_eq!(write(recovery as usize, b"x"), -1);
    assert_eq!(user_lib::file_size("recover\0"), 0);
    assert_eq!(close(fd as usize), 0);

    let fd = open("fill\0", OpenFlags::RDONLY);
    let mut bytes = [0; 8];
    assert_eq!(read(fd as usize, &mut bytes), 8);
    assert_eq!(bytes, [0x5a; 8]);
    assert_eq!(close(fd as usize), 0);
    let fd = open("fill\0", OpenFlags::WRONLY | OpenFlags::TRUNC);
    assert!(fd >= 0);
    assert_eq!(close(fd as usize), 0);
    assert_eq!(write(recovery as usize, b"after full"), 10);
    assert_eq!(close(recovery as usize), 0);
    println!("[release] easy-fs disk full at {} file bytes, readable and writable after truncation", filled);
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    memory();
    elf();
    disk();
    println!("[release] ALL PASSED");
    0
}
