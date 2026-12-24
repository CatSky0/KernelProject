//! Live snapshots for the single-hart teaching kernel. No task references
//! survive the syscall, so inspection cannot delay PID or zombie reclamation.
use super::{
    INITPROC, ReadyReason, TaskStatus, current_task, current_user_token, manager::SCHEDULER,
};
use crate::{
    device_tree::clock_freq,
    inspect_abi as abi,
    mm::{UserBuffer, user_access},
    sync::UPSafeCell,
    timer,
};
use alloc::vec::Vec;
use core::fmt::{self, Write};

#[derive(Default)]
pub(super) struct Usage {
    dispatches: usize,
    started: usize,
    elapsed: usize,
}

#[derive(Default, Clone, Copy)]
struct Counts {
    dispatch: usize,
    preempt: usize,
    voluntary: usize,
    poll: usize,
    block: usize,
    wake: usize,
    sleep_block: usize,
    sleep_wake: usize,
    sleep_poll_yield: usize,
}

lazy_static::lazy_static! {
    static ref COUNTS: UPSafeCell<Counts> = unsafe { UPSafeCell::new(Counts::default()) };
}

impl Usage {
    pub(super) fn dispatch(&mut self) {
        self.dispatches += 1;
        COUNTS.exclusive_access().dispatch += 1;
        self.started = timer::get_time();
    }
    pub(super) fn stop(&mut self) {
        self.elapsed = self
            .elapsed
            .saturating_add(timer::get_time().wrapping_sub(self.started));
    }
}

pub(super) fn requeue(reason: &ReadyReason, polling: bool) {
    let mut c = COUNTS.exclusive_access();
    match reason {
        ReadyReason::Preempted => c.preempt += 1,
        ReadyReason::Yielded if polling => c.poll += 1,
        ReadyReason::Yielded => c.voluntary += 1,
        ReadyReason::New => {}
    }
}

pub(super) fn blocked() {
    COUNTS.exclusive_access().block += 1;
}
pub(super) fn woken() {
    COUNTS.exclusive_access().wake += 1;
}

pub(crate) fn micros(ticks: usize) -> usize {
    ((ticks as u128 * 1_000_000) / clock_freq() as u128) as usize
}

pub(super) fn sleep_blocked() {
    COUNTS.exclusive_access().sleep_block += 1;
}

pub(super) fn sleep_woken() {
    COUNTS.exclusive_access().sleep_wake += 1;
}

pub(crate) fn sleep_poll_yield() {
    COUNTS.exclusive_access().sleep_poll_yield += 1;
}

fn timer_mode() -> &'static str {
    if cfg!(feature = "deadline-preempt") { "deadline-preempt" } else { "periodic" }
}

// The run maximum cannot be recovered by subtracting two lifetime maxima.
// Keep the original counters on the side for one single-hart capture. No
// sampling, printing or additional clocks in the scheduler's accounting path.
#[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
pub(crate) fn begin_overruns() -> [[usize; 3]; 3] {
    core::mem::take(&mut SCHEDULER.exclusive_access().overruns)
}

#[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
pub(crate) fn finish_overruns(previous: [[usize; 3]; 3]) -> [[usize; 3]; 3] {
    let mut policy = SCHEDULER.exclusive_access();
    // 合并本轮与历史统计时，超时次数和总量相加，单次最大超时取两者中的较大值。
    let sample = policy.overruns;
    for (cur, old) in policy.overruns.iter_mut().zip(previous) {
        cur[0] = cur[0].saturating_add(old[0]);
        cur[1] = cur[1].saturating_add(old[1]);
        cur[2] = cur[2].max(old[2]);
    }
    sample
}

// Write across already checked user pages without an 8 KiB kernel-stack copy.
// There is no yield, console I/O or switch while a buffer/TCB is borrowed.
struct Output {
    buf: UserBuffer,
    page: usize,
    offset: usize,
    bytes: usize,
}

impl Write for Output {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let mut tail = text.as_bytes();
        while !tail.is_empty() {
            let page = self.buf.buffers.get_mut(self.page).ok_or(fmt::Error)?;
            let n = (page.len() - self.offset).min(tail.len());
            page[self.offset..self.offset + n].copy_from_slice(&tail[..n]);
            self.offset += n;
            self.bytes += n;
            tail = &tail[n..];
            if self.offset == page.len() {
                self.page += 1;
                self.offset = 0;
            }
        }
        Ok(())
    }
}

