use crate::fs::ROOT_INODE;
use crate::mm::user_access;
use crate::task::{
    TaskControlBlock, add_task, current_task, current_user_token, exit_current_and_run_next,
    suspend_current_and_run_next,
};
use crate::timer::get_time_ms;
use alloc::sync::Arc;

pub fn sys_exit(exit_code: i32) -> ! {
    exit_current_and_run_next(exit_code);
    panic!("Unreachable in sys_exit!");
}

pub fn sys_yield() -> isize {
    suspend_current_and_run_next();
    0
}

pub fn sys_get_time() -> isize {
    get_time_ms() as isize
}

pub fn sys_getpid() -> isize {
    current_task().unwrap().pid.0 as isize
}

pub fn sys_fork() -> isize {
    let Some(child) = fork_child(0) else { return -1; };
    let pid = child.pid.0;
    add_task(child);
    pid as isize
}

fn fork_child(child_result: usize) -> Option<Arc<TaskControlBlock>> {
    let current_task = current_task().unwrap();
    let new_task = current_task.fork()?;
    // modify trap context of new_task, because it returns immediately after switching
    let trap_cx = new_task.inner_exclusive_access().get_trap_cx();
    // we do not have to move to next instruction since we have done it before
    trap_cx.x[10] = child_result;
    Some(new_task)
}

#[cfg(feature = "mlfq-accounting-test")]
pub(super) fn sys_start_accounting_experiment(reverse: usize) -> isize {
    let owner = current_task().unwrap().getpid();
    if reverse > 1 || !crate::task::begin_accounting_experiment(owner) {
        return -1;
    }
    // There is no scheduling point in this syscall. Both workers are ready
    // at Q0 before either worker can run, even if a tick is already pending.
    for slot in [reverse, 1 - reverse] {
        let Some(child) = fork_child(slot) else { return -1; };
        crate::task::enqueue_accounting_worker(child, slot);
    }
    2
}

#[cfg(feature = "mlfq-accounting-test")]
pub(super) fn sys_finish_accounting_experiment() -> isize {
    let owner = current_task().unwrap().getpid();
    let Some(runs) = crate::task::take_accounting_experiment(owner) else {
        return -1;
    };
    println!(
        "[accounting] timer_hz={} quantum_units={}",
        crate::device_tree::clock_freq(),
        crate::timer::tick_units()
    );
    for (role, run) in ["continuous", "yielding"].into_iter().zip(runs) {
        println!(
            "[accounting] {} total_cpu={} total_yields={}",
            role, run.cpu, run.yields
        );
        for (level, demotion) in run.demotions.into_iter().enumerate() {
            if let Some(demotion) = demotion {
                println!(
                    "[accounting] {} Q{}->Q{} cpu={} yields={} order={}",
                    role,
                    level,
                    level + 1,
                    demotion.cpu,
                    demotion.yields,
                    demotion.order
                );
            } else if level == 0 {
                println!("[accounting] {} first_demotion=none", role);
            }
        }
    }
    0
}

pub fn sys_exec(path: *const u8) -> isize {
    let token = current_user_token();
    let Some(path) = user_access::path(token, path) else {
        return -1;
    };
    let Some(inode) = ROOT_INODE.find(&path) else {
        return -1;
    };
    if current_task().unwrap().exec(&inode, path).is_some() { 0 } else { -1 }
}

