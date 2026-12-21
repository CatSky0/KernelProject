//! RISC-V timer-related functionality

use crate::device_tree::clock_freq;
use crate::sbi::set_timer;
use riscv::register::time;

#[cfg(feature = "deadline-preempt")]
mod deadline;

#[cfg(feature = "deadline-preempt")]
static DEADLINES: crate::sync::UPSafeCell<deadline::DeadlineTimer> =
    unsafe { crate::sync::UPSafeCell::new(deadline::DeadlineTimer::new()) };

// Counts during a trace capture are a delta of these monotonic counters.
#[cfg(feature = "deadline-metrics")]
static STATS: crate::sync::UPSafeCell<[usize; 7]> =
    unsafe { crate::sync::UPSafeCell::new([0; 7]) };

#[cfg(feature = "deadline-metrics")]
pub(crate) fn statistics() -> [usize; 7] {
    *STATS.exclusive_access()
}

fn program(at: usize) {
    set_timer(at);
    #[cfg(feature = "deadline-metrics")]
    { STATS.exclusive_access()[5] += 1; }
}

pub(crate) const TICKS_PER_SEC: usize = 100;
const MSEC_PER_SEC: usize = 1000;
///get current time
pub fn get_time() -> usize {
    time::read()
}
/// Get current time in milliseconds.
pub fn get_time_ms() -> usize {
    time::read() / (clock_freq() / MSEC_PER_SEC)
}
/// set the next timer interrupt
pub fn set_next_trigger() {
    let now = get_time();
    #[cfg(feature = "deadline-preempt")]
    {
        DEADLINES.exclusive_access().initialize(now, tick_units());
        arm(None);
    }
    #[cfg(not(feature = "deadline-preempt"))]
    program(now + tick_units());
}

#[cfg(feature = "deadline-preempt")]
pub(crate) fn arm(budget_at: Option<usize>) {
    if let Some(at) = DEADLINES.exclusive_access().program(budget_at) {
        program(at);
    }
}

#[cfg(not(feature = "deadline-preempt"))]
pub(crate) fn on_interrupt() {
    set_next_trigger();
    #[cfg(feature = "deadline-metrics")]
    record_interrupt(true, false, 0);
    crate::task::on_timer_tick();
}

#[cfg(feature = "deadline-preempt")]
pub(crate) fn on_interrupt() {
    let now = get_time();
    let budget_at = crate::task::budget_deadline();
    let due = DEADLINES.exclusive_access().interrupt(now, budget_at, tick_units());
    #[cfg(feature = "deadline-metrics")]
    record_interrupt(
        due.periodic, due.budget,
        budget_at.map_or(0, |at| now.saturating_sub(at)),
    );
    if due.periodic || due.budget {
        crate::task::on_deadline_timer(now, due.periodic);
    }
    // trap_return() arms the comparator for the task actually entering U-mode.
}

#[cfg(feature = "deadline-metrics")]
fn record_interrupt(periodic: bool, budget: bool, lateness: usize) {
    let mut stats = STATS.exclusive_access();
    stats[0] += 1;
    stats[1] += usize::from(periodic);
    stats[2] += usize::from(budget);
    stats[3] += usize::from(periodic && budget);
    stats[4] += usize::from(!periodic && !budget);
    if budget {
        stats[6] += lateness;
    }
}

pub(crate) fn tick_units() -> usize {
    clock_freq() / TICKS_PER_SEC
}
