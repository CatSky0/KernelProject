// Source: https://github.com/rcore-os/rCore-Tutorial-v3/blob/47bbec297476f0009b8b3ac99fc9fb11743bd837/os/src/fs/inode.rs (GPL-3.0).
//! Open file descriptions and the root filesystem.
use super::File;
use crate::drivers::BLOCK_DEVICE;
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use bitflags::*;
use easy_fs::{EasyFileSystem, Inode};
use lazy_static::*;
/// A wrapper around a filesystem inode
/// to implement File trait atop
pub struct OSInode {
    readable: bool,
    writable: bool,
    inner: UPSafeCell<OSInodeInner>,
}
/// The OS inode inner in 'UPSafeCell'
pub struct OSInodeInner {
    offset: usize,
    inode: Inode,
}

impl OSInode {
    /// Construct an OS inode from a inode
    pub fn new(readable: bool, writable: bool, inode: Inode) -> Self {
        Self {
            readable,
            writable,
            inner: unsafe { UPSafeCell::new(OSInodeInner { offset: 0, inode }) },
        }
    }

}

lazy_static! {
    pub static ref ROOT_INODE: Arc<Inode> = {
        let efs = EasyFileSystem::open(BLOCK_DEVICE.clone());
        Arc::new(EasyFileSystem::root_inode(&efs))
    };
}
/// List all files in the filesystems
pub fn list_apps() {
    println!("/**** APPS ****");
    for app in ROOT_INODE.ls() {
        println!("{}", app);
    }
    println!("**************/");
}

bitflags! {
    ///Open file flags
    pub struct OpenFlags: u32 {
        ///Read only
        const RDONLY = 0;
        ///Write only
        const WRONLY = 1 << 0;
        ///Read & Write
        const RDWR = 1 << 1;
        ///Allow create
        const CREATE = 1 << 9;
        ///Clear file and return an empty one
        const TRUNC = 1 << 10;
    }
}

impl OpenFlags {
    /// Do not check validity for simplicity
    /// Return (readable, writable)
    pub fn read_write(&self) -> (bool, bool) {
        if self.contains(Self::RDWR) {
            (true, true)
        } else if self.contains(Self::WRONLY) {
            (false, true)
        } else {
            (true, false)
        }
    }
}
///Open file with flags
pub fn open_file(name: &str, flags: OpenFlags) -> Option<Arc<OSInode>> {
    let (readable, writable) = flags.read_write();
    // Truncation changes the file. Reject it before lookup or creation when
    // the caller requested a read-only descriptor (RDONLY has no set bits).
    if flags.contains(OpenFlags::TRUNC) && !writable {
        return None;
    }
    // Reserve the open description before creating or truncating a file.
    let mut storage = Arc::try_new_uninit().ok()?;
    let inode = match ROOT_INODE.find(name) {
        Some(inode) => {
            if flags.contains(OpenFlags::TRUNC) && !inode.clear() {
                return None;
            }
            inode
        }
        None if flags.contains(OpenFlags::CREATE) => ROOT_INODE.create(name)?,
        None => return None,
    };
    Arc::get_mut(&mut storage).unwrap().write(OSInode::new(readable, writable, inode));
    Some(unsafe { storage.assume_init() })
}

impl File for OSInode {
    fn readable(&self) -> bool {
        self.readable
    }
    fn writable(&self) -> bool {
        self.writable
    }
    fn read(&self, mut buf: UserBuffer) -> isize {
        let mut inner = self.inner.exclusive_access();
        let mut total_read_size = 0usize;
        for slice in buf.buffers.iter_mut() {
            let read_size = inner.inode.read_at(inner.offset, *slice);
            if read_size == 0 {
                break;
            }
            inner.offset += read_size;
            total_read_size += read_size;
        }
        total_read_size as isize
    }
    fn write(&self, buf: UserBuffer) -> isize {
        let mut inner = self.inner.exclusive_access();
        let mut total_write_size = 0usize;
        for slice in buf.buffers.iter() {
            let write_size = inner.inode.write_at(inner.offset, *slice);
            inner.offset += write_size;
            total_write_size += write_size;
            if write_size < slice.len() {
                return if total_write_size == 0 { -1 } else { total_write_size as isize };
            }
        }
        total_write_size as isize
    }
}
