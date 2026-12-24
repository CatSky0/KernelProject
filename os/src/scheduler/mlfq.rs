//! Single-core multi-level feedback queues with selectable CPU accounting.

#[cfg(all(test, feature = "mlfq-aging"))]
#[path = "aging_tests.rs"]
mod aging_tests;

#[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
use super::aging::ReadyTime;
#[cfg(feature = "mlfq-accounting-test")]
use super::experiment::{AccountingExperiment, AccountingRun};
#[cfg(feature = "mlfq-starvation-test")]
use super::starvation::{Background, Foreground, Probe, Report, Role};
use super::{ReadyReason, SchedulingPolicy};
#[cfg(all(feature = "trace", feature = "mlfq-aging"))]
use crate::trace::WaitWakeDecision;
use alloc::collections::VecDeque;

// Q0 优先级最高。各级预算以周期时钟节拍表示，运行时间记账模式再将它换算为硬件计数单位。
const QUANTA: [usize; 3] = [1, 2, 4];
const LOWEST_LEVEL: usize = QUANTA.len() - 1;

pub(crate) struct TimeSlice {
    pub(crate) level: usize,
    pub(crate) remaining: usize,
    #[cfg(feature = "mlfq-aging")]
    wait_wake_pending: bool,
    #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
    wait: ReadyTime,
    #[cfg(feature = "mlfq-starvation-test")]
    role: Option<Role>,
    #[cfg(feature = "mlfq-starvation-test")]
    dispatched: bool,
    #[cfg(feature = "mlfq-accounting-test")]
    experiment_slot: Option<usize>,
    #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
    full_dispatches: u8,
    #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
    dispatch_ticks: u8,
    #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
    priority_preemptions: u8,
}

impl TimeSlice {
    fn new(initial_budget: usize) -> Self {
        Self {
            level: 0,
            remaining: initial_budget,
            #[cfg(feature = "mlfq-aging")]
            wait_wake_pending: false,
            #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
            wait: ReadyTime::default(),
            #[cfg(feature = "mlfq-starvation-test")]
            role: None,
            #[cfg(feature = "mlfq-starvation-test")]
            dispatched: false,
            #[cfg(feature = "mlfq-accounting-test")]
            experiment_slot: None,
            #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
            full_dispatches: 0,
            #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
            dispatch_ticks: 0,
            #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
            priority_preemptions: 0,
        }
    }
}

struct ReadyTask<T> {
    task: T,
    slice: TimeSlice,
}

pub(crate) struct Mlfq<T> {
    // Exhaustion samples, total overrun and largest overrun, in timebase units.
    #[cfg(feature = "mlfq-runtime")]
    pub(crate) overruns: [[usize; 3]; QUANTA.len()],
    ready: [VecDeque<ReadyTask<T>>; QUANTA.len()],
    // Metadata follows the task. The processor owns the running task itself.
    running: Option<TimeSlice>,
    units_per_tick: usize,
    #[cfg(feature = "trace")]
    trace_hook: Option<super::TraceHook<T>>,
    #[cfg(feature = "mlfq-aging")]
    aging_threshold: usize,
    #[cfg(feature = "mlfq-aging")]
    last_aging_check: Option<usize>,
    #[cfg(feature = "mlfq-aging")]
    wait_wake_priority: bool,
    #[cfg(feature = "mlfq-aging")]
    q0_demotion_priority: bool,
    #[cfg(feature = "mlfq-aging")]
    q1_ordinary_due: bool,
    #[cfg(feature = "mlfq-starvation-test")]
    probe: Option<Probe>,
    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    sampled_at: Option<usize>,
    #[cfg(feature = "mlfq-accounting-test")]
    experiment: Option<AccountingExperiment>,
}

impl<T> Mlfq<T> {
    #[cfg(target_os = "none")]
    pub(crate) fn reserve_tasks(&mut self, count: usize) -> Option<()> {
        for queue in &mut self.ready {
            queue.try_reserve(count.saturating_sub(queue.len())).ok()?;
        }
        Some(())
    }

    #[cfg(not(test))]
    pub(crate) fn ready_tasks(&self) -> impl Iterator<Item = (usize, &T)> {
        self.ready
            .iter()
            .flatten()
            .map(|e| (e.slice.level, &e.task))
    }

    #[cfg(not(test))]
    pub(crate) fn active_level(&self) -> usize {
        self.running
            .as_ref()
            .expect("inspection requires a running task")
            .level
    }

