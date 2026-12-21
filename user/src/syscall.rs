use crate::inspect_abi as abi;
use core::arch::asm;

pub fn pipe(fds: &mut [usize; 2]) -> isize {
    syscall(abi::PIPE, [fds.as_mut_ptr() as usize, 0, 0])
}

pub fn pipe_try_read(fd: usize, buffer: &mut [u8]) -> isize {
    syscall(abi::PIPE_TRY_READ, [fd, buffer.as_mut_ptr() as usize, buffer.len()])
}

pub fn pipe_try_write(fd: usize, buffer: &[u8]) -> isize {
    syscall(abi::PIPE_TRY_WRITE, [fd, buffer.as_ptr() as usize, buffer.len()])
}

pub fn inspect(op: usize, buf: &mut [u8]) -> isize {
    syscall(abi::INSPECT, [op, buf.as_mut_ptr() as usize, buf.len()])
}

pub fn clock_us() -> usize {
    syscall(abi::TIME_US, [0; 3]) as usize
}

pub fn sys_sleep(operation: usize, value: usize) -> isize {
    syscall(abi::SLEEP, [operation, value, 0])
}

/// Path must be NUL terminated, as for open().
pub fn file_size(path: &str) -> isize {
    syscall(abi::FILE_SIZE, [path.as_ptr() as usize, 0, 0])
}

const SYSCALL_OPEN: usize = 56;
const SYSCALL_CLOSE: usize = 57;
const SYSCALL_READ: usize = 63;
const SYSCALL_WRITE: usize = 64;
const SYSCALL_EXIT: usize = 93;
const SYSCALL_YIELD: usize = 124;
const SYSCALL_GET_TIME: usize = 169;
const SYSCALL_GETPID: usize = 172;
const SYSCALL_FORK: usize = 220;
const SYSCALL_EXEC: usize = 221;
const SYSCALL_WAITPID: usize = 260;
const SYSCALL_TRACE: usize = 1004;
const SYSCALL_SCHEDULER_TEST_SNAPSHOT: usize = 1000;
const SYSCALL_ACCOUNTING_START: usize = 1001;
const SYSCALL_ACCOUNTING_FINISH: usize = 1002;

fn syscall(id: usize, args: [usize; 3]) -> isize {
    let mut ret: isize;
    unsafe {
        asm!(
            "ecall",
            inlateout("x10") args[0] => ret,
            in("x11") args[1],
            in("x12") args[2],
            in("x17") id
        );
    }
    ret
}

pub fn sys_open(path: &str, flags: u32) -> isize {
    syscall(SYSCALL_OPEN, [path.as_ptr() as usize, flags as usize, 0])
}

pub fn sys_close(fd: usize) -> isize {
    syscall(SYSCALL_CLOSE, [fd, 0, 0])
}

pub fn sys_read(fd: usize, buffer: &mut [u8]) -> isize {
    syscall(
        SYSCALL_READ,
        [fd, buffer.as_mut_ptr() as usize, buffer.len()],
    )
}

pub fn sys_write(fd: usize, buffer: &[u8]) -> isize {
    syscall(SYSCALL_WRITE, [fd, buffer.as_ptr() as usize, buffer.len()])
}

pub fn sys_exit(exit_code: i32) -> ! {
    syscall(SYSCALL_EXIT, [exit_code as usize, 0, 0]);
    panic!("sys_exit never returns!");
}

pub fn sys_yield() -> isize {
    syscall(SYSCALL_YIELD, [0, 0, 0])
}

pub fn sys_get_time() -> isize {
    syscall(SYSCALL_GET_TIME, [0, 0, 0])
}

pub fn sys_getpid() -> isize {
    syscall(SYSCALL_GETPID, [0, 0, 0])
}

pub fn sys_fork() -> isize {
    syscall(SYSCALL_FORK, [0, 0, 0])
}

pub fn sys_exec(path: &str) -> isize {
    syscall(SYSCALL_EXEC, [path.as_ptr() as usize, 0, 0])
}

pub fn sys_waitpid(pid: isize, exit_code: *mut i32) -> isize {
    sys_waitpid_options(pid, exit_code, 0)
}

pub fn sys_waitpid_options(pid: isize, exit_code: *mut i32, options: usize) -> isize {
    syscall(SYSCALL_WAITPID, [pid as usize, exit_code as usize, options])
}

pub fn scheduler_test_snapshot() -> isize {
    syscall(SYSCALL_SCHEDULER_TEST_SNAPSHOT, [0; 3])
}

pub fn start_accounting_experiment(reverse: bool) -> isize {
    syscall(SYSCALL_ACCOUNTING_START, [usize::from(reverse), 0, 0])
}

pub fn finish_accounting_experiment() -> isize {
    syscall(SYSCALL_ACCOUNTING_FINISH, [0; 3])
}

pub fn starvation_probe(operation: usize, value: usize) -> isize {
    syscall(1003, [operation, value, 0])
}

pub fn trace_control(operation: usize, argument: usize) -> isize {
    syscall(SYSCALL_TRACE, [operation, argument, 0])
}

pub fn trace_mark(code: usize, value: usize) -> isize {
    syscall(1006, [code, value, 0])
}

pub fn benchmark_control(operation: usize, argument: usize) -> isize {
    syscall(1005, [operation, argument, 0])
}
