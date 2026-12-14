//! In-memory observations for a bounded high-priority workload.

use alloc::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Background,
    Foreground,
}

#[derive(Clone, Copy)]
pub(super) struct Background {
    pub(super) cpu: usize,
    pub(super) ready: usize,
    pub(super) current_wait: usize,
    pub(super) boosts: usize,
}

struct Window {
    start: usize,
    background: Background,
    progress: usize,
    fixed_progress: usize,
    max_wait: usize,
    dispatches: usize,
}

pub(crate) struct Report {
    pub(crate) duration: usize,
    pub(crate) cpu: usize,
    pub(crate) ready: usize,
    pub(crate) max_wait: usize,
    pub(crate) boosts: usize,
    pub(crate) progress: usize,
    pub(crate) fixed_progress: usize,
    pub(crate) dispatches: usize,
}

#[derive(Default)]
pub(crate) struct Foreground {
    pub(crate) spawned: usize,
    pub(crate) exited: usize,
    pub(crate) reaped: usize,
    pub(crate) failed: usize,
    pub(crate) first_q0: usize,
    pub(crate) lower_dispatches: usize,
    pub(crate) gaps: usize,
    pub(crate) response_total: usize,
    pub(crate) response_max: usize,
}

pub(super) struct Probe {
    pub(super) owner: usize,
    pub(super) progress: usize,
    pub(super) expected: usize,
    window: Option<Window>,
    pub(super) report: Option<Report>,
    pub(super) foreground: Foreground,
    front_pids: BTreeSet<usize>,
    background_pid: Option<usize>,
}

impl Probe {
    pub(super) fn new(owner: usize) -> Self {
        Self {
            owner,
            progress: 0,
            expected: 0,
            window: None,
            report: None,
            foreground: Foreground::default(),
            front_pids: BTreeSet::new(),
            background_pid: None,
        }
    }

    pub(super) fn launch(&mut self, now: usize, background: Background, expected: usize) {
        self.expected = expected;
        self.window = Some(Window {
            start: now,
            background,
            progress: self.progress,
            fixed_progress: 0,
            max_wait: 0,
            dispatches: 0,
        });
    }

    pub(super) fn record_progress(&mut self, progress: usize, now: usize) {
        self.progress = self.progress.max(progress);
        if let Some(window) = self.window.as_mut()
            && now.wrapping_sub(window.start) <= crate::device_tree::clock_freq() / 2
        {
            window.fixed_progress = self.progress - window.progress;
        }
    }

    pub(super) fn register(&mut self, role: Role, pid: usize) {
        match role {
            Role::Background => self.background_pid = Some(pid),
            Role::Foreground => {
                assert!(self.front_pids.insert(pid));
                self.foreground.spawned += 1;
            }
        }
    }

    pub(super) fn dispatch(
        &mut self,
        role: Role,
        level: usize,
        now: usize,
        waited: usize,
        first: bool,
    ) {
        match role {
            Role::Background => {
                if let Some(window) = self.window.as_mut() {
                    window.dispatches += 1;
                    window.max_wait = window
                        .max_wait
                        .max(waited.min(now.wrapping_sub(window.start)));
                }
            }
            Role::Foreground => {
                self.foreground.lower_dispatches += usize::from(level != 0);
                if first {
                    self.foreground.first_q0 += usize::from(level == 0);
                    self.foreground.response_total += waited;
                    self.foreground.response_max = self.foreground.response_max.max(waited);
                }
            }
        }
    }

    pub(super) fn finish(&mut self, now: usize, background: Background) {
        let window = self.window.take().unwrap();
        let duration = now.wrapping_sub(window.start);
        self.report = Some(Report {
            duration,
            cpu: background.cpu - window.background.cpu,
            ready: background.ready - window.background.ready,
            max_wait: window.max_wait.max(background.current_wait.min(duration)),
            boosts: background.boosts - window.background.boosts,
            progress: self.progress - window.progress,
            fixed_progress: window.fixed_progress,
            dispatches: window.dispatches,
        });
    }

    pub(super) fn reap(&mut self, pid: usize, exit_code: i32) {
        if self.background_pid == Some(pid) {
            self.background_pid = None;
        }
        if self.front_pids.remove(&pid) {
            self.foreground.reaped += 1;
            self.foreground.failed += usize::from(exit_code != 0);
        }
    }

    pub(super) fn complete(&self) -> bool {
        self.report.is_some()
            && self.foreground.reaped == self.expected
            && self.background_pid.is_none()
    }
}
