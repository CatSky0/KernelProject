// Source: https://github.com/rcore-os/rCore-Tutorial-v3/blob/47bbec297476f0009b8b3ac99fc9fb11743bd837/os/src/fs/mod.rs (GPL-3.0).
//! File system in os
mod inode;
mod stdio;

use crate::mm::UserBuffer;
/// File trait
pub trait File: Send + Sync {
    /// If readable
    fn readable(&self) -> bool;
    /// If writable
    fn writable(&self) -> bool;
    /// Read file to `UserBuffer`
    fn read(&self, buf: UserBuffer) -> usize;
    /// Write `UserBuffer` to file
    fn write(&self, buf: UserBuffer) -> usize;
}

pub use inode::{OSInode, OpenFlags, list_apps, open_file};
pub(crate) use inode::ROOT_INODE;
pub use stdio::{Stdin, Stdout};
