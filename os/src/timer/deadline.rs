//! Periodic, per-dispatch and sleep deadlines share one supervisor comparator.

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Due {
    pub(super) periodic: bool,
    pub(super) budget: bool,
    pub(super) sleep: bool,
}

pub(super) struct DeadlineTimer {
    periodic_at: usize,
    programmed: Option<usize>,
}

impl DeadlineTimer {
    pub(super) const fn new() -> Self {
        Self {
            periodic_at: usize::MAX,
            programmed: None,
        }
    }

    pub(super) fn initialize(&mut self, now: usize, period: usize) {
        self.periodic_at = now.saturating_add(period);
        self.programmed = None;
    }

    // Select the comparator for the task that is about to return to user mode.
    // A change of owner replaces the old task's deadline, including on resume.
    pub(super) fn program(&mut self, budget_at: Option<usize>, sleep_at: Option<usize>) -> Option<usize> {
        // 周期节拍、预算到期和最早的休眠唤醒共用一个比较器，只设置最近的截止时刻。
        let next = self.periodic_at.min(budget_at.unwrap_or(usize::MAX)).min(sleep_at.unwrap_or(usize::MAX));
        // 目标时刻没变时跳过这次 SBI 调用，原定时器继续生效。
        if self.programmed == Some(next) {
            return None;
        }
        self.programmed = Some(next);
        Some(next)
    }

    pub(super) fn interrupt(&mut self, now: usize, budget_at: Option<usize>, sleep_at: Option<usize>, period: usize) -> Due {
        self.programmed = None;
        // 中断可能延迟到达，三个条件要分别判断，才能一次处理所有已到期的事件。
        let periodic = now >= self.periodic_at;
        let budget = budget_at.is_some_and(|at| now >= at);
        if periodic {
            // Preserve the existing policy for a late periodic tick. A budget
            // interrupt that occurs before it does not change its schedule.
            self.periodic_at = now.saturating_add(period);
        }
        Due { periodic, budget, sleep: sleep_at.is_some_and(|at| now >= at) }
    }

    #[cfg(feature = "sleep-test-align")]
    pub(super) fn align_periodic(&mut self, at: usize) {
        self.periodic_at = at;
    }
}

#[cfg(test)]
mod tests {
    use super::{DeadlineTimer, Due};

    #[test]
    fn early_budget_preserves_periodic_event() {
        let mut timer = DeadlineTimer::new();
        timer.initialize(100, 100);
        assert_eq!(timer.program(Some(160), None), Some(160));
        assert_eq!(timer.program(Some(160), None), None);
        assert_eq!(timer.interrupt(161, Some(160), None, 100), Due { periodic: false, budget: true, sleep: false });
        assert_eq!(timer.program(Some(1000), None), Some(200));
    }

    #[test]
    fn simultaneous_deadlines_share_one_interrupt() {
        let mut timer = DeadlineTimer::new();
        timer.initialize(100, 100);
        assert_eq!(timer.program(Some(200), Some(200)), Some(200));
        assert_eq!(timer.interrupt(205, Some(200), Some(200), 100), Due { periodic: true, budget: true, sleep: true });
        assert_eq!(timer.program(None, None), Some(305));
    }

    #[test]
    fn changing_tasks_replaces_the_old_deadline_and_late_budget_stays_due() {
        let mut timer = DeadlineTimer::new();
        timer.initialize(100, 100);
        assert_eq!(timer.program(Some(150), None), Some(150));
        assert_eq!(timer.program(Some(175), None), Some(175));
        assert_eq!(timer.interrupt(150, Some(175), None, 100), Due { periodic: false, budget: false, sleep: false });
        assert_eq!(timer.program(Some(175), None), Some(175));
        assert_eq!(timer.interrupt(190, Some(175), None, 100), Due { periodic: false, budget: true, sleep: false });
        assert_eq!(timer.program(None, None), Some(200));
    }

    #[test]
    fn sleep_only_preserves_periodic_tick_with_no_running_task() {
        let mut timer = DeadlineTimer::new();
        timer.initialize(100, 100);
        assert_eq!(timer.program(None, Some(155)), Some(155));
        assert_eq!(timer.interrupt(155, None, Some(155), 100),
                   Due { periodic: false, budget: false, sleep: true });
        assert_eq!(timer.program(None, None), Some(200));
    }
}
