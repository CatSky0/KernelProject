// Adapted from rCore-Tutorial-v3 ch6, os/src/task/manager.rs (GPL-3.0).
//! Connects the task layer to the single-core ready-queue policy.

use super::TaskControlBlock;
#[cfg(feature = "mlfq")]
use crate::scheduler::Mlfq as ActivePolicy;
#[cfg(not(feature = "mlfq"))]
use crate::scheduler::RoundRobin as ActivePolicy;
use crate::scheduler::{ReadyReason, SchedulingPolicy};
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use lazy_static::lazy_static;

pub(super) type TaskScheduler = ActivePolicy<Arc<TaskControlBlock>>;
// 阻塞时由任务保存调度信息。MLFQ 交出当前时间片，RR 只需保存空值。
pub(super) type BlockedSlice =
    <TaskScheduler as SchedulingPolicy<Arc<TaskControlBlock>>>::BlockedSlice;

pub(crate) const SCHEDULER_NAME: &str = TaskScheduler::NAME;

lazy_static! {
    pub(super) static ref SCHEDULER: UPSafeCell<TaskScheduler> = {
        #[cfg(all(feature = "mlfq-runtime", not(feature = "mlfq-aging")))]
        let policy = TaskScheduler::new(crate::timer::tick_units());
        #[cfg(feature = "mlfq-aging")]
        let policy = {
            let units = match option_env!("KERNEL_AGING_MS").unwrap_or("200") {
                "off" => usize::MAX,
                value => crate::scheduler::milliseconds_to_units(
                    value.parse().expect("invalid AGING_MS"),
                    crate::device_tree::clock_freq(),
                )
                .expect("AGING_MS is out of range"),
            };
            let policy = TaskScheduler::new(crate::timer::tick_units(), units);
            #[cfg(not(feature = "mlfq-starvation-test"))]
            let policy = policy
                .with_wait_wake_priority(matches!(
                    option_env!("KERNEL_WAIT_WAKE_PRIORITY"),
                    Some("1")
                ))
                .with_q0_demotion_priority(matches!(
                    option_env!("KERNEL_WAIT_WAKE_Q0_DEMOTION"),
                    Some("1")
                ));
            policy
        };
        #[cfg(not(feature = "mlfq-runtime"))]
        let policy = TaskScheduler::new();
        #[cfg(feature = "trace")]
        let policy = {
            // 调度器负责报告队列变化，任务层在这里补充进程身份，供追踪模块记录。
            let mut policy = policy;
            policy.set_trace_hook(|task: &Arc<TaskControlBlock>, now, event| {
                task.trace.queue(task.getpid(), now, event);
            });
            policy
        };
        unsafe { UPSafeCell::new(policy) }
    };
}

/// Enqueue a newly created task in the ready queue.
pub fn add_task(task: Arc<TaskControlBlock>) {
    enqueue_task(task, ReadyReason::New, false);
}

pub(super) fn enqueue_task(task: Arc<TaskControlBlock>, reason: ReadyReason, _polling: bool) {
    #[cfg(feature = "benchmark")]
    {
        match reason {
            ReadyReason::Preempted => crate::benchmark::preempt(task.bench_worker),
            ReadyReason::Yielded if !_polling => crate::benchmark::yielded(&task),
            _ => {}
        }
    }
    let mut scheduler = SCHEDULER.exclusive_access();
    #[cfg(feature = "trace")]
    let identity = task.trace.identity(task.getpid());
    #[cfg(feature = "trace")]
    let watching = identity.active();
    #[cfg(not(feature = "trace"))]
    let watching = false;
    let now = if watching
        || cfg!(any(
            feature = "mlfq-aging",
            feature = "mlfq-starvation-test"
        ))
        || (cfg!(any(
            feature = "mlfq-accounting-test",
            feature = "mlfq-runtime"
        )) && !matches!(reason, ReadyReason::New))
    {
        crate::timer::get_time()
    } else {
        0
    };
    #[cfg(feature = "trace")]
    if watching {
        use crate::trace::Kind;
        match reason {
            ReadyReason::New => {}
            ReadyReason::Yielded => identity.record(now, Kind::Yield, i64::from(_polling), 0),
            ReadyReason::Preempted => {
                identity.record(now, Kind::Preempt, scheduler.preempt_cause() as i64, 0)
            }
        }
    }
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    // 新任务尚未运行。只有让出 CPU 或被抢占的任务，才需要在重新入队前结算运行时间。
    if !matches!(reason, ReadyReason::New) {
        scheduler.account_running(now);
    }
    scheduler.enqueue(task, reason, now);
}