    #[cfg(not(test))]
    pub(crate) fn quanta(&self) -> [usize; 3] {
        QUANTA
    }

    pub(crate) fn new(
        #[cfg(feature = "mlfq-runtime")] units_per_tick: usize,
        #[cfg(feature = "mlfq-aging")] aging_threshold: usize,
    ) -> Self {
        #[cfg(not(feature = "mlfq-runtime"))]
        let units_per_tick = 1;
        assert!(units_per_tick > 0 && units_per_tick <= usize::MAX / QUANTA[LOWEST_LEVEL]);
        #[cfg(feature = "mlfq-aging")]
        assert!(aging_threshold == usize::MAX || (1..=usize::MAX / 2).contains(&aging_threshold));
        Self {
            #[cfg(feature = "mlfq-runtime")]
            overruns: [[0; 3]; QUANTA.len()],
            ready: core::array::from_fn(|_| VecDeque::new()),
            running: None,
            units_per_tick,
            #[cfg(feature = "trace")]
            trace_hook: None,
            #[cfg(feature = "mlfq-aging")]
            aging_threshold,
            #[cfg(feature = "mlfq-aging")]
            last_aging_check: None,
            #[cfg(feature = "mlfq-aging")]
            wait_wake_priority: false,
            #[cfg(feature = "mlfq-aging")]
            q0_demotion_priority: false,
            #[cfg(feature = "mlfq-aging")]
            q1_ordinary_due: false,
            #[cfg(feature = "mlfq-starvation-test")]
            probe: None,
            #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
            sampled_at: None,
            #[cfg(feature = "mlfq-accounting-test")]
            experiment: None,
        }
    }

    #[cfg(all(feature = "mlfq-aging", not(feature = "mlfq-starvation-test")))]
    pub(crate) fn with_wait_wake_priority(mut self, enabled: bool) -> Self {
        self.wait_wake_priority = enabled;
        self
    }

