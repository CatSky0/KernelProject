//! The main module and entrypoint
//!
//! Various facilities of the kernels are implemented as submodules. The most
//! important ones are:
//!
//! - [`trap`]: Handles all cases of switching from userspace to the kernel
//! - [`task`]: Task management
//! - [`scheduler`]: Ready-queue policy
//! - [`syscall`]: System call handling and implementation
//! - [`mm`]: Address map using SV39
//! - [`sync`]: Wrap a static data structure inside it so that we are able to access it without any `unsafe`.
//! - [`fs`]: Separate user from file system with some structures
//!
//! The operating system also starts in this module. Kernel code starts
//! executing from `entry.asm`, after which [`rust_main()`] is called to
//! initialize various pieces of functionality. (See its source code for
//! details.)
//!
//! We then call [`task::run_tasks()`] and for the first time go to
//! userspace.

#![feature(allocator_ext)]
#![deny(missing_docs)]
#![deny(warnings)]
#![allow(unused_imports)]
#![no_std]
#![no_main]

macro_rules! linker_symbol_addr {
    ($symbol:path) => {
        ($symbol as *const ()).addr()
    };
}

extern crate alloc;

#[macro_use]
extern crate bitflags;

use log::*;

#[path = "boards/qemu.rs"]
mod board;

#[macro_use]
mod console;
#[cfg(feature = "benchmark")]
mod benchmark;
mod config;
mod device_tree;
mod drivers;
pub mod fs;
mod inspect_abi;
pub mod lang_items;
mod logging;
pub mod mm;
pub mod sbi;
mod scheduler;
pub mod sync;
pub mod syscall;
pub mod task;
pub mod timer;
#[cfg(feature = "trace")]
mod trace;
pub mod trap;

use core::arch::global_asm;

global_asm!(include_str!("entry.asm"));
/// clear BSS segment
fn clear_bss() {
    unsafe extern "C" {
        safe fn sbss();
        safe fn ebss();
    }
    unsafe {
        core::slice::from_raw_parts_mut(
            linker_symbol_addr!(sbss) as *mut u8,
            linker_symbol_addr!(ebss) - linker_symbol_addr!(sbss),
        )
        .fill(0);
    }
}

/// the rust entry-point of os
#[unsafe(no_mangle)]
pub fn rust_main(_hart_id: usize, dtb_pa: usize) -> ! {
    clear_bss();
    logging::init();
    // 先从设备树读取时钟频率，后续时间片和休眠时长都要换算成硬件计数。
    device_tree::init(dtb_pa);
    info!("[kernel] Hello, world!");
    mm::init();
    mm::remap_test();
    trap::init();
    trap::enable_timer_interrupt();
    timer::set_next_trigger();
    println!("[kernel] scheduler: {}", task::SCHEDULER_NAME);
    println!(
        "[kernel] KernelProject v{}  /  RV64  /  Sv39  /  easy-fs",
        env!("CARGO_PKG_VERSION")
    );
    // 将 initproc 放入就绪队列，首次进入用户态也走正常的调度路径。
    task::add_initproc();
    task::run_tasks();
    panic!("Unreachable in rust_main!");
}
