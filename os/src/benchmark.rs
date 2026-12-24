//! Common counters and measurement boundary for all three tracing builds.

use crate::sync::UPSafeCell;
use crate::task::TaskControlBlock;
use crate::timer::get_time;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

const PREFIX: usize = 32;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static MEASUREMENT: UPSafeCell<Option<Run>> = unsafe { UPSafeCell::new(None) };
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
static BLOCKING: AtomicBool = AtomicBool::new(false);
const MAX_IDENTITIES: usize = 80;

#[derive(Clone, Copy)]
struct Counts {
    id: usize,
    pid: usize,
    role: &'static str,
    dispatches: usize,
    cpu: usize,
    yields: usize,
    retries: usize,
}

impl Counts {
    const EMPTY: Self = Self {
        id: 0,
        pid: 0,
        role: "",
        dispatches: 0,
        cpu: 0,
        yields: 0,
        retries: 0,
    };
}

pub(crate) fn next_identity() -> usize {
    NEXT_ID.fetch_add(1, Relaxed)
}

pub(crate) fn default_blocking() -> bool {
    BLOCKING.load(Relaxed)
}

struct Run {
    owner: usize,
    mode: usize,
    blocking: bool,
    start: usize,
    created: usize,
    reaped: usize,
    dispatches: usize,
    preemptions: usize,
    yields: usize,
    outside_dispatches: usize,
    outside_preemptions: usize,
    prefix: [usize; PREFIX],
    order: u64,
    owner_id: usize,
    shell_id: Option<usize>,
    counts: Vec<Counts>,
    segment: Option<(usize, usize)>,
    overflow: bool,
}

impl Run {
    fn slot(&mut self, task: &TaskControlBlock) -> Option<usize> {
        // PID 可以复用。用每次创建任务时分配的 bench_id 归集各段运行时间。
        if let Some(slot) = self.counts.iter().position(|row| row.id == task.bench_id) {
            return Some(slot);
        }
        if self.counts.len() == MAX_IDENTITIES {
            self.overflow = true;
            return None;
        }
        let slot = self.counts.len();
        let mut row = Counts::EMPTY;
        row.id = task.bench_id;
        row.pid = task.getpid();
        row.role = if task.bench_id == self.owner_id {
            "coordinator"
        } else if task.bench_worker != 0 {
            "worker"
        } else if Some(task.bench_id) == self.shell_id {
            "shell"
        } else if task.getpid() == crate::task::IDLE_PID {
            "init"
        } else {
            "other"
        };
        self.counts.push(row);
        Some(slot)
    }

    fn finish_segment(&mut self, now: usize) {
        // 每次交回 CPU 时结算一个片段，两次调度之间的排队和阻塞时间不计入该任务。
        if let Some((slot, start)) = self.segment.take() {
            self.counts[slot].cpu += now - start;
        }
    }
}

pub(crate) fn child(parent: usize) -> usize {
    if !ACTIVE.load(Relaxed) {
        return 0;
    }
    match MEASUREMENT.exclusive_access().as_mut() {
        Some(run) if run.owner == parent => {
            run.created += 1;
            run.created
        }
        _ => 0,
    }
}

pub(crate) fn dispatch(task: &TaskControlBlock) {
    if !ACTIVE.load(Relaxed) {
        return;
    }
    let mut measurement = MEASUREMENT.exclusive_access();
    let run = measurement.as_mut().unwrap();
    if let Some(slot) = run.slot(task) {
        run.counts[slot].dispatches += 1;
        run.segment = Some((slot, get_time()));
    }
    // 调度顺序只统计工作进程，协调进程和 Shell 等任务的调度次数单独记录。
    let worker = task.bench_worker;
    if worker == 0 {
        run.outside_dispatches += 1;
        return;
    }
    if run.dispatches < PREFIX {
        run.prefix[run.dispatches] = worker;
    }
    run.dispatches += 1;
    run.order = (run.order ^ worker as u64).wrapping_mul(0x100000001b3);
}

pub(crate) fn finish_segment() {
    if ACTIVE.load(Relaxed) {
        let now = get_time();
        MEASUREMENT
            .exclusive_access()
            .as_mut()
            .unwrap()
            .finish_segment(now);
    }
}

pub(crate) fn preempt(worker: usize) {
    if ACTIVE.load(Relaxed) {
        let mut measurement = MEASUREMENT.exclusive_access();
        let run = measurement.as_mut().unwrap();
        if worker == 0 {
            run.outside_preemptions += 1;
        } else {
            run.preemptions += 1;
        }
    }
}

