//! Sorted single-hart queue. Insertion is stable for equal deadlines.
use alloc::collections::VecDeque;

pub(super) struct SleepQueue<T> {
    entries: VecDeque<(usize, T)>,
}

impl<T> SleepQueue<T> {
    pub(super) const fn new() -> Self {
        Self { entries: VecDeque::new() }
    }

    #[cfg(target_os = "none")]
    pub(super) fn reserve_tasks(&mut self, count: usize) -> Option<()> {
        self.entries.try_reserve(count.saturating_sub(self.entries.len())).ok()
    }

    pub(super) fn push(&mut self, at: usize, item: T) {
        // 把新任务插到所有同一时刻到期的任务之后，保证同一批唤醒按登记顺序出队。
        let index = self.entries.partition_point(|(deadline, _)| *deadline <= at);
        self.entries.insert(index, (at, item));
    }

    pub(super) fn next(&self) -> Option<usize> {
        self.entries.front().map(|(at, _)| *at)
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn pop_due(&mut self, now: usize) -> Option<(usize, T)> {
        self.next().filter(|&at| at <= now)?;
        self.entries.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_and_stable_with_exact_deadline() {
        let mut q = SleepQueue::new();
        q.push(20, 'a');
        q.push(10, 'b');
        q.push(20, 'c');
        assert_eq!(q.len(), 3);
        assert_eq!(q.next(), Some(10));
        assert_eq!(q.pop_due(9), None);
        assert_eq!(q.pop_due(10), Some((10, 'b')));
        assert_eq!(q.pop_due(19), None);
        assert_eq!(q.pop_due(20), Some((20, 'a')));
        assert_eq!(q.pop_due(20), Some((20, 'c')));
        assert_eq!(q.pop_due(100), None);
        assert_eq!(q.len(), 0);
    }
}
