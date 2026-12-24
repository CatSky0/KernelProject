//! RISC-V timer and single-hart idle handling.

use crate::device_tree::clock_freq;
use crate::sbi::set_timer;
use crate::sync::UPSafeCell;
use riscv::register::time;

mod deadline;
mod time_units;

static DEADLINES: UPSafeCell<deadline::DeadlineTimer> =
    unsafe { UPSafeCell::new(deadline::DeadlineTimer::new()) };

// Lifetime counters. A trace capture reports deltas without hot-path printing.
#[cfg(feature = "deadline-metrics")]
static STATS: UPSafeCell<[usize; 13]> = unsafe { UPSafeCell::new([0; 13]) };

#[cfg(feature = "deadline-metrics")]
pub(crate) fn statistics() -> [usize; 13] {
    *STATS.exclusive_access()
}

pub(crate) const TICKS_PER_SEC: usize = 100;

/// Read the monotonic hardware timebase in ticks.
pub fn get_time() -> usize {
    time::read()
}

/// Get current time in milliseconds using the same timebase as TIME_US.
pub fn get_time_ms() -> usize {
    crate::task::monitor::micros(get_time()) / 1_000
}

pub(crate) fn sleep_at(now: usize, value: usize, absolute_us: bool) -> Option<usize> {
    // 绝对时间以微秒传入，相对时长以毫秒传入。两者都向上取整，避免提前唤醒。
    let units = if absolute_us { 1_000_000 } else { 1_000 };
    let ticks = time_units::ceil_units(value, clock_freq(), units)?;
    let at = if absolute_us { ticks } else { now.checked_add(ticks)? };
    (at <= isize::MAX as usize).then_some(at)
}

/// Initialize the periodic event and program the comparator.
pub fn set_next_trigger() {
    DEADLINES.exclusive_access().initialize(get_time(), tick_units());
    arm(false);
}

fn budget(running: bool) -> Option<usize> {
    #[cfg(feature = "deadline-preempt")]
    if running {
        return crate::task::budget_deadline();
    }
    let _ = running;
    None
}

pub(crate) fn arm(running: bool) {
    let next = DEADLINES.exclusive_access().program(budget(running), crate::task::next_sleep());
    if let Some(at) = next {
        set_timer(at);
        #[cfg(feature = "deadline-metrics")]
        { STATS.exclusive_access()[5] += 1; }
    }
}

pub(crate) fn on_interrupt() {
    service(get_time(), true);
}

fn service(now: usize, running: bool) {
    let budget_at = budget(running);
    let due = DEADLINES.exclusive_access().interrupt(
        now, budget_at, crate::task::next_sleep(), tick_units(),
    );
    #[cfg(feature = "deadline-metrics")]
    {
        let mut stats = STATS.exclusive_access();
        stats[0] += 1;
        stats[1] += usize::from(due.periodic);
        stats[2] += usize::from(due.budget);
        stats[3] += usize::from(due.periodic && due.budget);
        stats[4] += usize::from(!due.periodic && !due.budget && !due.sleep);
        stats[7] += usize::from(due.sleep);
        stats[8] += usize::from(due.sleep && !due.periodic && !due.budget);
        stats[9] += usize::from(due.sleep && due.periodic && due.budget);
        stats[12] += usize::from(!running);
        if due.budget {
            stats[6] += now - budget_at.unwrap();
        }
    }
    // 先让本轮到期的任务进入就绪队列，随后进行的周期抢占检查才能看到这些任务。
    if due.sleep {
        crate::task::wake_sleepers(now);
    }
    if running {
        // A wake-only interrupt enqueues sleepers but doesn't charge a tick.
        #[cfg(not(feature = "deadline-preempt"))]
        if due.periodic {
            crate::task::on_timer_tick();
        }
        #[cfg(feature = "deadline-preempt")]
        if due.periodic || due.budget {
            crate::task::on_deadline_timer(now, due.periodic);
        }
    }
}

// 就绪队列为空且存在休眠任务时，用 WFI 等待时钟事件。空闲期间没有运行预算需要扣减。
pub(crate) fn idle_wait() {
    if crate::task::next_sleep().is_none() {
        return;
    }
    arm(false);
    let started = get_time();
    // STIE is locally enabled, so STIP can wake WFI. Global SIE must stay
    // clear: the scheduler has no current task and no kernel trap frame.
    assert!(!riscv::register::sstatus::read().sie());
    unsafe { core::arch::asm!("wfi", options(nomem, nostack)) }
    let now = get_time();
    #[cfg(feature = "deadline-metrics")]
    {
        let mut stats = STATS.exclusive_access();
        stats[10] += 1;
        stats[11] += now.saturating_sub(started);
    }
    let _ = started;
    // An implementation may return from WFI early. Wait again without a
    // gratuitous SBI write unless the locally enabled timer is pending.
    if riscv::register::sip::read().stimer() {
        service(now, false);
    }
}

#[cfg(feature = "sleep-test-align")]
pub(crate) fn align_test_event() -> isize {
    let Some(at) = crate::task::next_sleep() else { return -1; };
    let now = get_time();
    if at <= now + tick_units() / 20 || !crate::task::align_test_budget(at, now) {
        return -1;
    }
    DEADLINES.exclusive_access().align_periodic(at);
    0
}

pub(crate) fn tick_units() -> usize {
    clock_freq() / TICKS_PER_SEC
}