pub(crate) fn inspect(op: usize, dst: usize, size: usize) -> isize {
    if !(1..=abi::LIMIT).contains(&size) {
        return -1;
    }
    let Some(buf) = user_access::buffer(current_user_token(), dst as *const u8, size, true) else {
        return -1;
    };
    let mut out = Output {
        buf,
        page: 0,
        offset: 0,
        bytes: 0,
    };
    // Shell 的 info、ps、sched 等命令共用这个入口，快照直接写入调用者提供的缓冲区。
    let result = match op {
        abi::INFO => info(&mut out),
        abi::PS => processes(&mut out),
        abi::SCHED => scheduler(&mut out),
        abi::FREE => memory(&mut out),
        abi::FILES => files(&mut out),
        abi::RESOURCES => resources(&mut out),
        _ => return -1,
    };
    if result.is_err() {
        -2
    } else {
        out.bytes as isize
    }
}

fn resources(out: &mut Output) -> fmt::Result {
    let (total, used, free, peak) = crate::mm::frame_counts();
    let (heap_user, heap_actual) = crate::mm::heap_usage();
    let (pipes, blocks, wakes, limit) = crate::fs::pipe::counts();
    #[cfg(feature = "trace")]
    let (trace_slots, event_bytes) = crate::trace::capacity();
    #[cfg(not(feature = "trace"))]
    let (trace_slots, event_bytes) = (0, 0);
    writeln!(out,
        "frames_total={} frames_used={} frames_free={} frames_peak={} heap_user={} heap_actual={} pids={} timed_waiters={} pipes={} pipe_blocks={} pipe_wakes={} pipe_limit={} trace_slots={} trace_event_bytes={}",
        total, used, free, peak, heap_user, heap_actual, super::pid::live_count(), super::sleepers(),
        pipes, blocks, wakes, limit, trace_slots, event_bytes)
}

fn info(out: &mut Output) -> fmt::Result {
    writeln!(
        out,
        "KernelProject v{}   RV64 / Sv39 / QEMU virt / 1 hart",
        env!("CARGO_PKG_VERSION")
    )?;
    writeln!(
        out,
        "policy={}   timer={} Hz   trace={}   bench={}",
        super::SCHEDULER_NAME,
        timer::TICKS_PER_SEC,
        cfg!(feature = "trace"),
        cfg!(feature = "benchmark")
    )?;
    writeln!(out, "timer_mode={}   timed_waiters={}", timer_mode(), super::sleepers())
}

fn memory(out: &mut Output) -> fmt::Result {
    let (total, used, free, peak) = crate::mm::frame_counts();
    let k = crate::config::PAGE_SIZE / 1024;
    writeln!(
        out,
        "Managed physical frames   ({} KiB/page, excludes kernel & firmware)",
        k
    )?;
    writeln!(
        out,
        "             TOTAL       USED       FREE       PEAK USED"
    )?;
    writeln!(
        out,
        "pages   {:>10} {:>10} {:>10} {:>15}",
        total, used, free, peak
    )?;
    writeln!(
        out,
        "KiB     {:>10} {:>10} {:>10} {:>15}",
        total * k,
        used * k,
        free * k,
        peak * k
    )
}

fn files(out: &mut Output) -> fmt::Result {
    let mut entries = crate::fs::ROOT_INODE.try_ls().ok_or(fmt::Error)?;
    entries.sort_unstable();
    for name in entries {
        writeln!(out, "{}", name.escape_debug())?;
    }
    Ok(())
}

