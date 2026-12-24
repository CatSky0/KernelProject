//! Fixed-buffer capture of new descendants of a single experiment owner.

mod buffer;
mod event;

use self::buffer::Buffer;
use self::event::Event;
#[cfg(feature = "mlfq-aging")]
pub(crate) use self::event::WaitWakeDecision;
pub(crate) use self::event::{Cause, Kind, QueueEvent};
use crate::sync::UPSafeCell;
use crate::timer::get_time;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub(crate) fn capacity() -> (usize, usize) {
    (buffer::MAX_CAPACITY, buffer::SLOT_BYTES)
}

static NEXT_TASK: AtomicUsize = AtomicUsize::new(1);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
// Only the single hart accesses the buffer and no capture operation schedules.
static TRACE: UPSafeCell<Buffer> = unsafe { UPSafeCell::new(Buffer::new()) };

pub(crate) struct TaskTrace {
    pub(crate) id: usize,
    session: usize,
    level: AtomicUsize,
}

#[derive(Clone, Copy)]
pub(crate) struct Identity {
    pub(crate) id: usize,
    pid: usize,
    session: usize,
    level: usize,
}

impl TaskTrace {
    pub(crate) fn new(parent: Option<&Self>) -> Self {
        let id = NEXT_TASK
            .try_update(Relaxed, Relaxed, |id| {
                id.checked_add(1).filter(|next| *next <= i64::MAX as usize)
            })
            .expect("task identity exhausted");
        let active = ACTIVE.load(Relaxed);
        // 当前会话只纳入采集者新建的后代，既有无关任务不会自动加入。
        let session = if active != 0
            && parent.is_some_and(|parent| {
                parent.session == active
                    || TRACE
                        .exclusive_access()
                        .capture
                        .as_ref()
                        .is_some_and(|capture| capture.owner == parent.id)
            }) {
            active
        } else {
            0
        };
        Self {
            id,
            session,
            level: AtomicUsize::new(0),
        }
    }

    pub(crate) fn identity(&self, pid: usize) -> Identity {
        Identity {
            id: self.id,
            pid,
            session: self.session,
            level: self.level.load(Relaxed),
        }
    }

    pub(crate) fn queue(&self, pid: usize, now: usize, event: QueueEvent) {
        if self.session == 0 || self.session != ACTIVE.load(Relaxed) {
            return;
        }
        let (kind, level, arg) = match event {
            QueueEvent::Ready(level) => (Kind::Ready, level, 0),
            #[cfg(feature = "mlfq-aging")]
            QueueEvent::WaitWake { outcome, remaining } => {
                self.identity(pid)
                    .record(now, Kind::WaitWake, outcome as i64, remaining);
                return;
            }
            #[cfg(feature = "mlfq")]
            QueueEvent::Demote { from, to } => (Kind::Demote, to, from as i64),
            #[cfg(feature = "mlfq-aging")]
            QueueEvent::Promote { from } => (Kind::Promote, 0, from as i64),
        };
        self.level.store(level, Relaxed);
        self.identity(pid).record(now, kind, arg, 0);
    }
}

impl Identity {
    // 同时校验会话轮次，避免上一轮任务向新一轮采集写入事件。
    pub(crate) fn active(self) -> bool {
        self.session != 0 && self.session == ACTIVE.load(Relaxed)
    }

    pub(crate) fn record(self, now: usize, kind: Kind, arg0: i64, arg1: usize) {
        if self.active() {
            TRACE.exclusive_access().record(
                self.session,
                Event {
                    seq: 0,
                    time: now,
                    pid: self.pid,
                    task: self.id,
                    kind,
                    level: self.level,
                    arg0,
                    arg1,
                },
            );
        }
    }

    pub(crate) fn lifecycle(self, kind: Kind, arg0: i64) {
        if self.active() {
            self.record(get_time(), kind, arg0, 0);
        }
    }
}

/// Allow a captured descendant to log an application event in its own lifecycle.
// 用户标记使用调用者自身身份，不能指定其他任务的生命周期。
pub(crate) fn mark(code: usize, value: usize) -> isize {
    if !(1..=i64::MAX as usize).contains(&code) {
        return -1;
    }
    let task = crate::task::current_task().unwrap();
    let identity = task.trace.identity(task.getpid());
    if !identity.active() {
        return -1;
    }
    identity.record(get_time(), Kind::Mark, code as i64, value);
    0
}