#[cfg(feature = "mlfq-starvation-test")]
pub(super) fn sys_starvation(op: usize, value: usize) -> isize {
    use crate::scheduler::starvation::Role;
    if op == 5 {
        return 1;
    }
    let owner = current_task().unwrap().getpid();
    if op == 4 {
        return match crate::task::take_starvation(owner) {
            Ok((background, front)) => {
                println!(
                    "[starvation] hz={} duration={} bg_cpu={} bg_ready={} bg_max_wait={} bg_boosts={} bg_progress={} bg_dispatches={} progress_500={}",
                    crate::device_tree::clock_freq(),
                    background.duration,
                    background.cpu,
                    background.ready,
                    background.max_wait,
                    background.boosts,
                    background.progress,
                    background.dispatches,
                    background.fixed_progress
                );
                println!(
                    "[starvation] spawned={} exited={} reaped={} failed={} first_q0={} lower_dispatches={} gaps={} response_total={} response_max={}",
                    front.spawned,
                    front.exited,
                    front.reaped,
                    front.failed,
                    front.first_q0,
                    front.lower_dispatches,
                    front.gaps,
                    front.response_total,
                    front.response_max
                );
                if front.failed == 0
                    && front.first_q0 == front.spawned
                    && front.lower_dispatches == 0
                    && front.gaps == 0
                {
                    0
                } else {
                    -1
                }
            }
            Err(code) => code,
        };
    }
    if op == 3 && !(1..512).contains(&value) {
        return -1;
    }
    let status = crate::task::starvation_command(op, owner, value);
    if op == 2 && status == 0 {
        return -2;
    }
    if status != 1 || op == 1 {
        return if matches!(op, 0 | 3) { -1 } else { status };
    }
    let child_result = if op == 3 { value } else { 0 };
    let Some(child) = fork_child(child_result) else { return -1; };
    let pid = child.getpid();
    let role = if op == 0 {
        Role::Background
    } else {
        Role::Foreground
    };
    crate::task::enqueue_starvation(child, role);
    if op == 3 { 0 } else { pid as isize }
}

/// If there is not a child process whose pid is same as given, return -1.
/// Else if there is a child process but it is still running, return -2.
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32, options: usize) -> isize {
    let blocking = match options {
        0 => false,
        1 => true,
        2 => {
            #[cfg(feature = "benchmark")]
            {
                crate::benchmark::default_blocking()
            }
            #[cfg(not(feature = "benchmark"))]
            {
                true
            }
        }
        _ => return -1,
    };
    loop {
        // 有匹配的子进程但尚无可回收者时返回 -2。阻塞模式在内核中等待，唤醒后重新扫描。
        let result = waitpid_once(pid, exit_code_ptr, blocking);
        if result != -2 || !blocking {
            return result;
        }
        crate::task::block_current_on_child(pid);
    }
}

fn waitpid_once(pid: isize, exit_code_ptr: *mut i32, _blocking: bool) -> isize {
    // 先验证退出码的写入位置，避免移除子进程后才发现结果无法交给父进程。
    let Some(mut result) = user_access::buffer(current_user_token(), exit_code_ptr.cast(), 4, true)
    else {
        return -1;
    };
    let task = current_task().unwrap();
    // find a child process

    // ---- access current PCB exclusively
    let mut inner = task.inner_exclusive_access();
    if !inner
        .children
        .iter()
        .any(|p| crate::task::matches_child(pid, p.getpid()))
    {
        return -1;
        // ---- release current PCB
    }
    let pair = inner.children.iter().enumerate().find(|(_, p)| {
        // ++++ temporarily access child PCB exclusively
        crate::task::matches_child(pid, p.getpid()) && p.inner_exclusive_access().is_zombie()
        // ++++ release child PCB
    });
    if let Some((idx, _)) = pair {
        let child = inner.children.remove(idx);
        // confirm that child will be deallocated after being removed from children list
        assert_eq!(Arc::strong_count(&child), 1);
        let found_pid = child.getpid();
        #[cfg(feature = "benchmark")]
        crate::benchmark::reap(child.bench_worker);
        // ++++ temporarily access child PCB exclusively
        let exit_code = child.inner_exclusive_access().exit_code;
        #[cfg(feature = "mlfq-starvation-test")]
        crate::task::starvation_reap(found_pid, exit_code);
        // ++++ release child PCB
        // 退出码可能横跨两个用户页，按页内切片的长度依次写回。
        let bytes = exit_code.to_le_bytes();
        let mut offset = 0;
        for slice in result.buffers.iter_mut() {
            slice.copy_from_slice(&bytes[offset..offset + slice.len()]);
            offset += slice.len();
        }
        #[cfg(feature = "trace")]
        child
            .trace
            .identity(found_pid)
            .lifecycle(crate::trace::Kind::Reap, task.trace.id as i64);
        found_pid as isize
    } else {
        #[cfg(feature = "benchmark")]
        if !_blocking {
            crate::benchmark::wait_retry(&task);
        }
        -2
    }
    // ---- release current PCB automatically
}
