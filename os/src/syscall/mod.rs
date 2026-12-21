//! Implementation of syscalls
//!
//! The single entry point to all system calls, [`syscall()`], is called
//! whenever userspace wishes to perform a system call using the `ecall`
//! instruction. In this case, the processor raises an 'Environment call from
//! U-mode' exception, which is handled as one of the cases in
//! [`crate::trap::trap_handler`].
//!
//! For clarity, each single syscall is implemented as its own function, named
//! `sys_` then the name of the syscall. You can find functions like this in
//! submodules, and you should also implement syscalls this way.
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
#[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
const SYSCALL_SCHEDULER_TEST_SNAPSHOT: usize = 1000;
#[cfg(feature = "mlfq-accounting-test")]
const SYSCALL_ACCOUNTING_START: usize = 1001;
#[cfg(feature = "mlfq-accounting-test")]
const SYSCALL_ACCOUNTING_FINISH: usize = 1002;
#[cfg(feature = "mlfq-starvation-test")]
const SYSCALL_STARVATION: usize = 1003;
#[cfg(feature = "trace")]
const SYSCALL_TRACE: usize = 1004;
#[cfg(feature = "trace")]
const SYSCALL_TRACE_MARK: usize = 1006;
#[cfg(feature = "benchmark")]
const SYSCALL_BENCHMARK: usize = 1005;

mod fs;
mod process;
#[cfg(feature = "release-pressure-test")]
mod release_pressure;

use crate::inspect_abi as abi;
use fs::*;
use process::*;
/// handle syscall exception with `syscall_id` and other arguments
pub fn syscall(syscall_id: usize, args: [usize; 3]) -> isize {
    match syscall_id {
        #[cfg(feature = "release-pressure-test")]
        1100 => release_pressure::control(args[0], args[1]),
        abi::INSPECT => crate::task::monitor::inspect(args[0], args[1], args[2]),
        abi::TIME_US => crate::task::monitor::micros(crate::timer::get_time()) as isize,
        abi::SLEEP => match (args[0], args[1], args[2]) {
            (abi::SLEEP_REL_MS | abi::SLEEP_ABS_US, value, 0) => {
                let now = crate::timer::get_time();
                let Some(at) = crate::timer::sleep_at(now, value, args[0] == abi::SLEEP_ABS_US) else {
                    return -1;
                };
                if at > crate::timer::get_time() {
                    crate::task::sleep_current(at);
                }
                0
            }
            (abi::SLEEP_POLL_YIELD, 0, 0) => {
                crate::task::monitor::sleep_poll_yield();
                sys_yield()
            }
            #[cfg(feature = "sleep-test-align")]
            (3, 0, 0) => crate::timer::align_test_event(),
            _ => -1,
        },
        abi::FILE_SIZE => sys_file_size(args[0] as *const u8),
        abi::PIPE => sys_pipe(args[0] as *const u8),
        abi::PIPE_TRY_READ => sys_read_mode(args[0], args[1] as *const u8, args[2], true),
        abi::PIPE_TRY_WRITE => sys_write_mode(args[0], args[1] as *const u8, args[2], true),
        #[cfg(feature = "benchmark")]
        SYSCALL_BENCHMARK => {
            crate::benchmark::control(&crate::task::current_task().unwrap(), args[0], args[1])
        }
        SYSCALL_OPEN => sys_open(args[0] as *const u8, args[1] as u32),
        SYSCALL_CLOSE => sys_close(args[0]),
        SYSCALL_READ => sys_read(args[0], args[1] as *const u8, args[2]),
        SYSCALL_WRITE => sys_write(args[0], args[1] as *const u8, args[2]),
        SYSCALL_EXIT => sys_exit(args[0] as i32),
        SYSCALL_YIELD => sys_yield(),
        SYSCALL_GET_TIME => sys_get_time(),
        SYSCALL_GETPID => sys_getpid(),
        SYSCALL_FORK => sys_fork(),
        SYSCALL_EXEC => sys_exec(args[0] as *const u8),
        SYSCALL_WAITPID => sys_waitpid(args[0] as isize, args[1] as *mut i32, args[2]),
        #[cfg(feature = "trace")]
        SYSCALL_TRACE_MARK => crate::trace::mark(args[0], args[1]),
        #[cfg(feature = "trace")]
        SYSCALL_TRACE => crate::trace::control(
            crate::task::current_task().unwrap().trace.id,
            args[0],
            args[1],
        ),
        #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
        SYSCALL_SCHEDULER_TEST_SNAPSHOT => crate::task::scheduler_test_snapshot(),
        #[cfg(feature = "mlfq-accounting-test")]
        SYSCALL_ACCOUNTING_START => sys_start_accounting_experiment(args[0]),
        #[cfg(feature = "mlfq-accounting-test")]
        SYSCALL_ACCOUNTING_FINISH => sys_finish_accounting_experiment(),
        #[cfg(feature = "mlfq-starvation-test")]
        SYSCALL_STARVATION => sys_starvation(args[0], args[1]),
        _ => -1,
    }
}