/// Release a session whose owner left before the explicit release syscall.
/// An unclosed capture is discarded without publishing a partial trace.
pub(crate) fn owner_exited(owner: usize) {
    if TRACE.exclusive_access().release_owner(owner) {
        ACTIVE.store(0, Relaxed);
    }
}

pub(crate) fn control(owner: usize, op: usize, arg: usize) -> isize {
    let mut buffer = TRACE.exclusive_access();
    match (op, arg) {
        (0, 1..) | (1, 0) => {
            let Some(session) = buffer.begin(owner, arg, get_time()) else {
                return -1;
            };
            if arg != 0 {
                ACTIVE.store(session, Relaxed);
            }
        }
        // 只有会话所有者可停止采集，先冻结记录，再通过串口统一导出。
        (2, 0) => {
            let Some(capture) = buffer
                .capture
                .as_mut()
                .filter(|c| c.owner == owner && c.end.is_none())
            else {
                return -1;
            };
            capture.end = Some(get_time());
            ACTIVE.store(0, Relaxed);
            #[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
            let overruns = capture.restore_overruns().expect("active capture owns its snapshot");
            let capture = buffer.capture.as_ref().unwrap();
            #[cfg(feature = "deadline-metrics")]
            {
                let mut counts = crate::timer::statistics();
                for (total, start) in counts.iter_mut().zip(capture.timer_start) {
                    *total -= start;
                }
                let [interrupts, periodic, budget, both, early, programs, late_sum,
                     sleep, sleep_only, triple, idle, idle_ticks, idle_fires] = counts;
                println!(
                    "GWTIMER session={} deadline={} interrupts={} periodic={} budget={} both={} early={} programs={} late_sum={}",
                    capture.session, usize::from(cfg!(feature = "deadline-preempt")),
                    interrupts, periodic, budget, both, early, programs, late_sum,
                );
                println!(
                    "GWSLEEP session={} sleep={} sleep_only={} triple={} idle={} idle_ticks={} idle_fires={}",
                    capture.session, sleep, sleep_only, triple, idle, idle_ticks, idle_fires,
                );
            }
            // Separate records outside the frozen KTRACE v1 stream.
            #[cfg(feature = "gateway-stats")]
            println!(
                "GWEVAL session={} policy={} aging_ms={} wake={} q0={} tick={}",
                capture.session,
                crate::task::SCHEDULER_NAME,
                option_env!("KERNEL_AGING_MS").unwrap_or("200"),
                option_env!("KERNEL_WAIT_WAKE_PRIORITY").unwrap_or("0"),
                option_env!("KERNEL_WAIT_WAKE_Q0_DEMOTION").unwrap_or("0"),
                crate::timer::tick_units()
            );
            #[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
            for (q, [n, sum, peak]) in overruns.into_iter().enumerate() {
                println!("GWEXCESS q={} n={} sum={} max={}", q, n, sum, peak);
            }
            println!(
                "KTRACE BEGIN v={} session={} owner={} policy={} hz={} start={} end={} capacity={} first={} stored={} dropped={}",
                if capture.pipe_events { 3 } else if capture.sleep_events { 2 } else { 1 },
                capture.session,
                capture.owner,
                crate::task::SCHEDULER_NAME,
                crate::device_tree::clock_freq(),
                capture.start,
                capture.end.unwrap(),
                capture.capacity,
                capture.first,
                capture.stored,
                capture.dropped
            );
            // 输出字段顺序固定，宿主机解析器据此重建事件链和运行区间。
            for event in buffer.events(capture) {
                println!(
                    "KTRACE E {} {} {} {} {} {} {} {}",
                    event.seq,
                    event.time,
                    event.pid,
                    event.task,
                    event.kind.name(),
                    event.level,
                    event.arg0,
                    event.arg1
                );
            }
            println!(
                "KTRACE END session={} stored={}",
                capture.session, capture.stored
            );
        }
        // 显式释放要求采集已经停止。若所有者提前退出，owner_exited 会直接丢弃本轮记录。
        (3, 0) => {
            if !buffer
                .capture
                .as_ref()
                .is_some_and(|c| c.owner == owner && c.end.is_some())
            {
                return -1;
            }
            buffer.capture = None;
        }
        (4, 0) => return 1,
        _ => return -1,
    }
    0
}
