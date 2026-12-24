//! Reproducible simulated edge-gateway workloads. All logs are buffered during work.
use crate::{exit, fork, trace_control, trace_mark, waitpid_blocking, yield_};
use core::hint::black_box;

const BACKGROUND: usize = 6;
const HISTORICAL: usize = 384;
const PASSES: usize = 8192;
const BATCH_SIZE: usize = 192;
const QUERY_SIZE: usize = 16;
const QUERY_COUNT: usize = 24;
const ROUND_COUNT: usize = 4;
const PROGRESS_INTERVAL: usize = 16;
const MASK: u32 = 0x7fff_ffff;

const BEGIN: usize = 1;
const BACKGROUND_START: usize = 2;
const PROGRESS: usize = 3;
const QUERY_ISSUE: usize = 4;
const QUERY: usize = 5;
const BATCH: usize = 6;
const HISTORICAL_SUM: usize = 7;
const END: usize = 8;
const QUERY_RETURN: usize = 9;

fn mark<const TRACE: bool>(code: usize, value: usize) {
    if TRACE {
        assert_eq!(trace_mark(code, value), 0);
    }
}

/// Generate a device number, millisecond record timestamp and status, then
/// reduce the fields into a reproducible score.
fn record(index: usize) -> u32 {
    let device = (17 * index + 3) % 32;
    let timestamp = 1_000 + 25 * index;
    let status = (index ^ (index >> 3)) & 3;
    (timestamp + (device << 24) + (status << 19)) as u32
}

fn reduce<const TRACE: bool>(first: usize, count: usize, passes: usize, progress: bool) -> i32 {
    let mut checksum = 0u32;
    for offset in 0..count {
        let value = record(first + offset);
        let step = (value.rotate_left(7) | 1).wrapping_mul(31);
        let mut sample = value;
        for _ in 0..passes {
            sample = black_box(sample).wrapping_add(step);
        }
        checksum = checksum.wrapping_add(sample.rotate_left((offset & 31) as u32));
        if progress && (offset + 1) % PROGRESS_INTERVAL == 0 {
            mark::<TRACE>(PROGRESS, offset + 1);
        }
    }
    (checksum & MASK) as i32
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    Historical,
    Query,
    Batch,
}

#[derive(Clone, Copy)]
struct Child {
    pid: isize,
    job: Job,
    id: usize,
}

fn spawn<const TRACE: bool>(job: Job, id: usize) -> Child {
    if job == Job::Query {
        // 在 fork 前记录请求发出时刻，查询响应时间包含创建子进程和等待调度的开销。
        mark::<TRACE>(QUERY_ISSUE, id);
    }
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        let result = match job {
            Job::Historical => {
                mark::<TRACE>(BACKGROUND_START, id);
                reduce::<TRACE>(id * HISTORICAL, HISTORICAL, PASSES, true)
            }
            Job::Query => {
                mark::<TRACE>(QUERY, id);
                reduce::<TRACE>(8192 + 7 * id, QUERY_SIZE, 0, false)
            }
            Job::Batch => {
                mark::<TRACE>(BATCH, id);
                reduce::<TRACE>(16_384 + id * BATCH_SIZE, BATCH_SIZE, 256, false)
            }
        };
        exit(result);
    }
    Child { pid, job, id }
}

fn reap<const TRACE: bool>(
    children: &mut alloc::vec::Vec<Child>,
    historical_sum: &mut usize,
    response: &mut [usize; QUERY_COUNT],
) -> Job {
    let mut checksum = 0;
    let pid = waitpid_blocking(-1, &mut checksum);
    let index = children.iter().position(|task| task.pid == pid).unwrap();
    let child = children.swap_remove(index);
    assert!(checksum >= 0);
    match child.job {
        Job::Historical => *historical_sum += checksum as usize,
        Job::Query => {
            if TRACE {
                // 以父进程回收到查询结果为终点，子进程退出后父进程还可能等待调度。
                mark::<TRACE>(QUERY_RETURN, child.id);
            } else {
                response[child.id] = crate::clock_us() - response[child.id];
            }
        }
        Job::Batch => {}
    }
    child.job
}

fn coordinate<const TRACE: bool>(burst: bool) -> i32 {
    let mut live = alloc::vec::Vec::with_capacity(BACKGROUND + QUERY_COUNT + ROUND_COUNT);
    let mut response = [0usize; QUERY_COUNT];
    let start = if TRACE { 0 } else { crate::clock_us() };
    let mut sum = 0;
    mark::<TRACE>(BEGIN, usize::from(burst));
    for id in 0..BACKGROUND {
        live.push(spawn::<TRACE>(Job::Historical, id));
    }
    // One deliberate handoff gives the new analyzers a chance to start.
    // All subsequent inter-round waits block on child completion.
    yield_();
    // 两种负载的查询总量相同。Burst 把更多查询集中到首轮，便于对比排队延迟。
    let arrivals = if burst {
        [12, 4, 4, 4]
    } else {
        [6; ROUND_COUNT]
    };
    let mut query = 0;
    for (round, count) in arrivals.into_iter().enumerate() {
        for _ in 0..count {
            if !TRACE {
                response[query] = crate::clock_us();
            }
            live.push(spawn::<TRACE>(Job::Query, query));
            query += 1;
        }
        live.push(spawn::<TRACE>(Job::Batch, round));
        // 每轮只等本轮查询和一个批处理完成。顺带回收的后台进程不抵扣本轮任务数。
        let mut remaining = count + 1;
        while remaining > 0 {
            if reap::<TRACE>(&mut live, &mut sum, &mut response) != Job::Historical {
                remaining -= 1;
            }
        }
    }
    while !live.is_empty() {
        assert!(reap::<TRACE>(&mut live, &mut sum, &mut response) == Job::Historical);
    }
    mark::<TRACE>(HISTORICAL_SUM, sum);
    mark::<TRACE>(END, query);
    if !TRACE {
        let elapsed = crate::clock_us() - start;
        response.sort_unstable();
        let middle = QUERY_COUNT / 2;
        let median = (response[middle - 1] + response[middle]) / 2;
        println!(
            "查询返回时间  中位数 {} us    最慢 {} us",
            median,
            response[QUERY_COUNT - 1]
        );
        println!(
            "整轮耗时 {} us    queries={}    checksum={}",
            elapsed, query, sum
        );
        if sum != 8_247_587_851 || query != QUERY_COUNT {
            println!("[gateway] CHECK FAILED");
            return 1;
        }
        println!("[gateway] OK    单轮演示，正式比较请采集多轮 TRACE");
    }
    0
}

/// Same work and arrival pattern, but no trace collection or serial dump.
pub fn preview(burst: bool) -> i32 {
    println!("模拟网关  |  6 个后台分析进程 + 24 个短查询 + 4 个批处理");
    println!(
        "四轮查询  |  {}",
        if burst {
            "burst    12 / 4 / 4 / 4"
        } else {
            "normal    6 / 6 / 6 / 6"
        }
    );
    coordinate::<false>(burst)
}

pub fn run(burst: bool) -> i32 {
    assert_eq!(trace_control(0, 8192), 0, "gateway requires TRACE=1");
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        exit(coordinate::<true>(burst));
    }
    let mut status = -1;
    assert_eq!(waitpid_blocking(pid, &mut status), pid);
    assert_eq!(status, 0);
    assert_eq!(trace_control(2, 0), 0);
    assert_eq!(trace_control(3, 0), 0);
    println!("[gateway] ALL PASSED");
    0
}
