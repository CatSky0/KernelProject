//! Simulated acquisition, compute and result processes joined by two pipes.
use crate::{clock_us, close, exit, fork, inspect_abi, pipe, pipe_try_read, pipe_try_write,
            read, sleep_until_us, snapshot, trace_control, trace_mark, waitpid_blocking, write, yield_};
use core::hint::black_box;

const COUNT: usize = 24;
const SIZE: usize = 64;
const BACKGROUND: usize = 6;
const RECORDS: usize = 384;
const CHECKPOINT: usize = 16;
const BG_PASSES: usize = 8192;
const PROCESS_PASSES: usize = 65536;

fn mark(tag: usize, value: usize) {
    assert_eq!(trace_mark(tag,value),0);
}

fn io(fd: usize, buf: &mut [u8], write_to_pipe: bool, polling: bool) {
    let mut pos = 0;
    while pos < buf.len() {
        // 管道按字节传输，一次调用可能只完成部分读写，下一次从已传输的位置继续。
        let part = &mut buf[pos..];
        let n = match (write_to_pipe,polling) {
            (true,true) => pipe_try_write(fd,part),
            (false,true) => pipe_try_read(fd,part),
            (true,false) => write(fd,part),
            (false,false) => read(fd,part),
        };
        // 轮询对照组遇到空读或满写时主动让出 CPU，阻塞组由内核等待对端唤醒。
        if polling && n == inspect_abi::PIPE_WOULD_BLOCK {
            yield_();
            continue;
        }
        assert!(n > 0);
        pos += n as usize;
    }
}

fn make_record(id: usize) -> [u8;SIZE] {
    core::array::from_fn(|i| ((29*id+7*i) & 255) as u8)
}

fn digest(id: usize) -> u32 {
    let mut value = id as u32 * 17 + 3;
    for _ in 0..PROCESS_PASSES {
        value = black_box(value).wrapping_add(37);
    }
    value
}

fn expected(id: usize) -> u32 {
    id as u32 * 17 + 3 + PROCESS_PASSES as u32 * 37
}

fn confirm_eof(fd: usize, polling: bool) {
    loop {
        let mut extra = [0];
        let n = if polling { pipe_try_read(fd, &mut extra) } else { read(fd,&mut extra) };
        if polling && n == inspect_abi::PIPE_WOULD_BLOCK { yield_(); }
        else {
            assert_eq!(n,0, "extra IPC data");
            break;
        }
    }
}

fn produce(fd: usize, origin: usize, burst: bool, polling: bool) -> i32 {
    mark(31,0);
    for id in 0..COUNT {
        // 按统一起点计算计划时刻，避免上一次写入阻塞把后续计划整体推迟。
        // Normal 每 28 ms 一条，Burst 每 168 ms 一批。每批 6 条共 384 字节，超过管道的 256 字节容量。
        let planned = origin + if burst { (id/6)*168_000 } else { id*28_000 };
        assert_eq!(sleep_until_us(planned),0);
        mark(36,id);
        io(fd,&mut make_record(id),true,polling);
        mark(37,id);
    }
    close(fd);
    0
}

fn process(read_fd: usize, write_fd: usize, polling: bool) -> i32 {
    mark(32,0);
    for id in 0..COUNT {
        mark(38,id);
        let mut frame = [0;SIZE];
        io(read_fd,&mut frame,false,polling);
        mark(39,id);
        assert_eq!(frame,make_record(id));
        let value = digest(id);
        mark(40,id);
        frame[..4].copy_from_slice(&value.to_le_bytes());
        io(write_fd,&mut frame,true,polling);
        mark(41,id);
    }
    confirm_eof(read_fd,polling);
    close(read_fd);
    close(write_fd);
    0
}

fn result(fd: usize, polling: bool) -> i32 {
    mark(33,0);
    for id in 0..COUNT {
        mark(46,id);
        let mut frame = [0;SIZE];
        io(fd,&mut frame,false,polling);
        let observed = u32::from_le_bytes(frame[..4].try_into().unwrap());
        assert_eq!(observed,expected(id));
        assert_eq!(frame[4..],make_record(id)[4..]);
        mark(42,id);
        mark(43,observed as usize);
    }
    confirm_eof(fd,polling);
    close(fd);
    0
}