pub(crate) fn yielded(task: &TaskControlBlock) {
    if ACTIVE.load(Relaxed) {
        let mut measurement = MEASUREMENT.exclusive_access();
        let run = measurement.as_mut().unwrap();
        if let Some(slot) = run.slot(task) {
            run.counts[slot].yields += 1;
        }
        run.yields += usize::from(task.bench_worker != 0);
    }
}

pub(crate) fn wait_retry(task: &TaskControlBlock) {
    if ACTIVE.load(Relaxed) {
        let mut measurement = MEASUREMENT.exclusive_access();
        let run = measurement.as_mut().unwrap();
        if let Some(slot) = run.slot(task) {
            run.counts[slot].retries += 1;
        }
    }
}

pub(crate) fn reap(worker: usize) {
    if worker != 0 && ACTIVE.load(Relaxed) {
        MEASUREMENT.exclusive_access().as_mut().unwrap().reaped += 1;
    }
}

pub(crate) fn control(task: &TaskControlBlock, operation: usize, argument: usize) -> isize {
    let now = get_time();
    let mut measurement = MEASUREMENT.exclusive_access();
    let owner = task.getpid();
    let mode = argument & 0xff;
    let waiting = argument >> 8;
    match operation {
        0 if measurement.is_none()
            && waiting <= 1
            && ((!cfg!(feature = "trace") && mode == 0)
                || (cfg!(feature = "trace") && matches!(mode, 1 | 2))) =>
        {
            #[cfg(feature = "trace")]
            {
                let operation = usize::from(mode == 1);
                let capacity = if mode == 2 { 8192 } else { 0 };
                if crate::trace::control(task.trace.id, operation, capacity) != 0 {
                    return -1;
                }
            }
            *measurement = Some(Run {
                owner,
                mode,
                blocking: waiting == 1,
                start: 0,
                created: 0,
                reaped: 0,
                dispatches: 0,
                preemptions: 0,
                yields: 0,
                outside_dispatches: 0,
                outside_preemptions: 0,
                prefix: [0; PREFIX],
                order: 0xcbf29ce484222325,
                owner_id: task.bench_id,
                shell_id: task
                    .inner_exclusive_access()
                    .parent
                    .as_ref()
                    .and_then(|parent| parent.upgrade())
                    .map(|parent| parent.bench_id),
                counts: Vec::with_capacity(MAX_IDENTITIES),
                segment: None,
                overflow: false,
            });
            let run = measurement.as_mut().unwrap();
            let slot = run.slot(task).unwrap();
            // 准备好统计表后才开始计时，协调进程从这一刻起也有一段运行时间。
            run.start = get_time();
            run.segment = Some((slot, run.start));
            BLOCKING.store(run.blocking, Relaxed);
            ACTIVE.store(true, Relaxed);
            0
        }
        1 if argument == 0
            && measurement.as_ref().is_some_and(|run| {
                run.owner == owner && run.created > 0 && run.created == run.reaped
            }) =>
        {
            ACTIVE.store(false, Relaxed);
            BLOCKING.store(false, Relaxed);
            let mut run = measurement.take().unwrap();
            // 结束测量时协调进程仍在运行，先结算最后一段，再向串口输出统计结果。
            run.finish_segment(now);
            drop(measurement);
            println!(
                "[benchmark] MEASURE hz={} begin={} end={} mode={} created={} reaped={} dispatches={} preemptions={} yields={} outside_dispatches={} outside_preemptions={} order={:016x}",
                crate::device_tree::clock_freq(),
                run.start,
                now,
                run.mode,
                run.created,
                run.reaped,
                run.dispatches,
                run.preemptions,
                run.yields,
                run.outside_dispatches,
                run.outside_preemptions,
                run.order
            );
            print!("[benchmark] ORDER");
            for worker in &run.prefix[..run.dispatches.min(PREFIX)] {
                print!(" {}", worker);
            }
            println!("");
            println!(
                "[benchmark] ATTRIBUTION overflow={} wait={}",
                usize::from(run.overflow),
                usize::from(run.blocking)
            );
            for row in &run.counts {
                println!(
                    "[benchmark] TASK id={} pid={} role={} dispatches={} cpu={} yields={} retries={}",
                    row.id, row.pid, row.role, row.dispatches, row.cpu, row.yields, row.retries
                );
            }
            #[cfg(feature = "trace")]
            {
                assert_eq!(crate::trace::control(task.trace.id, 2, 0), 0);
                assert_eq!(crate::trace::control(task.trace.id, 3, 0), 0);
            }
            0
        }
        _ => -1,
    }
}
