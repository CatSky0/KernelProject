#![no_std]
#[macro_use]
pub mod console;
mod lang_items;
mod syscall;
pub mod periodic;

extern crate alloc;
#[macro_use]
extern crate bitflags;

use buddy_system_allocator::LockedHeap;
use core::ptr::addr_of_mut;
use syscall::*;

#[doc(hidden)]
pub use syscall::benchmark_control;
#[doc(hidden)]
pub use syscall::scheduler_test_snapshot;
#[doc(hidden)]
pub use syscall::trace_control;
pub mod gateway;
pub mod ipc_gateway;
#[path = "../../os/src/inspect_abi.rs"]
pub mod inspect_abi;
pub use syscall::{clock_us, file_size, inspect};
pub use syscall::{pipe, pipe_try_read, pipe_try_write};

/// A bounded, single-syscall snapshot, allocated off the small user stack.
pub fn snapshot(op: usize) -> Result<alloc::string::String, isize> {
    let mut bytes = alloc::vec![0; inspect_abi::LIMIT];
    let n = inspect(op, &mut bytes);
    if n < 0 {
        return Err(n);
    }
    bytes.truncate(n as usize);
    alloc::string::String::from_utf8(bytes).map_err(|_| -1)
}

pub fn show(op: usize) {
    match snapshot(op) {
        Ok(s) => print!("{}", s),
        Err(-2) => println!("Snapshot exceeds 8192 bytes"),
        Err(code) => println!("Snapshot error {}", code),
    }
}

pub fn trace_mark(code: usize, value: usize) -> isize {
    syscall::trace_mark(code, value)
}
#[doc(hidden)]
pub use syscall::{finish_accounting_experiment, start_accounting_experiment};
#[doc(hidden)]
pub use syscall::{starvation_probe, sys_waitpid as try_waitpid};

unsafe extern "Rust" {
    fn main() -> i32;
}

const USER_HEAP_SIZE: usize = 32768;

static mut HEAP_SPACE: [u8; USER_HEAP_SIZE] = [0; USER_HEAP_SIZE];

#[global_allocator]
static HEAP: LockedHeap = LockedHeap::empty();

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    unsafe {
        HEAP.lock()
            .init(addr_of_mut!(HEAP_SPACE) as usize, USER_HEAP_SIZE);
    }
    unsafe {
        exit(main());
    }
}

bitflags! {
    pub struct OpenFlags: u32 {
        const RDONLY = 0;
        const WRONLY = 1 << 0;
        const RDWR = 1 << 1;
        const CREATE = 1 << 9;
        const TRUNC = 1 << 10;
    }
}

pub fn open(path: &str, flags: OpenFlags) -> isize {
    sys_open(path, flags.bits)
}
pub fn close(fd: usize) -> isize {
    sys_close(fd)
}
pub fn read(fd: usize, buf: &mut [u8]) -> isize {
    sys_read(fd, buf)
}
pub fn write(fd: usize, buf: &[u8]) -> isize {
    sys_write(fd, buf)
}
pub fn exit(exit_code: i32) -> ! {
    sys_exit(exit_code);
}
pub fn yield_() -> isize {
    sys_yield()
}
pub fn get_time() -> isize {
    sys_get_time()
}
pub fn getpid() -> isize {
    sys_getpid()
}
pub fn fork() -> isize {
    sys_fork()
}
pub fn exec(path: &str) -> isize {
    sys_exec(path)
}
pub fn wait(exit_code: &mut i32) -> isize {
    wait_default(-1, exit_code)
}

pub fn waitpid(pid: usize, exit_code: &mut i32) -> isize {
    wait_default(pid as isize, exit_code)
}

/// Wait for a particular child, or for any child when pid is -1.
pub fn waitpid_blocking(pid: isize, exit_code: &mut i32) -> isize {
    sys_waitpid_options(pid, exit_code as *mut _, 1)
}

fn wait_default(pid: isize, exit_code: &mut i32) -> isize {
    loop {
        match sys_waitpid_options(pid, exit_code as *mut _, 2) {
            -2 => {
                yield_();
            }
            // -1 or a real pid
            exit_pid => return exit_pid,
        }
    }
}
/// Block for a relative millisecond interval. Returns 0 or -1 on overflow.
pub fn sleep_blocking_ms(period_ms: usize) -> isize {
    sys_sleep(inspect_abi::SLEEP_REL_MS, period_ms)
}

/// Block until a CLOCK_US deadline. A past deadline succeeds immediately.
pub fn sleep_until_us(deadline_us: usize) -> isize {
    sys_sleep(inspect_abi::SLEEP_ABS_US, deadline_us)
}

/// Wait for a relative millisecond interval by repeatedly yielding.
pub fn sleep_polling(period_ms: usize) -> isize {
    let Some(at) = period_ms.checked_mul(1000).and_then(|us| clock_us().checked_add(us)) else {
        return -1;
    };
    sleep_polling_until_us(at)
}

/// Absolute deadline counterpart to the yield-based sleep comparison.
pub fn sleep_polling_until_us(deadline_us: usize) -> isize {
    if deadline_us > isize::MAX as usize {
        return -1;
    }
    while clock_us() < deadline_us {
        sys_sleep(inspect_abi::SLEEP_POLL_YIELD, 0);
    }
    0
}

/// Default sleep uses the kernel's timer wait queue.
pub fn sleep(period_ms: usize) -> isize {
    sleep_blocking_ms(period_ms)
}