    #[cfg(all(feature = "mlfq-aging", not(feature = "mlfq-starvation-test")))]
    pub(crate) fn with_q0_demotion_priority(mut self, enabled: bool) -> Self {
        assert!(!(self.wait_wake_priority && enabled));
        self.q0_demotion_priority = enabled;
        self
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn begin_starvation(&mut self, owner: usize) -> bool {
        if self.probe.is_some() {
            return false;
        }
        self.probe = Some(Probe::new(owner));
        true
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn enqueue_starvation(&mut self, task: T, role: Role, pid: usize, now: usize) {
        self.probe.as_mut().unwrap().register(role, pid);
        let mut slice = TimeSlice::new(QUANTA[0] * self.units_per_tick);
        slice.role = Some(role);
        slice.wait.enter(now);
        #[cfg(feature = "trace")]
        self.observe(&task, now, crate::trace::QueueEvent::Ready(0));
        self.ready[0].push_back(ReadyTask { task, slice });
    }

    #[cfg(feature = "mlfq-starvation-test")]
    fn background(&self) -> Option<&TimeSlice> {
        self.ready
            .iter()
            .flatten()
            .map(|entry| &entry.slice)
            .find(|slice| slice.role == Some(Role::Background))
    }

    #[cfg(feature = "mlfq-starvation-test")]
    fn background_snapshot(&self, now: usize) -> Option<Background> {
        let wait = &self.background()?.wait;
        let current_wait = wait.current(now);
        Some(Background {
            cpu: wait.cpu,
            ready: wait.total.saturating_add(current_wait),
            current_wait,
            boosts: wait.promotions,
        })
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn launch_starvation(&mut self, owner: usize, expected: usize, now: usize) -> isize {
        if !self
            .probe
            .as_ref()
            .is_some_and(|p| p.owner == owner && p.expected == 0)
            || !(2..=512).contains(&expected)
        {
            return -1;
        }
        if !self
            .background()
            .is_some_and(|slice| slice.level == LOWEST_LEVEL)
        {
            return 0;
        }
        let background = self.background_snapshot(now).unwrap();
        self.probe
            .as_mut()
            .unwrap()
            .launch(now, background, expected);
        1
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn starvation_progress(&mut self, progress: usize, now: usize) -> isize {
        if self.running.as_ref().and_then(|slice| slice.role) != Some(Role::Background) {
            return -1;
        }
        let probe = self.probe.as_mut().unwrap();
        probe.record_progress(progress, now);
        isize::from(probe.report.is_some())
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn can_spawn_foreground(&self) -> bool {
        self.running.as_ref().and_then(|slice| slice.role) == Some(Role::Foreground)
            && self
                .probe
                .as_ref()
                .is_some_and(|p| p.foreground.spawned < p.expected)
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn starvation_reap(&mut self, pid: usize, exit_code: i32) {
        if let Some(probe) = self.probe.as_mut() {
            probe.reap(pid, exit_code);
        }
    }

    #[cfg(feature = "mlfq-starvation-test")]
    pub(crate) fn take_starvation(&mut self, owner: usize) -> Result<(Report, Foreground), isize> {
        let probe = self
            .probe
            .as_ref()
            .filter(|probe| probe.owner == owner)
            .ok_or(-1isize)?;
        if !probe.complete() {
            return Err(1);
        }
        let probe = self.probe.take().unwrap();
        Ok((probe.report.unwrap(), probe.foreground))
    }

    #[cfg(feature = "mlfq-aging")]
    // 选取任务和处理周期中断都会检查老化，两次扫描至少间隔一个时钟节拍。
    fn check_aging(&mut self, now: usize) {
        if self
            .last_aging_check
            .is_some_and(|last| now.wrapping_sub(last) < self.units_per_tick)
        {
            return;
        }
        self.last_aging_check = Some(now);
        // Append Q2 candidates first, then Q1, in their existing queue order.
        for level in (1..=LOWEST_LEVEL).rev() {
            for _ in 0..self.ready[level].len() {
                let mut entry = self.ready[level].pop_front().unwrap();
                // 只比较本次连续就绪时长。AGING_MS=off 对应 usize::MAX，保留等待统计但关闭提升。
                if entry.slice.wait.current(now) >= self.aging_threshold
                    && self.aging_threshold != usize::MAX
                {
                    if entry.slice.wait_wake_pending {
                        entry.slice.wait_wake_pending = false;
                        #[cfg(feature = "trace")]
                        self.observe_wait_wake(
                            &entry.task,
                            now,
                            WaitWakeDecision::Cancelled,
                            entry.slice.remaining,
                        );
                    }
                    #[cfg(feature = "trace")]
                    self.observe(
                        &entry.task,
                        now,
                        crate::trace::QueueEvent::Promote { from: level },
                    );
                    // 提升时发放完整的 Q0 预算。任务仍在等待 CPU，原入队时间要保留到真正出队。
                    entry.slice.level = 0;
                    entry.slice.remaining = QUANTA[0] * self.units_per_tick;
                    entry.slice.wait.promotions = entry.slice.wait.promotions.saturating_add(1);
                    self.ready[0].push_back(entry);
                } else {
                    self.ready[level].push_back(entry);
                }
            }
        }
    }

    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    pub(crate) fn start_running(&mut self, now: usize) {
        assert!(self.running.is_some() && self.sampled_at.is_none());
        self.sampled_at = Some(now);
    }

    #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
    pub(crate) fn account_running(&mut self, now: usize) {
        // 把本次采样时刻留作下次起点，避免时钟中断与随后重新入队时重复扣除同一段运行时间。
        let start = self
            .sampled_at
            .replace(now)
            .expect("sampling without dispatch");
        let elapsed = now.wrapping_sub(start);
        #[cfg(feature = "mlfq-runtime")]
        {
            let slice = self.running.as_mut().expect("sampling without task");
            // Count the first crossing only. A later requeue sample of this
            // same exhausted slice must not count a second exhaustion.
            if slice.remaining != 0 && elapsed >= slice.remaining {
                let excess = elapsed - slice.remaining;
                let stat = &mut self.overruns[slice.level];
                stat[0] = stat[0].saturating_add(1);
                stat[1] = stat[1].saturating_add(excess);
                stat[2] = stat[2].max(excess);
            }
            slice.remaining = slice.remaining.saturating_sub(elapsed);
            #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
            {
                slice.wait.cpu = slice.wait.cpu.saturating_add(elapsed);
            }
        }
        #[cfg(feature = "mlfq-accounting-test")]
        let slice = self.running.as_ref().expect("sampling without task");
        #[cfg(feature = "mlfq-accounting-test")]
        if let Some(slot) = slice.experiment_slot {
            self.experiment_mut(slot).cpu += elapsed;
        }
    }

    #[cfg(feature = "deadline-preempt")]
    pub(crate) fn budget_deadline(&self) -> Option<usize> {
        // 剩余预算对应上次采样时刻。若从当前时刻重新起算，反复设置定时器会推迟抢占。
        self.sampled_at.zip(self.running.as_ref())
            .map(|(sampled, slice)| sampled.saturating_add(slice.remaining))
    }

    #[cfg(feature = "deadline-preempt")]
    pub(crate) fn budget_exhausted(&self) -> bool {
        self.running.as_ref().is_some_and(|slice| slice.remaining == 0)
    }

    #[cfg(feature = "sleep-test-align")]
    pub(crate) fn align_test_budget(&mut self, at: usize, now: usize) -> bool {
        self.account_running(now);
        let slice = self.running.as_mut().unwrap();
        if slice.remaining == 0 || at <= now {
            return false;
        }
        slice.remaining = at - now;
        true
    }

    #[cfg(feature = "mlfq-accounting-test")]
    pub(crate) fn begin_experiment(&mut self, owner: usize) -> bool {
        if self.experiment.is_some() {
            return false;
        }
        self.experiment = Some(AccountingExperiment::new(owner));
        true
    }

    #[cfg(feature = "mlfq-accounting-test")]
    pub(crate) fn enqueue_experiment_worker(&mut self, task: T, slot: usize, _now: usize) {
        let slice = TimeSlice {
            experiment_slot: Some(slot),
            ..TimeSlice::new(QUANTA[0] * self.units_per_tick)
        };
        #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
        let slice = {
            let mut slice = slice;
            slice.wait.enter(_now);
            slice
        };
        #[cfg(feature = "trace")]
        self.observe(&task, _now, crate::trace::QueueEvent::Ready(0));
        self.ready[0].push_back(ReadyTask { task, slice });
    }

    #[cfg(feature = "mlfq-accounting-test")]
    pub(crate) fn take_experiment(&mut self, owner: usize) -> Option<[AccountingRun; 2]> {
        let experiment = self.experiment.as_ref()?;
        if experiment.owner != owner || !experiment.runs.iter().all(|run| run.finished) {
            return None;
        }
        self.experiment.take().map(|experiment| experiment.runs)
    }

    #[cfg(feature = "mlfq-accounting-test")]
    fn experiment_mut(&mut self, slot: usize) -> &mut AccountingRun {
        &mut self
            .experiment
            .as_mut()
            .expect("worker without experiment")
            .runs[slot]
    }

    #[cfg(feature = "trace")]
    fn observe(&self, task: &T, now: usize, event: crate::trace::QueueEvent) {
        if let Some(hook) = self.trace_hook {
            hook(task, now, event);
        }
    }

    #[cfg(all(feature = "trace", feature = "mlfq-aging"))]
    fn observe_wait_wake(&self, task: &T, now: usize, outcome: WaitWakeDecision, remaining: usize) {
        self.observe(
            task,
            now,
            crate::trace::QueueEvent::WaitWake { outcome, remaining },
        );
    }

    /// Test ABI: level [1:0], remaining ticks [4:2], completed full dispatches
    /// at Q0/Q1/Q2 [7:5], higher-priority preemptions before expiry [15:8].
    #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
    pub(crate) fn test_snapshot(&self) -> isize {
        let slice = self
            .running
            .as_ref()
            .expect("test snapshot without dispatch");
        (slice.level
            | (slice.remaining << 2)
            | (usize::from(slice.full_dispatches) << 5)
            | (usize::from(slice.priority_preemptions) << 8)) as isize
    }
}

impl<T> Mlfq<T> {
    #[cfg(feature = "mlfq-aging")]
    fn offer_wait_wake(&self, _task: &T, slice: &mut TimeSlice, _now: usize) {
        if self.ready[1].is_empty() {
            return;
        }
        // 两种唤醒实验都只允许一个优先标记。若标记任务插队，下次从 Q1 取任务时须选队首。
        let skip = self.q1_ordinary_due
            || self.ready[1]
                .iter()
                .any(|entry| entry.slice.wait_wake_pending);
        slice.wait_wake_pending = !skip;
        #[cfg(feature = "trace")]
        let outcome = if skip {
            WaitWakeDecision::FairnessSkip
        } else {
            WaitWakeDecision::Granted
        };
        #[cfg(feature = "trace")]
        self.observe_wait_wake(_task, _now, outcome, slice.remaining);
    }

    fn pop_ready(&mut self, _now: usize) -> Option<ReadyTask<T>> {
        #[cfg(feature = "mlfq-aging")]
        if (self.wait_wake_priority || self.q0_demotion_priority)
            && self.ready[0].is_empty()
            && !self.ready[1].is_empty()
        {
            // At most one marked entry stays at its ordinary queue position
            // until selection. Only an actual overtake creates a fairness debt.
            let queue = &mut self.ready[1];
            let index = queue
                .iter()
                .position(|entry| entry.slice.wait_wake_pending)
                .unwrap_or(0);
            let mut entry = queue.remove(index).unwrap();
            self.q1_ordinary_due = index > 0;
            if entry.slice.wait_wake_pending {
                entry.slice.wait_wake_pending = false;
                #[cfg(feature = "trace")]
                let outcome = if index > 0 {
                    WaitWakeDecision::Consumed
                } else {
                    WaitWakeDecision::Cancelled
                };
                #[cfg(feature = "trace")]
                self.observe_wait_wake(&entry.task, _now, outcome, entry.slice.remaining);
            }
            return Some(entry);
        }
        self.ready.iter_mut().find_map(VecDeque::pop_front)
    }

    fn enqueue_slice(
        &mut self,
        task: T,
        mut slice: TimeSlice,
        preempted: bool,
        _now: usize,
        _child_exit: bool,
    ) {
        #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
        slice.wait.enter(_now);
        // An interrupted slice gets its unused budget and keeps its place in
        // its own queue. A voluntary yield always goes to the tail.
        if preempted && slice.remaining > 0 {
            #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
            {
                slice.priority_preemptions = slice.priority_preemptions.saturating_add(1);
            }
            #[cfg(feature = "trace")]
            self.observe(&task, _now, crate::trace::QueueEvent::Ready(slice.level));
            self.ready[slice.level].push_front(ReadyTask { task, slice });
            return;
        }
        if slice.remaining == 0 {
            #[cfg(feature = "trace")]
            if slice.level < LOWEST_LEVEL {
                self.observe(
                    &task,
                    _now,
                    crate::trace::QueueEvent::Demote {
                        from: slice.level,
                        to: slice.level + 1,
                    },
                );
            }
            #[cfg(feature = "mlfq-accounting-test")]
            if slice.level < LOWEST_LEVEL
                && let Some(slot) = slice.experiment_slot
            {
                self.experiment
                    .as_mut()
                    .expect("worker without experiment")
                    .record_demotion(slot, slice.level);
            }
            // 仅在预算耗尽后降级并按新层级补充预算。Q2 已是最低级，用完后仍回到 Q2 队尾。
            slice.level = (slice.level + 1).min(LOWEST_LEVEL);
            slice.remaining = QUANTA[slice.level] * self.units_per_tick;
            #[cfg(feature = "mlfq-aging")]
            // 此实验只考虑被子进程退出唤醒、且因 Q0 预算耗尽而降到 Q1 的父进程。
            if self.q0_demotion_priority && _child_exit && slice.level == 1 {
                self.offer_wait_wake(&task, &mut slice, _now);
            }
        }
        #[cfg(feature = "trace")]
        self.observe(&task, _now, crate::trace::QueueEvent::Ready(slice.level));
        self.ready[slice.level].push_back(ReadyTask { task, slice });
    }
}

impl<T> SchedulingPolicy<T> for Mlfq<T> {
    type BlockedSlice = TimeSlice;
    const NAME: &'static str = if cfg!(feature = "mlfq-aging") {
        if cfg!(feature = "mlfq-starvation-test") {
            "mlfq-aging-test"
        } else {
            "mlfq-aging"
        }
    } else if cfg!(feature = "mlfq-starvation-test") {
        "mlfq-runtime-starvation"
    } else if cfg!(feature = "mlfq-runtime") {
        if cfg!(feature = "mlfq-accounting-test") {
            "mlfq-runtime-test"
        } else {
            "mlfq-runtime"
        }
    } else if cfg!(feature = "mlfq-accounting-test") {
        "mlfq-accounting-test"
    } else if cfg!(feature = "mlfq-test") {
        "mlfq-test"
    } else {
        "mlfq"
    };

    fn enqueue(&mut self, task: T, reason: ReadyReason, _now: usize) {
        // 新任务从 Q0 开始。主动 yield 的任务沿用剩余预算，不能靠频繁让出 CPU 重置时间片。
        let slice = match reason {
            ReadyReason::New => TimeSlice::new(QUANTA[0] * self.units_per_tick),
            ReadyReason::Yielded | ReadyReason::Preempted => self.on_block(),
        };
        #[cfg(feature = "mlfq-accounting-test")]
        if matches!(reason, ReadyReason::Yielded)
            && let Some(slot) = slice.experiment_slot
        {
            self.experiment_mut(slot).yields += 1;
        }
        self.enqueue_slice(
            task,
            slice,
            matches!(reason, ReadyReason::Preempted),
            _now,
            false,
        );
    }

    // 运行时间模式下，任务层已结算本段耗时。交出时间片时清除采样起点，避免把阻塞时间计入预算。
    fn on_block(&mut self) -> TimeSlice {
        #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
        self.sampled_at.take().expect("stop without timestamp");
        self.running.take().expect("stop without dispatch")
    }

    fn on_wake(&mut self, task: T, slice: TimeSlice, now: usize, _child_exited: bool) {
        #[cfg(feature = "mlfq-aging")]
        let slice = {
            let mut slice = slice;
            // 另一种互斥实验只考虑原本就在 Q1 且还有剩余预算的父进程，休眠和管道唤醒不参与。
            if self.wait_wake_priority && _child_exited && slice.level == 1 && slice.remaining > 0 {
                self.offer_wait_wake(&task, &mut slice, now);
            }
            slice
        };
        self.enqueue_slice(task, slice, false, now, _child_exited);
    }

    fn dequeue(&mut self, _now: usize) -> Option<T> {
        assert!(self.running.is_none(), "dispatch still active");
        #[cfg(feature = "mlfq-aging")]
        self.check_aging(_now);
        let ReadyTask { task, slice } = self.pop_ready(_now)?;
        #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
        let slice = TimeSlice {
            dispatch_ticks: 0,
            ..slice
        };
        #[cfg(any(feature = "mlfq-aging", feature = "mlfq-starvation-test"))]
        let slice = {
            let mut slice = slice;
            let _waited = slice.wait.leave(_now);
            #[cfg(feature = "mlfq-starvation-test")]
            if let Some(role) = slice.role {
                self.probe.as_mut().unwrap().dispatch(
                    role,
                    slice.level,
                    _now,
                    _waited,
                    !slice.dispatched,
                );
                slice.dispatched = true;
            }
            slice
        };
        self.running = Some(slice);
        Some(task)
    }

    fn on_timer_tick(&mut self, _now: usize) -> bool {
        #[cfg(feature = "mlfq-aging")]
        self.check_aging(_now);
        let slice = self.running.as_mut().expect("timer tick without dispatch");
        #[cfg(not(feature = "mlfq-runtime"))]
        {
            // 基础策略按周期中断扣一个节拍。运行时间模式已在 account_running 中按实际耗时扣除。
            slice.remaining -= 1;
        }
        #[cfg(all(feature = "mlfq-test", not(feature = "mlfq-runtime")))]
        {
            slice.dispatch_ticks += 1;
            if usize::from(slice.dispatch_ticks) == QUANTA[slice.level] {
                slice.full_dispatches |= 1 << slice.level;
            }
        }
        // 同级任务到达不会提前打断当前时间片，只有预算归零或更高优先级队列非空才请求抢占。
        slice.remaining == 0
            || self.ready[..slice.level]
                .iter()
                .any(|queue| !queue.is_empty())
    }

    fn on_exit(&mut self) {
        let _slice = self.running.take().expect("exit without dispatch");
        #[cfg(any(feature = "mlfq-accounting-test", feature = "mlfq-runtime"))]
        let _now = self.sampled_at.take().expect("exit without timestamp");
        #[cfg(feature = "mlfq-starvation-test")]
        if _slice.role == Some(Role::Foreground) {
            let probe = self.probe.as_mut().unwrap();
            probe.foreground.exited += 1;
            if probe.foreground.exited == probe.expected {
                if let Some(background) = self.background_snapshot(_now) {
                    self.probe.as_mut().unwrap().finish(_now, background);
                }
            } else if !self.ready[0]
                .iter()
                .any(|entry| entry.slice.role == Some(Role::Foreground))
            {
                probe.foreground.gaps += 1;
            }
        }
        #[cfg(feature = "mlfq-accounting-test")]
        if let Some(slot) = _slice.experiment_slot {
            self.experiment_mut(slot).finished = true;
        }
    }

    #[cfg(feature = "trace")]
    fn set_trace_hook(&mut self, hook: super::TraceHook<T>) {
        self.trace_hook = Some(hook);
    }

    #[cfg(feature = "trace")]
    fn preempt_cause(&self) -> crate::trace::Cause {
        if self.running.as_ref().unwrap().remaining == 0 {
            crate::trace::Cause::BudgetExhausted
        } else {
            crate::trace::Cause::HigherPriority
        }
    }
}
