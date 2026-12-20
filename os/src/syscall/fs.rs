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
        file.write(buffer) as isize
    } else {
        -1
    }
}

pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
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
        file.read(buffer) as isize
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
    if task
        .inner_exclusive_access()
        .fd_table
        .iter()
        .filter(|fd| fd.is_some())
        .count()
        >= 128
    {
        return -1;
    }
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
    inner.fd_table[fd].take();
    0
}