fn processes(out: &mut Output) -> fmt::Result {
    let now = timer::get_time();
    let policy = SCHEDULER.exclusive_access();
    #[cfg(not(feature = "mlfq"))]
    drop(policy);
    let mut pending = Vec::new();
    pending.try_reserve_exact(super::pid::live_count()).map_err(|_| fmt::Error)?;
    pending.push(INITPROC.clone());
    writeln!(
        out,
        " PID PPID STATE     LVL    DISPATCH    CPU(ms)  PROGRAM"
    )?;
    while let Some(task) = pending.pop() {
        let t = task.inner_exclusive_access();
        let pid = task.getpid();
        let ppid = t
            .parent
            .as_ref()
            .and_then(|p| p.upgrade())
            .map_or(0, |p| p.getpid());
        let status = match t.task_status {
            TaskStatus::Running => "RUNNING",
            TaskStatus::Ready => "READY",
            TaskStatus::Blocked => "BLOCKED",
            TaskStatus::Zombie => "ZOMBIE",
        };
        #[cfg(feature = "mlfq")]
        let level = match t.task_status {
            TaskStatus::Running => Some(policy.active_level()),
            TaskStatus::Ready => policy.ready_tasks().find_map(|(q, task)| (task.getpid() == pid).then_some(q)),
            TaskStatus::Blocked => t.child_wait.as_ref().map(|w| w.slice.level)
                .or_else(|| t.timer_wait.as_ref().map(|w| w.slice.level))
                .or_else(|| t.pipe_wait.as_ref().map(|w| w.slice.level)),
            TaskStatus::Zombie => None,
        }
        .map_or("-", |q| ["Q0", "Q1", "Q2"][q]);
        #[cfg(not(feature = "mlfq"))]
        let level = "-";
        let run = if t.task_status == TaskStatus::Running {
            now.wrapping_sub(t.usage.started)
        } else {
            0
        };
        let us = micros(t.usage.elapsed.saturating_add(run));
        writeln!(
            out,
            "{:>4} {:>4} {:<9} {:<3} {:>11} {:>7}.{:02}  {}{}",
            pid,
            ppid,
            status,
            level,
            t.usage.dispatches,
            us / 1000,
            (us % 1000) / 10,
            t.name.escape_debug(),
            if t.timer_wait.is_some() { " [timer]" } else if t.child_wait.is_some() { " [child]" }
            else if let Some(p) = &t.pipe_wait { if p.write { " [pipe-write]" } else { " [pipe-read]" } }
            else { "" }
        )?;
        pending.extend(t.children.iter().rev().cloned());
    }
    Ok(())
}

fn scheduler(out: &mut Output) -> fmt::Result {
    let policy = SCHEDULER.exclusive_access();
    let active = current_task().unwrap().getpid();
    let counts = *COUNTS.exclusive_access();
    writeln!(
        out,
        "Scheduler   {}   running PID {}   tick {} us",
        super::SCHEDULER_NAME,
        active,
        micros(timer::tick_units())
    )?;
    #[cfg(feature = "mlfq-aging")]
    writeln!(
        out,
        "Aging(ms)={}   Q1 wake={}   Q0 demotion wake={}",
        option_env!("KERNEL_AGING_MS").unwrap_or("200"),
        option_env!("KERNEL_WAIT_WAKE_PRIORITY").unwrap_or("0"),
        option_env!("KERNEL_WAIT_WAKE_Q0_DEMOTION").unwrap_or("0")
    )?;
    #[cfg(feature = "mlfq")]
    let queues = policy.quanta();
    #[cfg(not(feature = "mlfq"))]
    let queues = [1];
    for (level, quantum) in queues.iter().enumerate() {
        write!(
            out,
            "{}   {:>2} tick   ready PIDs",
            if cfg!(feature = "mlfq") {
                ["Q0", "Q1", "Q2"][level]
            } else {
                "RR"
            },
            quantum
        )?;
        let mut empty = true;
        for (_, t) in policy.ready_tasks().filter(|(q, _)| *q == level) {
            write!(out, " {}", t.getpid())?;
            empty = false;
        }
        writeln!(out, "{}", if empty { " -" } else { "" })?;
    }
    writeln!(
        out,
        "dispatch={}  preempt={}  yield={}  input_poll={}",
        counts.dispatch, counts.preempt, counts.voluntary, counts.poll
    )?;
    writeln!(out, "child_wait={}  wakeup={}", counts.block, counts.wake)?;
    let (pipes, blocks, wakes, _) = crate::fs::pipe::counts();
    writeln!(out, "pipes={}  pipe_block={}  pipe_wake={}", pipes, blocks, wakes)?;
    writeln!(out, "timer_mode={}  timed_waiters={}  sleep_block={}  timer_wake={}  sleep_poll_yield={}",
        timer_mode(), super::sleepers(), counts.sleep_block, counts.sleep_wake, counts.sleep_poll_yield)?;
    #[cfg(feature = "mlfq-runtime")]
    {
        writeln!(
            out,
            "Budget overrun at first exhaustion     samples     mean(us)     max(us)"
        )?;
        for (q, [n, sum, peak]) in policy.overruns.iter().copied().enumerate() {
            if n > 0 {
                writeln!(
                    out,
                    "Q{}                                   {:>9} {:>12} {:>11}",
                    q,
                    n,
                    micros(sum) / n,
                    micros(peak)
                )?;
            } else {
                writeln!(
                    out,
                    "Q{}                                   {:>9} {:>12} {:>11}",
                    q, 0, "-", "-"
                )?;
            }
        }
    }
    Ok(())
}
