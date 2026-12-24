//! Monotonic-counter accounting for ready-queue residence.

#[derive(Default)]
pub(super) struct ReadyTime {
    // 从入队到被选中算一段就绪等待。运行和阻塞期间 since 为空，不计入老化时间。
    since: Option<usize>,
    pub(super) total: usize,
    pub(super) maximum: usize,
    pub(super) promotions: usize,
    pub(super) cpu: usize,
}

impl ReadyTime {
    pub(super) fn enter(&mut self, now: usize) {
        assert!(self.since.is_none(), "already in a ready queue");
        self.since = Some(now);
    }

    pub(super) fn current(&self, now: usize) -> usize {
        // 即使硬件计数器在这段等待中回绕，模减法仍能得到经过的计数值。
        self.since.map_or(0, |since| now.wrapping_sub(since))
    }

    pub(super) fn leave(&mut self, now: usize) -> usize {
        let waited = self.current(now);
        self.since
            .take()
            .expect("dequeue without a ready timestamp");
        self.total = self.total.saturating_add(waited);
        self.maximum = self.maximum.max(waited);
        waited
    }
}

#[cfg(feature = "mlfq-aging")]
pub(crate) fn milliseconds_to_units(milliseconds: usize, frequency: usize) -> Option<usize> {
    // 向上取整到硬件可表示的计数值，避免在设定的毫秒阈值之前提升任务。
    let units = ((milliseconds as u128) * (frequency as u128)).div_ceil(1000);
    usize::try_from(units)
        .ok()
        .filter(|&value| value > 0 && value <= usize::MAX / 2)
}
