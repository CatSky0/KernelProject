// Process lifecycle adapted from rCore-Tutorial-v3 ch6, os/src/task/mod.rs (GPL-3.0).
//! Task management implementation
//!
//! Everything about task management, like starting and switching tasks is
//! implemented here.
//!
//! The ready queue delegates task selection to the configured scheduling policy.
//!
//! A single global instance of [`Processor`] called `PROCESSOR` monitors running
//! task(s) for each core.
//!
//! A single global instance of [`PidAllocator`] called `PID_ALLOCATOR` allocates
//! pid for user apps.
//!
//! Be careful when you see `__switch` ASM function in `switch.S`. Control flow around this function
//! might not be what you expect.
mod context;
mod manager;
pub(crate) mod monitor;
mod pid;
mod processor;
mod sleep_queue;
mod switch;
#[allow(clippy::module_inception)]
#[allow(rustdoc::private_intra_doc_links)]
mod task;

use crate::fs::ROOT_INODE;
use crate::sbi::shutdown;
use crate::scheduler::ReadyReason;
use alloc::sync::Arc;
pub use context::TaskContext;
use lazy_static::*;
use crate::sync::UPSafeCell;
pub(crate) use manager::SCHEDULER_NAME;
use manager::enqueue_task;
#[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
pub(crate) use manager::scheduler_test_snapshot;
pub use manager::{add_task, fetch_task};
#[cfg(feature = "mlfq-accounting-test")]
pub(crate) use manager::{
    begin_accounting_experiment, enqueue_accounting_worker, take_accounting_experiment,
};
#[cfg(feature = "mlfq-starvation-test")]
pub(crate) use manager::{
    enqueue_starvation, starvation_command, starvation_reap, take_starvation,
};
use switch::__switch;
pub(crate) use task::TaskControlBlock;
use task::TaskStatus;

pub use pid::{KernelStack, PidAllocator, PidHandle, pid_alloc};
pub use processor::{
    Processor, current_task, current_trap_cx, current_user_token, run_tasks, schedule,
    take_current_task,
};
/// Yield the running task and let the scheduler select the next ready task.
pub fn suspend_current_and_run_next() {
    return_current_to_ready_queue(ReadyReason::Yielded, false);
}

pub(crate) fn poll_current_and_run_next() {
    return_current_to_ready_queue(ReadyReason::Yielded, true);
}

/// Charge a tick and requeue the current task if the policy requests it.
#[cfg(not(feature = "deadline-preempt"))]
pub(crate) fn on_timer_tick() {
    if manager::on_timer_tick() {
        return_current_to_ready_queue(ReadyReason::Preempted, false);
    }
}

#[cfg(feature = "deadline-preempt")]
pub(crate) fn budget_deadline() -> Option<usize> {
    manager::SCHEDULER.exclusive_access().budget_deadline()
}

#[cfg(feature = "deadline-preempt")]
pub(crate) fn on_deadline_timer(now: usize, periodic: bool) {
    if manager::on_deadline_timer(now, periodic) {
        return_current_to_ready_queue(ReadyReason::Preempted, false);
    }
}

fn return_current_to_ready_queue(reason: ReadyReason, polling: bool) {
    // There must be an application running.
    let task = take_current_task().unwrap();

    // ---- access current TCB exclusively
    let mut task_inner = task.inner_exclusive_access();
    let task_cx_ptr = &mut task_inner.task_cx as *mut TaskContext;
    // Change status to Ready
    task_inner.task_status = TaskStatus::Ready;
    task_inner.usage.stop();
    monitor::requeue(&reason, polling);
    drop(task_inner);
    // ---- release current PCB

    // push back to ready queue.
    enqueue_task(task, reason, polling);
    // jump to scheduling cycle
    schedule(task_cx_ptr);
}

/// pid of usertests app in make run TEST=1
pub const IDLE_PID: usize = 1;

pub(crate) fn matches_child(target: isize, pid: usize) -> bool {
    target == -1 || (target > 0 && target as usize == pid)
}

struct ChildWait {
    target: isize,
    slice: manager::BlockedSlice,
}

struct TimerWait {
    at: usize,
    slice: manager::BlockedSlice,
}

struct PipeWait {
    id: usize,
    write: bool,
    slice: manager::BlockedSlice,
}

