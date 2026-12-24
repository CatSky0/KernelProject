//! File and filesystem-related syscalls
use crate::fs::{OpenFlags, open_file};
use crate::mm::user_access;
use crate::task::{current_task, current_user_token};

pub fn sys_file_size(path: *const u8) -> isize {
    user_access::path(current_user_token(), path)
        .and_then(|name| crate::fs::ROOT_INODE.find(name.as_str()))
        .map_or(-1, |file| file.byte_size() as isize)
}

pub fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    sys_write_mode(fd, buf, len, false)
}

pub fn sys_write_mode(fd: usize, buf: *const u8, len: usize, nonblocking: bool) -> isize {
    let token = current_user_token();
    let task = current_task().unwrap();
    let inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        if !file.writable() {
            return -1;
        }
        let file = file.clone();
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        let Some(buffer) = user_access::buffer(token, buf, len, false) else {
            return -1;
        };
        if nonblocking { file.try_write(buffer) } else { file.write(buffer) }
    } else {
        -1
    }
}

pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    sys_read_mode(fd, buf, len, false)
}

pub fn sys_read_mode(fd: usize, buf: *const u8, len: usize, nonblocking: bool) -> isize {
    let token = current_user_token();
    let task = current_task().unwrap();
    let inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if let Some(file) = &inner.fd_table[fd] {
        let file = file.clone();
        if !file.readable() {
            return -1;
        }
        // release current task TCB manually to avoid multi-borrow
        drop(inner);
        let Some(buffer) = user_access::buffer(token, buf, len, true) else {
            return -1;
        };
        if nonblocking { file.try_read(buffer) } else { file.read(buffer) }
    } else {
        -1
    }
}

pub fn sys_open(path: *const u8, flags: u32) -> isize {
    let task = current_task().unwrap();
    let token = current_user_token();
    let Some(path) = user_access::path(token, path) else {
        return -1;
    };
    let Some(flags) = OpenFlags::from_bits(flags) else {
        return -1;
    };
    if flags.contains(OpenFlags::WRONLY | OpenFlags::RDWR) {
        return -1;
    }
    let mut inner = task.inner_exclusive_access();
    let used = inner.fd_table.iter().flatten().count();
    let growth = usize::from(used == inner.fd_table.len());
    if used >= 128 || inner.fd_table.try_reserve(growth).is_err() {
        return -1;
    }
    drop(inner);
    if let Some(inode) = open_file(path.as_str(), flags) {
        let mut inner = task.inner_exclusive_access();
        let fd = inner.alloc_fd();
        inner.fd_table[fd] = Some(inode);
        fd as isize
    } else {
        -1
    }
}

pub fn sys_close(fd: usize) -> isize {
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    if fd >= inner.fd_table.len() {
        return -1;
    }
    if inner.fd_table[fd].is_none() {
        return -1;
    }
    // 释放文件可能唤醒管道对端，下面先解除任务的可变借用再销毁文件引用。
    let file = inner.fd_table[fd].take();
    drop(inner);
    drop(file);
    0
}

pub fn sys_pipe(address: *const u8) -> isize {
    // 先验证返回两个 RV64 描述符所需的可写用户缓冲区，再创建管道。
    let Some(mut output) = user_access::buffer(current_user_token(), address, 16, true) else {
        return -1;
    };
    let task = current_task().unwrap();
    let mut inner = task.inner_exclusive_access();
    let used = inner.fd_table.iter().flatten().count();
    // 先为两个描述符预留容量，管道创建成功后分配表项便无需再次扩容。
    let growth = 2usize.saturating_sub(inner.fd_table.len() - used);
    if used > 126 || inner.fd_table.try_reserve(growth).is_err() {
        return -1;
    }
    drop(inner);
    let Some((read, write)) = crate::fs::pipe::open() else { return -1; };
    let mut inner = task.inner_exclusive_access();
    let rfd = inner.alloc_fd();
    inner.fd_table[rfd] = Some(read);
    let wfd = inner.alloc_fd();
    inner.fd_table[wfd] = Some(write);
    let bytes = rfd.to_le_bytes().into_iter().chain(wfd.to_le_bytes());
    for (destination, value) in output.buffers.iter_mut().flat_map(|page| page.iter_mut()).zip(bytes) {
        *destination = value;
    }
    0
}
