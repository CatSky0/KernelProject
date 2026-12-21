// Source: https://github.com/rcore-os/rCore-Tutorial-v3/blob/47bbec297476f0009b8b3ac99fc9fb11743bd837/easy-fs/src/block_cache.rs (GPL-3.0).
use super::{BlockDevice, BLOCK_SZ};
use alloc::sync::Arc;
use core::ptr::{addr_of, addr_of_mut};
use lazy_static::*;
use spin::Mutex;

#[repr(align(512))]
struct CacheData([u8; BLOCK_SZ]);

/// Cached block inside memory
pub struct BlockCache {
    /// cached block data
    cache: CacheData,
    /// underlying block id
    block_id: usize,
    /// underlying block device
    block_device: Arc<dyn BlockDevice>,
    /// whether the block is dirty
    modified: bool,
}

impl BlockCache {
    fn empty(block_device: Arc<dyn BlockDevice>) -> Self {
        Self {
            cache: CacheData([0; BLOCK_SZ]),
            block_id: usize::MAX,
            block_device,
            modified: false,
        }
    }

    fn load(&mut self, block_id: usize, block_device: Arc<dyn BlockDevice>) {
        self.sync();
        self.block_id = block_id;
        self.block_device = block_device;
        self.block_device.read_block(block_id, &mut self.cache.0);
    }

    /// Get the address of an offset inside the cached block data
    fn addr_of_offset(&self, offset: usize) -> *const u8 {
        addr_of!(self.cache.0[offset])
    }

    fn addr_of_offset_mut(&mut self, offset: usize) -> *mut u8 {
        addr_of_mut!(self.cache.0[offset])
    }

    pub fn get_ref<T>(&self, offset: usize) -> &T
    where
        T: Sized,
    {
        let type_size = core::mem::size_of::<T>();
        assert!(offset + type_size <= BLOCK_SZ);
        let addr = self.addr_of_offset(offset) as *const T;
        unsafe { &*addr }
    }

    pub fn get_mut<T>(&mut self, offset: usize) -> &mut T
    where
        T: Sized,
    {
        let type_size = core::mem::size_of::<T>();
        assert!(offset + type_size <= BLOCK_SZ);
        self.modified = true;
        let addr = self.addr_of_offset_mut(offset) as *mut T;
        unsafe { &mut *addr }
    }

    pub fn read<T, V>(&self, offset: usize, f: impl FnOnce(&T) -> V) -> V {
        f(self.get_ref(offset))
    }

    pub fn modify<T, V>(&mut self, offset: usize, f: impl FnOnce(&mut T) -> V) -> V {
        f(self.get_mut(offset))
    }

    pub fn sync(&mut self) {
        if self.modified {
            self.modified = false;
            self.block_device
                .write_block(self.block_id, &self.cache.0);
        }
    }
}

impl Drop for BlockCache {
    fn drop(&mut self) {
        self.sync()
    }
}
/// Use a block cache of 16 blocks
const BLOCK_CACHE_SIZE: usize = 16;

struct BlockCacheManager {
    slots: [Arc<Mutex<BlockCache>>; BLOCK_CACHE_SIZE],
    keys: [Option<(usize, Arc<dyn BlockDevice>)>; BLOCK_CACHE_SIZE],
    next: usize,
}

impl BlockCacheManager {
    fn new(device: &Arc<dyn BlockDevice>) -> Self {
        Self {
            slots: core::array::from_fn(|_| Arc::new(Mutex::new(BlockCache::empty(device.clone())))),
            keys: core::array::from_fn(|_| None),
            next: 0,
        }
    }

    fn get_block_cache(
        &mut self,
        block_id: usize,
        block_device: Arc<dyn BlockDevice>,
    ) -> Arc<Mutex<BlockCache>> {
        for (index, key) in self.keys.iter().enumerate() {
            if key.as_ref().is_some_and(|(id, device)| *id == block_id && Arc::ptr_eq(device, &block_device))
            {
                return self.slots[index].clone();
            }
        }
        let slot = (0..BLOCK_CACHE_SIZE)
            .map(|offset| (self.next + offset) % BLOCK_CACHE_SIZE)
            .find(|&index| Arc::strong_count(&self.slots[index]) == 1)
            .expect("filesystem has pinned every cache slot");
        self.slots[slot].lock().load(block_id, block_device.clone());
        self.keys[slot] = Some((block_id, block_device));
        self.next = (slot + 1) % BLOCK_CACHE_SIZE;
        self.slots[slot].clone()
    }
}

lazy_static! {
    static ref BLOCK_CACHE_MANAGER: Mutex<Option<BlockCacheManager>> = Mutex::new(None);
}
/// Get the block cache corresponding to the given block id and block device
pub fn get_block_cache(
    block_id: usize,
    block_device: Arc<dyn BlockDevice>,
) -> Arc<Mutex<BlockCache>> {
    BLOCK_CACHE_MANAGER
        .lock()
        .get_or_insert_with(|| BlockCacheManager::new(&block_device))
        .get_block_cache(block_id, block_device)
}
/// Sync all block cache to block device
pub fn block_cache_sync_all() {
    let manager = BLOCK_CACHE_MANAGER.lock();
    if let Some(manager) = manager.as_ref() {
        for cache in &manager.slots {
            cache.lock().sync();
        }
    }
}
