use easy_fs::{BLOCK_SZ, BlockDevice, EasyFileSystem};
use std::sync::{Arc, Mutex};

static TEST_LOCK: Mutex<()> = Mutex::new(());

struct Disk(Mutex<Vec<[u8; BLOCK_SZ]>>);

impl BlockDevice for Disk {
    fn read_block(&self, id: usize, buf: &mut [u8]) {
        buf.copy_from_slice(&self.0.lock().unwrap()[id]);
    }

    fn write_block(&self, id: usize, buf: &[u8]) {
        self.0.lock().unwrap()[id].copy_from_slice(buf);
    }
}

fn disk(blocks: u32) -> Arc<Disk> {
    Arc::new(Disk(Mutex::new(vec![[0; BLOCK_SZ]; blocks as usize])))
}

#[test]
fn disk_full_rolls_back_and_space_is_reusable() {
    let _lock = TEST_LOCK.lock().unwrap();
    // Four usable data blocks, with the remainder of the bitmap outside the device.
    let device = disk(1031);
    let fs = EasyFileSystem::create(device.clone(), 1031, 1);
    let root = EasyFileSystem::root_inode(&fs);
    let fill = root.create("fill").unwrap();
    for n in 1..16 {
        root.create(&format!("file{n}")).unwrap();
    }
    let data = [42; BLOCK_SZ];
    assert_eq!(fill.write_at(0, &[42; 2 * BLOCK_SZ]), 2 * BLOCK_SZ);
    // Allocating the first new block succeeds. Allocating the second must roll it back.
    assert_eq!(fill.write_at(2 * BLOCK_SZ, &[91; 2 * BLOCK_SZ]), 0);
    assert_eq!(fill.byte_size(), 2 * BLOCK_SZ);
    assert_eq!(fill.write_at(2 * BLOCK_SZ, &data), BLOCK_SZ);
    assert!(root.create("needs_dir_block").is_none());
    assert!(root.find("needs_dir_block").is_none());
    let id = fs.lock().alloc_inode().unwrap();
    assert_eq!(id, 17);
    fs.lock().dealloc_inode(id);
    let mut contents = [0; 3 * BLOCK_SZ];
    assert_eq!(fill.read_at(0, &mut contents), contents.len());
    assert_eq!(contents, [42; 3 * BLOCK_SZ]);
    assert!(fill.clear());
    let file = root.create("needs_dir_block").unwrap();
    assert_eq!(file.write_at(0, &data), BLOCK_SZ);

    let reopened = EasyFileSystem::open(device);
    let file = EasyFileSystem::root_inode(&reopened).find("needs_dir_block").unwrap();
    let mut contents = [0; BLOCK_SZ];
    assert_eq!(file.read_at(0, &mut contents), BLOCK_SZ);
    assert_eq!(contents, data);
}

#[test]
fn inode_bitmap_full_can_be_reused_after_a_slot_is_released() {
    let _lock = TEST_LOCK.lock().unwrap();
    let fs = EasyFileSystem::create(disk(2048), 2048, 1);
    let root = EasyFileSystem::root_inode(&fs);
    let existing = root.create("existing").unwrap();
    let mut held = Vec::new();
    {
        let mut fs = fs.lock();
        while let Some(id) = fs.alloc_inode() {
            held.push(id);
        }
    }
    assert_eq!(held.len(), 4094);
    assert!(root.create("after").is_none());
    assert!(root.find("after").is_none());
    assert_eq!(existing.write_at(0, b"existing"), 8);
    fs.lock().dealloc_inode(held.pop().unwrap());
    let new = root.create("after").unwrap();
    assert_eq!(new.write_at(0, b"ok"), 2);
    assert!(root.create("full_again").is_none());
}
