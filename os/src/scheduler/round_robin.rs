// FIFO operations moved from KernelProject v0.1.0 task/manager.rs (GPL-3.0),
// derived from rCore-Tutorial-v3 Chapter 6. See docs/source-attribution.md.
//! Round-robin ready queue.

use super::{ReadyReason, SchedulingPolicy};
use alloc::collections::VecDeque;

pub(crate) struct RoundRobin<T> {
    ready: VecDeque<T>,
    #[cfg(feature = "trace")]
    trace_hook: Option<super::TraceHook<T>>,
}

impl<T> RoundRobin<T> {
    #[cfg(target_os = "none")]
    pub(crate) fn reserve_tasks(&mut self, count: usize) -> Option<()> {
        self.ready.try_reserve(count.saturating_sub(self.ready.len())).ok()
    }

    #[cfg(not(test))]
    pub(crate) fn ready_tasks(&self) -> impl Iterator<Item = (usize, &T)> {
        self.ready.iter().map(|task| (0, task))
    }

    pub(crate) fn new() -> Self {
        Self {
            ready: VecDeque::new(),
            #[cfg(feature = "trace")]
            trace_hook: None,
        }
    }
}

impl<T> SchedulingPolicy<T> for RoundRobin<T> {
    type BlockedSlice = ();
    const NAME: &'static str = "rr";

    fn enqueue(&mut self, task: T, _reason: ReadyReason, _now: usize) {
        #[cfg(feature = "trace")]
        if let Some(hook) = self.trace_hook {
            hook(&task, _now, crate::trace::QueueEvent::Ready(0));
        }
        self.ready.push_back(task);
    }

    fn dequeue(&mut self, _now: usize) -> Option<T> {
        self.ready.pop_front()
    }

    fn on_timer_tick(&mut self, _now: usize) -> bool {
        true
    }

    fn on_exit(&mut self) {}

    fn on_block(&mut self) {}

    fn on_wake(&mut self, task: T, (): (), now: usize, _child_exited: bool) {
        self.enqueue(task, ReadyReason::New, now);
    }

    #[cfg(feature = "trace")]
    fn set_trace_hook(&mut self, hook: super::TraceHook<T>) {
        self.trace_hook = Some(hook);
    }

    #[cfg(feature = "trace")]
    fn preempt_cause(&self) -> crate::trace::Cause {
        crate::trace::Cause::RoundRobinTick
    }
}
