//! Policy for choosing among runnable tasks.

#[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
mod aging;
#[cfg(feature = "mlfq-aging")]
pub(crate) use aging::milliseconds_to_units;
#[cfg(feature = "mlfq-starvation-test")]
pub(crate) mod starvation;

#[cfg(feature = "mlfq-accounting-test")]
mod experiment;
#[cfg(feature = "mlfq")]
mod mlfq;
#[cfg(not(feature = "mlfq"))]
mod round_robin;

#[cfg(feature = "mlfq-accounting-test")]
pub(crate) use experiment::AccountingRun;
#[cfg(feature = "mlfq")]
pub(crate) use mlfq::Mlfq;
#[cfg(not(feature = "mlfq"))]
pub(crate) use round_robin::RoundRobin;

/// The transition that made a task eligible for dispatch.
pub(crate) enum ReadyReason {
    New,
    Yielded,
    Preempted,
}

#[cfg(feature = "trace")]
type TraceHook<T> = fn(&T, usize, crate::trace::QueueEvent);

/// Owns ready entries and selects the next entry to dispatch.
///
/// Callers retain responsibility for task state and context switching. Each
/// entry represents one ready task. A successful dequeue starts a dispatch.
/// Each dispatch ends with a re-enqueue or `on_exit` before another dequeue.
pub(crate) trait SchedulingPolicy<T> {
    type BlockedSlice;
    const NAME: &'static str;

    fn enqueue(&mut self, task: T, reason: ReadyReason, now: usize);
    fn dequeue(&mut self, now: usize) -> Option<T>;

    /// Charge a timer tick to the running task and report whether to preempt.
    fn on_timer_tick(&mut self, now: usize) -> bool;

    /// End the current dispatch for an exiting task.
    fn on_exit(&mut self);

    #[cfg_attr(test, allow(dead_code))]
    fn on_block(&mut self) -> Self::BlockedSlice;
    #[cfg_attr(test, allow(dead_code))]
    fn on_wake(&mut self, task: T, slice: Self::BlockedSlice, now: usize, child_exited: bool);

    #[cfg(feature = "trace")]
    fn set_trace_hook(&mut self, hook: TraceHook<T>);

    #[cfg(feature = "trace")]
    fn preempt_cause(&self) -> crate::trace::Cause;
}