/// Remove the next ready task for dispatch.
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    let now = if cfg!(any(
        feature = "mlfq-aging",
        feature = "mlfq-starvation-test"
    )) {
        crate::timer::get_time()
    } else {
        0
    };
    SCHEDULER.exclusive_access().dequeue(now)
}

#[cfg(not(feature = "deadline-preempt"))]
pub(super) fn on_timer_tick() -> bool {
    let mut scheduler = SCHEDULER.exclusive_access();
    let now = if cfg!(any(
        feature = "mlfq-accounting-test",
        feature = "mlfq-runtime"
    )) {
        crate::timer::get_time()
    } else {
        0
    };
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    scheduler.account_running(now);
    scheduler.on_timer_tick(now)
}

#[cfg(feature = "deadline-preempt")]
pub(super) fn on_deadline_timer(now: usize, periodic: bool) -> bool {
    let mut scheduler = SCHEDULER.exclusive_access();
    scheduler.account_running(now);
    // 周期中断还需检查高优先级队列。单独的预算中断只检查当前时间片是否耗尽。
    if periodic {
        scheduler.on_timer_tick(now)
    } else {
        scheduler.budget_exhausted()
    }
}

pub(super) fn on_block(_task: &TaskControlBlock, _target: isize) -> BlockedSlice {
    let mut scheduler = SCHEDULER.exclusive_access();
    #[cfg(any(
        feature = "trace",
        feature = "mlfq-accounting-test",
        feature = "mlfq-runtime"
    ))]
    let now = crate::timer::get_time();
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    scheduler.account_running(now);
    #[cfg(feature = "trace")]
    _task
        .trace
        .identity(_task.getpid())
        .record(now, crate::trace::Kind::Block, _target as i64, 0);
    scheduler.on_block()
}

pub(super) fn on_wake(
    task: Arc<TaskControlBlock>,
    slice: BlockedSlice,
    _child: &TaskControlBlock,
    child_exited: bool,
) {
    let now = crate::timer::get_time();
    #[cfg(feature = "trace")]
    task.trace.identity(task.getpid()).record(
        now,
        crate::trace::Kind::Wakeup,
        _child.trace.id as i64,
        _child.getpid(),
    );
    SCHEDULER
        .exclusive_access()
        .on_wake(task, slice, now, child_exited);
}

pub(super) fn on_sleep(_task: &TaskControlBlock, _at: usize) -> BlockedSlice {
    let mut scheduler = SCHEDULER.exclusive_access();
    #[cfg(any(feature = "trace", feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    let now = crate::timer::get_time();
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    scheduler.account_running(now);
    let slice = scheduler.on_block();
    #[cfg(feature = "trace")]
    _task.trace.identity(_task.getpid()).record(
        now, crate::trace::Kind::Sleep, _at as i64, trace_budget(&slice),
    );
    slice
}

pub(super) fn on_sleep_wake(task: Arc<TaskControlBlock>, slice: BlockedSlice, _at: usize, now: usize) {
    #[cfg(feature = "trace")]
    task.trace.identity(task.getpid()).record(
        now, crate::trace::Kind::SleepWake, _at as i64, trace_budget(&slice),
    );
    SCHEDULER.exclusive_access().on_wake(task, slice, now, false);
}

pub(super) fn on_pipe_block(_task: &TaskControlBlock, _id: usize, _write: bool) -> BlockedSlice {
    let mut scheduler = SCHEDULER.exclusive_access();
    #[cfg(any(feature = "trace", feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    let now = crate::timer::get_time();
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    scheduler.account_running(now);
    let slice = scheduler.on_block();
    #[cfg(feature = "trace")]
    _task.trace.identity(_task.getpid()).record(
        now, if _write { crate::trace::Kind::PipeWriteBlock } else { crate::trace::Kind::PipeReadBlock },
        _id as i64, trace_budget(&slice),
    );
    slice
}

pub(super) fn on_pipe_wake(task: Arc<TaskControlBlock>, slice: BlockedSlice, _id: usize) {
    let now = crate::timer::get_time();
    #[cfg(feature = "trace")]
    task.trace.identity(task.getpid()).record(
        now, crate::trace::Kind::PipeWake, _id as i64, trace_budget(&slice),
    );
    SCHEDULER.exclusive_access().on_wake(task, slice, now, false);
}

