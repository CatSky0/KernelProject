#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::hint::black_box;
use user_lib::{
    benchmark_control, exit, fork, get_time, read, try_waitpid, waitpid_blocking, yield_,
};

const MAX_TASKS: usize = 64;
const TIMEOUT_MS: isize = 12_000;

fn configuration() -> [usize; 6] {
    println!("[benchmark] CONFIG");
    let mut line = [0; 128];
    let mut length = 0;
    loop {
        let mut byte = [0];
        assert_eq!(read(0, &mut byte), 1);
        if matches!(byte[0], b'\n' | b'\r') {
            break;
        }
        assert!(length < line.len(), "configuration line too long");
        line[length] = byte[0];
        length += 1;
    }
    let input = core::str::from_utf8(&line[..length]).unwrap();
    let mut fields = input.split_ascii_whitespace();
    let values = core::array::from_fn(|index| {
        fields
            .next()
            .unwrap_or(if index == 5 { "0" } else { "" })
            .parse()
            .unwrap()
    });
    assert!(fields.next().is_none());
    values
}

fn steps(scene: usize, base: usize, index: usize) -> usize {
    if scene == 0 && index % 2 == 1 {
        base * 4
    } else {
        base
    }
}

fn compute(count: usize, chunk: usize, initial_yields: usize) -> i32 {
    let mut state = 0x243f6a8885a308d3u64;
    for _ in 0..initial_yields {
        yield_();
    }
    let mut remaining = count;
    while remaining > 0 {
        let batch = remaining.min(chunk);
        for _ in 0..batch {
            state = black_box(state)
                .rotate_left(7)
                .wrapping_mul(0x9e3779b185ebca87)
                .wrapping_add(0x632be59bd9b4e019);
        }
        remaining -= batch;
        if remaining > 0 {
            yield_();
        }
    }
    (state & 0x7fffffff) as i32
}

fn spawn(scene: usize, base: usize, chunk: usize, index: usize) -> isize {
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        let count = steps(scene, base, index);
        let chunk = if scene == 2 && index == 1 {
            chunk
        } else {
            count
        };
        exit(compute(count, chunk, if scene == 4 { 4 } else { 0 }));
    }
    pid
}

fn reap(pid: isize, deadline: isize, blocking: bool) -> i32 {
    let mut code = -1;
    if blocking {
        assert_eq!(waitpid_blocking(pid, &mut code), pid);
        return code;
    }
    loop {
        let result = try_waitpid(pid, &mut code);
        if result != -2 {
            assert_eq!(result, pid);
            return code;
        }
        assert!(get_time() < deadline, "benchmark guest timeout");
        yield_();
    }
}

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let [scene, count, base, chunk, mode, waiting] = configuration();
    assert!(scene <= 4 && (2..=MAX_TASKS).contains(&count));
    assert!((1024..=4_194_304).contains(&base) && (1024..=base).contains(&chunk));
    assert!((scene != 2 || count == 2) && (scene != 4 || count == 3));
    let deadline = get_time() + TIMEOUT_MS;
    let mut pids = [0; MAX_TASKS];
    let mut statuses = [0; MAX_TASKS];
    assert!(waiting <= 1);
    assert_eq!(benchmark_control(0, mode | (waiting << 8)), 0);
    let batch = match scene {
        3 => 1,
        4 => 2,
        _ => count,
    };
    for start in (0..count).step_by(batch) {
        let end = (start + batch).min(count);
        for index in start..end {
            pids[index] = spawn(scene, base, chunk, index);
        }
        for index in start..end {
            statuses[index] = reap(pids[index], deadline, waiting == 1);
        }
    }
    assert_eq!(benchmark_control(1, 0), 0);
    let short_checksum = compute(base, base, 0);
    let long_checksum = if scene == 0 {
        compute(base * 4, base * 4, 0)
    } else {
        short_checksum
    };
    for index in 0..count {
        let expected = if scene == 0 && index % 2 == 1 {
            long_checksum
        } else {
            short_checksum
        };
        assert_eq!(statuses[index], expected);
        println!(
            "[benchmark] WORKER ordinal={} pid={} steps={} checksum={}",
            index + 1,
            pids[index],
            steps(scene, base, index),
            statuses[index]
        );
    }
    if matches!(scene, 3 | 4) {
        assert!(
            pids[..count]
                .iter()
                .enumerate()
                .any(|(i, pid)| pids[..i].contains(pid))
        );
    }
    println!(
        "[benchmark] INPUT scene={} count={} steps={} chunk={} mode={}",
        scene, count, base, chunk, mode
    );
    println!("[benchmark] ALL PASSED");
    0
}
