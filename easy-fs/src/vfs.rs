// Source: https://github.com/rcore-os/rCore-Tutorial-v3/blob/47bbec297476f0009b8b3ac99fc9fb11743bd837/easy-fs/src/vfs.rs (GPL-3.0).
use super::{
    block_cache_sync_all, get_block_cache, BlockDevice, DirEntry, DiskInode, DiskInodeType,
    EasyFileSystem, DIRENT_SZ,
};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use spin::{Mutex, MutexGuard};
/// Virtual filesystem layer over easy-fs
pub struct Inode {
    block_id: usize,
    block_offset: usize,
    fs: Arc<Mutex<EasyFileSystem>>,
    block_device: Arc<dyn BlockDevice>,
}

impl Inode {
    /// Logical byte count from the on-disk inode, without reading file contents.
    pub fn byte_size(&self) -> usize {
        let _guard = self.fs.lock();
        self.read_disk_inode(|inode| inode.size as usize)
    }

    /// Create a vfs inode
    pub fn new(
        block_id: u32,
        block_offset: usize,
        fs: Arc<Mutex<EasyFileSystem>>,
        block_device: Arc<dyn BlockDevice>,
    ) -> Self {
        Self {
            block_id: block_id as usize,
            block_offset,
            fs,
            block_device,
        }
    }
    /// Call a function over a disk inode to read it
    fn read_disk_inode<V>(&self, f: impl FnOnce(&DiskInode) -> V) -> V {
        get_block_cache(self.block_id, Arc::clone(&self.block_device))
            .lock()
            .read(self.block_offset, f)
    }
    /// Call a function over a disk inode to modify it
    fn modify_disk_inode<V>(&self, f: impl FnOnce(&mut DiskInode) -> V) -> V {
        get_block_cache(self.block_id, Arc::clone(&self.block_device))
            .lock()
            .modify(self.block_offset, f)
    }
    /// Find inode under a disk inode by name
    fn find_inode_id(&self, name: &str, disk_inode: &DiskInode) -> Option<u32> {
        // assert it is a directory
        assert!(disk_inode.is_dir());
        let file_count = (disk_inode.size as usize) / DIRENT_SZ;
        let mut dirent = DirEntry::empty();
        for i in 0..file_count {
            assert_eq!(
                disk_inode.read_at(DIRENT_SZ * i, dirent.as_bytes_mut(), &self.block_device,),
                DIRENT_SZ,
            );
            if dirent.name() == name {
                return Some(dirent.inode_number() as u32);
            }
        }
        None
    }
    /// Find inode under current inode by name
    pub fn find(&self, name: &str) -> Option<Inode> {
        let fs = self.fs.lock();
        self.read_disk_inode(|disk_inode| {
            self.find_inode_id(name, disk_inode).map(|inode_id| {
                let (block_id, block_offset) = fs.get_disk_inode_pos(inode_id);
                Self::new(block_id, block_offset, self.fs.clone(), self.block_device.clone())
            })
        })
    }
    /// Increase the size of a disk inode
    fn increase_size(
        &self,
        new_size: u32,
        disk_inode: &mut DiskInode,
        fs: &mut MutexGuard<EasyFileSystem>,
    ) -> Option<()> {
        if new_size <= disk_inode.size {
            return Some(());
        }
        let blocks_needed = disk_inode.blocks_num_needed(new_size);
        let mut reserved = Vec::new();
        reserved.try_reserve_exact(blocks_needed as usize).ok()?;
        for _ in 0..blocks_needed {
            let Some(block) = fs.alloc_data() else {
                for block in reserved {
                    fs.dealloc_data(block);
                }
                return None;
            };
            reserved.push(block);
        }
        disk_inode.increase_size(new_size, reserved, &self.block_device);
        Some(())
    }

    /// Create a file, committing the inode and directory entry together.
    pub fn create(&self, name: &str) -> Option<Inode> {
        let mut fs = self.fs.lock();
        if self.read_disk_inode(|root| self.find_inode_id(name, root)).is_some() {
            return None;
        }
        let new_inode_id = fs.alloc_inode()?;
        let dirent = DirEntry::new(name, new_inode_id);
        let inserted = self.modify_disk_inode(|root| {
            let offset = root.size as usize;
            let new_size = offset.checked_add(DIRENT_SZ)?;
            if new_size > DiskInode::MAX_SIZE {
                return None;
            }
            self.increase_size(new_size as u32, root, &mut fs)?;
            assert_eq!(root.write_at(offset, dirent.as_bytes(), &self.block_device), DIRENT_SZ);
            Some(())
        });
        if inserted.is_none() {
            fs.dealloc_inode(new_inode_id);
            return None;
        }
        let (block_id, block_offset) = fs.get_disk_inode_pos(new_inode_id);
        get_block_cache(block_id as usize, self.block_device.clone())
            .lock()
            .modify(block_offset, |inode: &mut DiskInode| inode.initialize(DiskInodeType::File));
        block_cache_sync_all();
        Some(Self::new(block_id, block_offset, self.fs.clone(), self.block_device.clone()))
    }
    /// List inodes under current inode
    pub fn ls(&self) -> Vec<String> {
        self.try_ls().expect("allocate directory listing")
    }

    /// Read directory names with fallible allocation.
    pub fn try_ls(&self) -> Option<Vec<String>> {
        let _fs = self.fs.lock();
        self.read_disk_inode(|disk_inode| {
            let file_count = (disk_inode.size as usize) / DIRENT_SZ;
            let mut v = Vec::new();
            v.try_reserve_exact(file_count).ok()?;
            for i in 0..file_count {
                let mut dirent = DirEntry::empty();
                assert_eq!(
                    disk_inode.read_at(i * DIRENT_SZ, dirent.as_bytes_mut(), &self.block_device,),
                    DIRENT_SZ,
                );
                let mut name = String::new();
                name.try_reserve_exact(dirent.name().len()).ok()?;
                name.push_str(dirent.name());
                v.push(name);
            }
            Some(v)
        })
    }
    /// Read data from current inode
    pub fn read_at(&self, offset: usize, buf: &mut [u8]) -> usize {
        let _fs = self.fs.lock();
        self.read_disk_inode(|disk_inode| disk_inode.read_at(offset, buf, &self.block_device))
    }
    /// Write a slice, leaving size and contents intact if the slice cannot fit.
    pub fn write_at(&self, offset: usize, buf: &[u8]) -> usize {
        if buf.is_empty() {
            return 0;
        }
        let Some(end) = offset.checked_add(buf.len()).filter(|&end| end <= DiskInode::MAX_SIZE) else {
            return 0;
        };
        let mut fs = self.fs.lock();
        let size = self.modify_disk_inode(|inode| {
            if self.increase_size(end as u32, inode, &mut fs).is_none() {
                return 0;
            }
            inode.write_at(offset, buf, &self.block_device)
        });
        block_cache_sync_all();
        size
    }

    /// Truncate the file. Returns false if bookkeeping could not be allocated.
    pub fn clear(&self) -> bool {
        let mut fs = self.fs.lock();
        let cleared = self.modify_disk_inode(|inode| {
            let Some(blocks) = inode.clear_size(&self.block_device) else {
                return false;
            };
            for block in blocks {
                fs.dealloc_data(block);
            }
            true
        });
        block_cache_sync_all();
        cleared
    }
}
