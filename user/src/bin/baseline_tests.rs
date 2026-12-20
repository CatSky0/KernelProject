#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate user_lib;

use alloc::vec;
use core::{
    arch::asm,
    ptr::{addr_of_mut, read_volatile, write_volatile},
};
use user_lib::{
    OpenFlags, close, exec, exit, fork, get_time, getpid, open, read, waitpid, write, yield_,
};

static mut FORK_WORD: usize = 0x2468;

#[repr(align(4096))]
struct PageBuffer([u8; 8192]);
static mut CROSS_PAGE: PageBuffer = PageBuffer([0; 8192]);

fn raw(number: usize, arguments: [usize; 3]) -> isize {
    let result: isize;
    unsafe {
        asm!("ecall", in("a7") number,
            inlateout("a0") arguments[0] => result,
            in("a1") arguments[1], in("a2") arguments[2]);
    }
    result
}

fn reap(pid: isize, expected: i32) {
    assert!(pid > 0);
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, expected);
    assert_eq!(
        raw(260, [pid as usize, &mut code as *mut i32 as usize, 0]),
        -1
    );
}

fn fault(action: fn(), expected: i32) {
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        action();
        exit(99);
    }
    reap(pid, expected);
}

fn process_tests() {
    let parent = getpid();
    let mut previous = -1;
    let mut reused = false;
    for iteration in 0..48 {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            assert_ne!(getpid(), parent);
            unsafe {
                write_volatile(addr_of_mut!(FORK_WORD), 0x9876);
            }
            exit(iteration);
        }
        assert_eq!(unsafe { read_volatile(addr_of_mut!(FORK_WORD)) }, 0x2468);
        reused |= previous == pid;
        previous = pid;
        reap(pid, iteration);
    }
    assert!(reused);
    let child = fork();
    if child == 0 {
        assert_eq!(exec("missing_program\0"), -1);
        exec("hello_world\0");
        exit(99);
    }
    reap(child, 0);
    println!("[baseline] process, fork isolation, exec, wait and PID reuse OK");
}

fn file_tests() {
    let data = (0..12000)
        .map(|index| (index % 251) as u8)
        .collect::<alloc::vec::Vec<_>>();
    let descriptor = open(
        "baseline_data\0",
        OpenFlags::CREATE | OpenFlags::RDWR | OpenFlags::TRUNC,
    );
    assert!(descriptor >= 0);
    assert_eq!(write(descriptor as usize, &data), data.len() as isize);
    assert_eq!(close(descriptor as usize), 0);
    // Both open paths must reject read-only truncation. The full data
    // comparison below also checks that neither attempt changed the file.
    for flags in [
        OpenFlags::RDONLY | OpenFlags::TRUNC,
        OpenFlags::RDONLY | OpenFlags::CREATE | OpenFlags::TRUNC,
    ] {
        assert_eq!(open("baseline_data\0", flags), -1);
    }
    let descriptor = open("baseline_data\0", OpenFlags::CREATE | OpenFlags::RDONLY);
    let mut actual = vec![0; data.len()];
    assert_eq!(read(descriptor as usize, &mut actual), data.len() as isize);
    assert_eq!(actual, data);
    assert_eq!(read(descriptor as usize, &mut actual[..1]), 0);
    assert_eq!(write(descriptor as usize, b"x"), -1);
    assert_eq!(close(descriptor as usize), 0);
    let descriptor = open("baseline_data\0", OpenFlags::TRUNC | OpenFlags::WRONLY);
    assert!(descriptor >= 0);
    close(descriptor as usize);
    let descriptor = open("baseline_data\0", OpenFlags::RDONLY);
    assert_eq!(read(descriptor as usize, &mut actual), 0);
    close(descriptor as usize);
    let descriptor = open("plain_text\0", OpenFlags::CREATE | OpenFlags::WRONLY);
    assert_eq!(write(descriptor as usize, b"not an ELF"), 10);
    close(descriptor as usize);
    assert_eq!(exec("plain_text\0"), -1);
    println!("[baseline] cross-page file I/O, CREATE, TRUNC, EOF and invalid exec OK");
}