pub(crate) fn block_current_on_pipe(id: usize, write: bool) {
    let task = take_current_task().unwrap();
    let slice = manager::on_pipe_block(&task, id, write);
    let mut inner = task.inner_exclusive_access();
    assert!(inner.child_wait.is_none() && inner.timer_wait.is_none() && inner.pipe_wait.is_none());
    inner.pipe_wait = Some(PipeWait { id, write, slice });
    inner.task_status = TaskStatus::Blocked;
    inner.usage.stop();
    let cx = &mut inner.task_cx as *mut TaskContext;
    drop(inner);
    drop(task);
    schedule(cx);
}

pub(crate) fn wake_pipe_waiter(task: Arc<TaskControlBlock>, id: usize, write: bool) -> bool {
    let mut inner = task.inner_exclusive_access();
    // 核对管道编号和读写方向，避免旧的等待记录唤醒正在等其他事件的任务。
    if !inner.pipe_wait.as_ref().is_some_and(|p| p.id == id && p.write == write) {
        return false;
    }
    let wait = inner.pipe_wait.take().unwrap();
    assert!(inner.task_status == TaskStatus::Blocked);
    inner.task_status = TaskStatus::Ready;
    drop(inner);
    manager::on_pipe_wake(task, wait.slice, id);
    true
}

static SLEEPERS: UPSafeCell<sleep_queue::SleepQueue<Arc<TaskControlBlock>>> =
    unsafe { UPSafeCell::new(sleep_queue::SleepQueue::new()) };

pub(crate) fn next_sleep() -> Option<usize> {
    SLEEPERS.exclusive_access().next()
}

pub(crate) fn sleepers() -> usize {
    SLEEPERS.exclusive_access().len()
}

pub(crate) fn sleep_current(at: usize) {
    let task = take_current_task().unwrap();
    let slice = manager::on_sleep(&task, at);
    let mut inner = task.inner_exclusive_access();
    assert!(inner.child_wait.is_none() && inner.timer_wait.is_none() && inner.pipe_wait.is_none());
    inner.timer_wait = Some(TimerWait { at, slice });
    inner.task_status = TaskStatus::Blocked;
    inner.usage.stop();
    let task_cx = &mut inner.task_cx as *mut TaskContext;
    drop(inner);
    // 休眠队列持有任务引用，任务在到期前不参与就绪队列的选择。
    SLEEPERS.exclusive_access().push(at, task);
    monitor::sleep_blocked();
    schedule(task_cx);
    #[cfg(feature = "trace")]
    {
        let task = current_task().unwrap();
        task.trace.identity(task.getpid()).record(
            crate::timer::get_time(), crate::trace::Kind::SleepReturn, at as i64, 0,
        );
    }
}

// 一次可唤醒所有已到期的任务。唤醒只恢复就绪状态，任务重新获得 CPU 后才记录 SLEEP_RETURN。
pub(crate) fn wake_sleepers(now: usize) {
    loop {
        let entry = SLEEPERS.exclusive_access().pop_due(now);
        let Some((at, task)) = entry else { break; };
        let mut inner = task.inner_exclusive_access();
        let wait = inner.timer_wait.take().expect("sleep queue entry without timer wait");
        assert!(inner.task_status == TaskStatus::Blocked && wait.at == at);
        inner.task_status = TaskStatus::Ready;
        drop(inner);
        monitor::sleep_woken();
        manager::on_sleep_wake(task, wait.slice, at, now);
    }
}

#[cfg(feature = "sleep-test-align")]
pub(crate) fn align_test_budget(at: usize, now: usize) -> bool {
    manager::SCHEDULER.exclusive_access().align_test_budget(at, now)
}

/// Called after a failed child scan in the same single-hart syscall.
/// The syscall cannot be preempted between the scan and publishing the wait.
pub(crate) fn block_current_on_child(target: isize) {
    let task = take_current_task().unwrap();
    let slice = manager::on_block(&task, target);
    let mut inner = task.inner_exclusive_access();
    debug_assert!(inner.child_wait.is_none() && inner.timer_wait.is_none() && inner.pipe_wait.is_none());
    inner.child_wait = Some(ChildWait { target, slice });
    inner.task_status = TaskStatus::Blocked;
    inner.usage.stop();
    monitor::blocked();
    let task_cx = &mut inner.task_cx as *mut TaskContext;
    drop(inner);
    // The parent's child list owns this task while its kernel stack is parked.
    drop(task);
    schedule(task_cx);
}

