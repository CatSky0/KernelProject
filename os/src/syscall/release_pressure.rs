//! Allocator pressure fixture for the QEMU release regression.
use crate::mm::{FrameTracker, frame_alloc, frame_counts};
use crate::sync::UPSafeCell;
use alloc::alloc::{alloc, dealloc};
use alloc::vec::Vec;
use core::alloc::Layout;

struct Pressure {
    frames: Vec<FrameTracker>,
    heap: [usize; 3],
}

static PRESSURE: UPSafeCell<Pressure> = unsafe {
    UPSafeCell::new(Pressure { frames: Vec::new(), heap: [0; 3] })
};

pub(super) fn control(operation: usize, value: usize) -> isize {
    let mut pressure = PRESSURE.exclusive_access();
    match operation {
        0 if pressure.frames.is_empty() && pressure.heap == [0; 3] => {
            let (_, _, free, _) = frame_counts();
            let count = free.saturating_sub(value);
            if pressure.frames.try_reserve_exact(count).is_err() {
                return -1;
            }
            for _ in 0..count {
                pressure.frames.push(frame_alloc().unwrap());
            }
            frame_counts().2 as isize
        }
        1 if pressure.frames.is_empty() && pressure.heap == [0; 3] => {
            // Link blocks through their own storage so tracking adds no heap use.
            let mut bytes = 0;
            for (index, size) in [4096, 256, 64].into_iter().enumerate() {
                let layout = Layout::from_size_align(size, size).unwrap();
                loop {
                    let pointer = unsafe { alloc(layout) }.cast::<usize>();
                    if pointer.is_null() {
                        break;
                    }
                    unsafe { pointer.write(pressure.heap[index]) };
                    pressure.heap[index] = pointer as usize;
                    bytes += size;
                }
            }
            for _ in 0..value {
                if release(&mut pressure.heap[2], 64) {
                    bytes -= 64;
                }
            }
            bytes as isize
        }
        2 => {
            pressure.frames = Vec::new();
            for (index, size) in [4096, 256, 64].into_iter().enumerate() {
                while release(&mut pressure.heap[index], size) {}
            }
            0
        }
        3 => frame_counts().2 as isize,
        4 => crate::fs::pipe::counts().0 as isize,
        _ => -1,
    }
}


fn release(head: &mut usize, size: usize) -> bool {
    if *head == 0 {
        return false;
    }
    let pointer = *head as *mut usize;
    unsafe {
        *head = pointer.read();
        dealloc(pointer.cast(), Layout::from_size_align(size, size).unwrap());
    }
    true
}