fn argument_tests() {
    assert_eq!(raw(9999, [0; 3]), -1);
    assert_eq!(raw(64, [1, 0, 1]), -1);
    assert_eq!(raw(64, [1, 0x80200000, 1]), -1);
    assert_eq!(raw(64, [1, b"x".as_ptr() as usize | (1usize << 39), 1]), -1);
    assert_eq!(raw(64, [1, b"x".as_ptr() as usize, usize::MAX]), -1);
    assert_eq!(raw(56, [0, 0, 0]), -1);
    assert_eq!(
        raw(
            56,
            [b"plain_text\0".as_ptr() as usize, u32::MAX as usize, 0]
        ),
        -1
    );
    assert_eq!(raw(221, [0, 0, 0]), -1);
    assert_eq!(write(usize::MAX, b"x"), -1);
    assert_eq!(close(usize::MAX), -1);
    let descriptor = open("plain_text\0", OpenFlags::RDONLY);
    assert_eq!(
        raw(63, [descriptor as usize, b"readonly".as_ptr() as usize, 1]),
        -1
    );
    close(descriptor as usize);
    assert_eq!(raw(63, [0, 0, 0]), 0);
    assert_eq!(raw(64, [1, 0, 0]), 0);
    assert_eq!(write(1, &[0xff]), 1);
    let child = fork();
    if child == 0 {
        exit(19);
    }
    assert!(child > 0);
    assert_eq!(raw(260, [child as usize, 0, 0]), -1);
    let pointer = unsafe { addr_of_mut!(CROSS_PAGE.0).cast::<u8>().add(4094) };
    loop {
        let result = raw(260, [child as usize, pointer as usize, 0]);
        if result == -2 {
            yield_();
        } else {
            assert_eq!(result, child);
            break;
        }
    }
    let bytes: [u8; 4] = unsafe { core::slice::from_raw_parts(pointer, 4) }
        .try_into()
        .unwrap();
    assert_eq!(i32::from_le_bytes(bytes), 19);
    println!("[baseline] bad syscall arguments and cross-page wait result OK");
}

fn protection_tests() {
    fault(
        || unsafe {
            asm!("sd zero, 0(zero)");
        },
        -2,
    );
    fault(
        || unsafe {
            write_volatile(0x80200000 as *mut u8, 1);
        },
        -2,
    );
    fault(
        || unsafe {
            write_volatile(0xffff_ffff_ffff_e000 as *mut u8, 1);
        },
        -2,
    );
    fault(
        || unsafe {
            write_volatile(protection_tests as *const () as *mut u8, 1);
        },
        -2,
    );
    fault(
        || unsafe {
            asm!("sret", options(noreturn));
        },
        -3,
    );
    println!("[baseline] null/kernel/trap-context/text protection and illegal instruction OK");
}

fn put(name: &str, data: &[u8]) {
    let descriptor = open(
        name,
        OpenFlags::CREATE | OpenFlags::WRONLY | OpenFlags::TRUNC,
    );
    assert!(descriptor >= 0);
    assert_eq!(write(descriptor as usize, data), data.len() as isize);
    close(descriptor as usize);
}

fn marked(name: &str) -> bool {
    let descriptor = open(name, OpenFlags::RDONLY);
    assert!(descriptor >= 0);
    let mut byte = [0];
    let result = read(descriptor as usize, &mut byte);
    close(descriptor as usize);
    result == 1
}

fn inspection_tests() {
    use user_lib::{clock_us, file_size, inspect, inspect_abi as abi};
    let before = clock_us();
    let bytes = unsafe { &mut (*addr_of_mut!(CROSS_PAGE)).0 };
    assert_eq!(inspect(abi::INFO, &mut bytes[..2]), -2);
    assert_eq!(inspect(abi::INFO, &mut bytes[..0]), -1);
    assert_eq!(inspect(usize::MAX, bytes), -1);
    assert_eq!(raw(abi::INSPECT, [abi::PS, usize::MAX, 64]), -1);
    assert_eq!(
        raw(
            abi::INSPECT,
            [abi::PS, bytes.as_ptr() as usize, abi::LIMIT + 1]
        ),
        -1
    );
    let cross = &mut bytes[4093..];
    for op in [abi::INFO, abi::PS, abi::SCHED, abi::FREE, abi::FILES] {
        let n = inspect(op, cross);
        assert!(n > 3);
        let s = core::str::from_utf8(&cross[..n as usize]).unwrap();
        assert!(s.ends_with('\n'));
        if op == abi::PS {
            assert!(s.contains("baseline_tests"));
        }
    }
    assert!(file_size("hello_world\0") > 0);
    assert_eq!(file_size("missing_program\0"), -1);
    assert!(clock_us() >= before);
    println!("[baseline] inspection, bounds and cross-page output OK");
}

fn preemption_test() {
    put("timer_ready\0", b"");
    put("timer_done\0", b"");
    let first = fork();
    assert!(first >= 0);
    if first == 0 {
        let start = get_time();
        while !marked("timer_ready\0") {
            assert!(get_time() - start < 3000);
        }
        let start = get_time();
        while get_time() - start < 250 {
            core::hint::spin_loop();
        }
        assert!(marked("timer_done\0"));
        exit(0);
    }
    let second = fork();
    assert!(second >= 0);
    if second == 0 {
        put("timer_done\0", b"x");
        exit(0);
    }
    put("timer_ready\0", b"x");
    reap(first, 0);
    reap(second, 0);
    println!("[baseline] timer preemption without voluntary yield OK");
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    println!("[baseline] START");
    process_tests();
    file_tests();
    argument_tests();
    inspection_tests();
    protection_tests();
    preemption_test();
    println!("[baseline] ALL PASSED");
    0
}