#[cfg(feature = "trace")]
fn trace_budget(_slice: &BlockedSlice) -> usize {
    #[cfg(feature = "mlfq")]
    { _slice.remaining }
    #[cfg(not(feature = "mlfq"))]
    { 0 }
}

pub(super) fn on_exit(
    #[cfg(feature = "trace")] task: &TaskControlBlock,
    #[cfg(feature = "trace")] exit_code: i32,
) {
    let mut scheduler = SCHEDULER.exclusive_access();
    #[cfg(feature = "trace")]
    let identity = task.trace.identity(task.getpid());
    #[cfg(feature = "trace")]
    let watching = identity.active();
    #[cfg(not(feature = "trace"))]
    let watching = false;
    let _now = if watching
        || cfg!(any(
            feature = "mlfq-accounting-test",
            feature = "mlfq-runtime"
        )) {
        crate::timer::get_time()
    } else {
        0
    };
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    scheduler.account_running(_now);
    #[cfg(feature = "trace")]
    identity.record(_now, crate::trace::Kind::Exit, i64::from(exit_code), 0);
    scheduler.on_exit();
}

#[cfg(any(
    feature = "mlfq-accounting-test",
    feature = "mlfq-runtime",
    feature = "trace"
))]
pub(super) fn start_running(
    #[cfg(feature = "trace")] identity: crate::trace::Identity,
    #[cfg(feature = "trace")] previous: usize,
) {
    #[cfg(feature = "trace")]
    let watching = identity.active();
    #[cfg(not(feature = "trace"))]
    let watching = false;
    if watching
        || cfg!(any(
            feature = "mlfq-accounting-test",
            feature = "mlfq-runtime"
        ))
    {
        let now = crate::timer::get_time();
        #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
        SCHEDULER.exclusive_access().start_running(now);
        #[cfg(feature = "trace")]
        identity.record(now, crate::trace::Kind::Dispatch, previous as i64, 0);
    }
}

#[cfg(feature = "mlfq-accounting-test")]
pub(crate) fn begin_accounting_experiment(owner: usize) -> bool {
    SCHEDULER.exclusive_access().begin_experiment(owner)
}

#[cfg(feature = "mlfq-accounting-test")]
pub(crate) fn enqueue_accounting_worker(task: Arc<TaskControlBlock>, slot: usize) {
    SCHEDULER
        .exclusive_access()
        .enqueue_experiment_worker(task, slot, crate::timer::get_time());
}

#[cfg(feature = "mlfq-accounting-test")]
pub(crate) fn take_accounting_experiment(
    owner: usize,
) -> Option<[crate::scheduler::AccountingRun; 2]> {
    SCHEDULER.exclusive_access().take_experiment(owner)
}

#[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
pub(crate) fn scheduler_test_snapshot() -> isize {
    SCHEDULER.exclusive_access().test_snapshot()
}

#[cfg(feature = "mlfq-starvation-test")]
pub(crate) fn starvation_command(op: usize, owner: usize, value: usize) -> isize {
    let mut policy = SCHEDULER.exclusive_access();
    match op {
        0 => isize::from(policy.begin_starvation(owner)),
        1 => policy.starvation_progress(value, crate::timer::get_time()),
        2 => policy.launch_starvation(owner, value, crate::timer::get_time()),
        3 => isize::from(policy.can_spawn_foreground()),
        _ => -1,
    }
}

#[cfg(feature = "mlfq-starvation-test")]
pub(crate) fn enqueue_starvation(
    task: Arc<TaskControlBlock>,
    role: crate::scheduler::starvation::Role,
) {
    let pid = task.getpid();
    SCHEDULER
        .exclusive_access()
        .enqueue_starvation(task, role, pid, crate::timer::get_time());
}

#[cfg(feature = "mlfq-starvation-test")]
pub(crate) fn take_starvation(
    owner: usize,
) -> Result<
    (
        crate::scheduler::starvation::Report,
        crate::scheduler::starvation::Foreground,
    ),
    isize,
> {
    SCHEDULER.exclusive_access().take_starvation(owner)
}

#[cfg(feature = "mlfq-starvation-test")]
pub(crate) fn starvation_reap(pid: usize, exit_code: i32) {
    SCHEDULER.exclusive_access().starvation_reap(pid, exit_code);
}