fn wake_child_waiter(parent: Arc<TaskControlBlock>, child: &TaskControlBlock, child_exited: bool) {
    let mut inner = parent.inner_exclusive_access();
    if !inner
        .child_wait
        .as_ref()
        .is_some_and(|wait| matches_child(wait.target, child.getpid()))
    {
        return;
    }
    let wait = inner.child_wait.take().unwrap();
    debug_assert!(inner.task_status == TaskStatus::Blocked);
    inner.task_status = TaskStatus::Ready;
    monitor::woken();
    drop(inner);
    manager::on_wake(parent, wait.slice, child, child_exited);
}

/// Exit the current 'Running' task and run the next task in task list.
pub fn exit_current_and_run_next(exit_code: i32) {
    // take from Processor
    let task = take_current_task().unwrap();

    let pid = task.getpid();
    if pid == IDLE_PID {
        easy_fs::block_cache_sync_all();
        println!(
            "[kernel] Idle process exit with exit_code {} ...",
            exit_code
        );
        if exit_code != 0 {
            //crate::sbi::shutdown(255); //255 == -1 for err hint
            shutdown(true)
        } else {
            //crate::sbi::shutdown(0); //0 for success hint
            shutdown(false)
        }
    }

    manager::on_exit(
        #[cfg(feature = "trace")]
        &task,
        #[cfg(feature = "trace")]
        exit_code,
    );
    // Exit accounting has completed and released the scheduler borrow.
    #[cfg(feature = "trace")]
    crate::trace::owner_exited(task.trace.id);

    // **** access current TCB exclusively
    let mut inner = task.inner_exclusive_access();
    // Change status to Zombie
    inner.task_status = TaskStatus::Zombie;
    inner.usage.stop();
    // Record exit code
    inner.exit_code = exit_code;
    let parent = inner.parent.clone();
    // do not move to its parent but under initproc

    // ++++++ access initproc TCB exclusively
    // 已退出的子进程被 initproc 接管后不会再次退出，需要在接管时检查能否唤醒 initproc。
    let adopted_zombie = {
        let mut initproc_inner = INITPROC.inner_exclusive_access();
        let mut adopted_zombie = None;
        for child in inner.children.iter() {
            let mut child_inner = child.inner_exclusive_access();
            child_inner.parent = Some(Arc::downgrade(&INITPROC));
            if adopted_zombie.is_none()
                && child_inner.is_zombie()
                && initproc_inner
                    .child_wait
                    .as_ref()
                    .is_some_and(|wait| matches_child(wait.target, child.getpid()))
            {
                adopted_zombie = Some(child.clone());
            }
            initproc_inner.children.push(child.clone());
        }
        adopted_zombie
    };
    // ++++++ release parent PCB

    inner.children.clear();
    // 退出时释放文件和用户地址空间，保留退出码等信息，供父进程稍后通过 waitpid 回收。
    let files = core::mem::take(&mut inner.fd_table);
    // deallocate user space
    let address_space = inner.take_address_space();
    drop(inner);
    drop(files);
    drop(address_space);
    if let Some(parent) = parent.and_then(|parent| parent.upgrade()) {
        wake_child_waiter(parent, &task, true);
    }
    if let Some(child) = adopted_zombie {
        wake_child_waiter(INITPROC.clone(), &child, false);
    }
    // **** release current PCB
    // drop task manually to maintain rc correctly
    drop(task);
    // we do not have to save task context
    let mut _unused = TaskContext::zero_init();
    schedule(&mut _unused as *mut _);
}

lazy_static! {
    ///Globle process that init user shell
    pub static ref INITPROC: Arc<TaskControlBlock> = Arc::new({
        let inode = ROOT_INODE.find("initproc").expect("missing initproc");
        TaskControlBlock::new(&inode)
    });
}
fn reserve_task_slots(count: usize) -> Option<()> {
    // Wakeups, preemption and child adoption must work even with a full heap.
    manager::SCHEDULER.exclusive_access().reserve_tasks(count)?;
    SLEEPERS.exclusive_access().reserve_tasks(count)?;
    let mut init = INITPROC.inner_exclusive_access();
    let additional = count.saturating_sub(init.children.len());
    init.children.try_reserve(additional).ok()
}

///Add init process to the manager
pub fn add_initproc() {
    reserve_task_slots(1).expect("reserve initproc queue space");
    add_task(INITPROC.clone());
}