fn background(index: usize) -> i32 {
    mark(34,index);
    let mut sum=0u32;
    for i in 0..RECORDS {
        let mut value = (index+1) as u32 * (i+17) as u32;
        let step = (i*2+1) as u32;
        for _ in 0..BG_PASSES {
            value = black_box(value).wrapping_add(step);
        }
        sum = sum.wrapping_add(value);
        if (i+1)%CHECKPOINT==0 { mark(35,i+1); }
    }
    (sum & 0x7fff_ffff) as i32
}

fn wait(pid: isize) -> i32 {
    let mut code = -1;
    assert_eq!(waitpid_blocking(pid,&mut code),pid);
    code
}

const QUERIES: usize = 8;

fn query(origin: usize, burst: bool) -> i32 {
    mark(47, 0);
    for id in 0..QUERIES {
        let offset = if burst { (id / 4) * 168_000 } else { id * 56_000 };
        assert_eq!(sleep_until_us(origin + offset), 0);
        mark(48, id);
        // A short query scans one deterministic sensor record.
        let sum = make_record(id).into_iter().fold(0usize, |sum, byte| sum + byte as usize);
        let expected = (0..SIZE).map(|i| (29 * id + 7 * i) % 256).sum::<usize>();
        assert_eq!(sum, expected);
        mark(49, id);
    }
    0
}

fn coordinate(burst: bool, polling: bool, with_queries: bool) -> i32 {
    let origin = clock_us()+40_000;
    mark(30,origin);
    let mut a=[0;2];
    let mut b=[0;2];
    assert_eq!(pipe(&mut a),0);
    assert_eq!(pipe(&mut b),0);
    let mut pids=[0;3];
    for (role,pid) in pids.iter_mut().enumerate() {
        *pid=fork();
        assert!(*pid>=0);
        if *pid==0 {
            // 四个端点依次为 A 读、A 写、B 读、B 写。采集进程写 A，处理进程读 A 写 B，结果进程读 B。
            let keep = [role==1,role==0,role==2,role==1];
            for (fd,needed) in a.into_iter().chain(b).zip(keep) {
                if !needed { assert_eq!(close(fd),0); }
            }
            exit(match role {
                0 => produce(a[1],origin,burst,polling),
                1 => process(a[0],b[1],polling),
                _ => result(b[0],polling),
            });
        }
    }
    // 协调进程也要关闭继承给子进程的端点，否则它持有的写端会让下游一直等不到 EOF。
    for fd in a.into_iter().chain(b) { assert_eq!(close(fd),0); }

    // 综合演示额外加入短查询，与采集、处理、结果接收和后台计算共同竞争单核 CPU。
    let query_pid = if with_queries {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 { exit(query(origin, burst)); }
        Some(pid)
    } else {
        None
    };
    let mut bg=[0;BACKGROUND];
    for (index,pid) in bg.iter_mut().enumerate() {
        *pid=fork();
        assert!(*pid>=0);
        if *pid==0 { exit(background(index)); }
    }
    for pid in pids { assert_eq!(wait(pid),0); }
    if let Some(pid) = query_pid {
        assert_eq!(wait(pid), 0);
    }
    for (index,pid) in bg.into_iter().enumerate() {
        let checksum=(0..RECORDS).fold(0u32,|sum,i|sum.wrapping_add(
            ((index+1)*(i+17)+BG_PASSES*(2*i+1)) as u32));
        assert_eq!(wait(pid),(checksum & 0x7fff_ffff) as i32);
    }
    mark(44,COUNT);
    0
}

/// Runs a fixed pipeline and emits buffered trace only after all workers exit.
pub fn run(burst: bool, polling: bool) -> i32 {
    run_pipeline(burst, polling, false)
}

pub fn run_demo(burst: bool) -> i32 {
    run_pipeline(burst, false, true)
}

fn run_pipeline(burst: bool, polling: bool, with_queries: bool) -> i32 {
    print!("[ipc-resources-before] {}",snapshot(inspect_abi::RESOURCES).unwrap());
    assert_eq!(trace_control(0,32768),0,"IPC study needs TRACE=1");
    let pid=fork();
    assert!(pid>=0);
    if pid==0 { exit(coordinate(burst, polling, with_queries)); }
    assert_eq!(wait(pid),0);
    assert_eq!(trace_control(2,0),0);
    assert_eq!(trace_control(3,0),0);
    print!("[ipc-resources-after] {}",snapshot(inspect_abi::RESOURCES).unwrap());
    if with_queries {
        println!("[gateway-demo] records=24 queries={} ALL PASSED", QUERIES);
    } else {
        println!("[gateway-ipc] records=24 bytes=64 ALL PASSED");
    }
    0
}
