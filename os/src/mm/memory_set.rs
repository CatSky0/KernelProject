//! Implementation of [`MapArea`] and [`MemorySet`].

use super::{FrameTracker, frame_alloc};
use super::{PTEFlags, PageTable, PageTableEntry};
use super::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use super::VPNRange;
use easy_fs::Inode;
use crate::config::{MEMORY_END, MMIO, PAGE_SIZE, TRAMPOLINE, TRAP_CONTEXT, USER_STACK_SIZE};
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::asm;
use lazy_static::*;
use riscv::register::satp;

unsafe extern "C" {
    safe fn stext();
    safe fn etext();
    safe fn srodata();
    safe fn erodata();
    safe fn sdata();
    safe fn edata();
    safe fn sbss_with_stack();
    safe fn ebss();
    safe fn ekernel();
    safe fn strampoline();
}

lazy_static! {
    /// a memory set instance through lazy_static! managing kernel space
    pub static ref KERNEL_SPACE: Arc<UPSafeCell<MemorySet>> =
        Arc::new(unsafe { UPSafeCell::new(MemorySet::new_kernel()) });
}
///Get kernelspace root ppn
pub fn kernel_token() -> usize {
    KERNEL_SPACE.exclusive_access().token()
}
/// memory set structure, controls virtual-memory space
pub struct MemorySet {
    page_table: PageTable,
    areas: Vec<MapArea>,
}

impl MemorySet {
    ///Create an empty `MemorySet`
    fn try_new_bare() -> Option<Self> {
        Some(Self {
            page_table: PageTable::try_new()?,
            areas: Vec::new(),
        })
    }
    ///Get pagetable `root_ppn`
    pub fn token(&self) -> usize {
        self.page_table.token()
    }
    /// Assume that no conflicts.
    pub fn insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) -> Option<()> {
        self.try_push(MapArea::new(start_va, end_va, MapType::Framed, permission))
    }
    ///Remove `MapArea` that starts with `start_vpn`
    pub fn remove_area_with_start_vpn(&mut self, start_vpn: VirtPageNum) {
        if let Some((idx, area)) = self
            .areas
            .iter_mut()
            .enumerate()
            .find(|(_, area)| area.vpn_range.get_start() == start_vpn)
        {
            area.unmap(&mut self.page_table);
            self.areas.remove(idx);
        }
    }
    fn try_push(&mut self, mut area: MapArea) -> Option<()> {
        self.areas.try_reserve(1).ok()?;
        area.try_map(&mut self.page_table)?;
        self.areas.push(area);
        Some(())
    }

    fn push_kernel_area(&mut self, area: MapArea) {
        self.try_push(area).expect("map boot kernel area");
    }

    /// The shared trampoline has no owned data frame.
    fn map_trampoline(&mut self) -> Option<()> {
        self.page_table.try_map(
            VirtAddr::from(TRAMPOLINE).into(),
            PhysAddr::from(linker_symbol_addr!(strampoline)).into(),
            PTEFlags::R | PTEFlags::X,
        )
    }
    /// Without kernel stacks.
    pub fn new_kernel() -> Self {
        let mut memory_set = Self::try_new_bare().expect("allocate boot page table");
        memory_set.map_trampoline().expect("map boot trampoline");
        // map kernel sections
        println!(
            ".text [{:#x}, {:#x})",
            linker_symbol_addr!(stext),
            linker_symbol_addr!(etext)
        );
        println!(
            ".rodata [{:#x}, {:#x})",
            linker_symbol_addr!(srodata),
            linker_symbol_addr!(erodata)
        );
        println!(
            ".data [{:#x}, {:#x})",
            linker_symbol_addr!(sdata),
            linker_symbol_addr!(edata)
        );
        println!(
            ".bss [{:#x}, {:#x})",
            linker_symbol_addr!(sbss_with_stack),
            linker_symbol_addr!(ebss)
        );
        println!("mapping .text section");
        memory_set.push_kernel_area(
            MapArea::new(
                (linker_symbol_addr!(stext)).into(),
                (linker_symbol_addr!(etext)).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::X,
            ),
        );
        println!("mapping .rodata section");
        memory_set.push_kernel_area(
            MapArea::new(
                (linker_symbol_addr!(srodata)).into(),
                (linker_symbol_addr!(erodata)).into(),
                MapType::Identical,
                MapPermission::R,
            ),
        );
        println!("mapping .data section");
        memory_set.push_kernel_area(
            MapArea::new(
                (linker_symbol_addr!(sdata)).into(),
                (linker_symbol_addr!(edata)).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
        );
        println!("mapping .bss section");
        memory_set.push_kernel_area(
            MapArea::new(
                (linker_symbol_addr!(sbss_with_stack)).into(),
                (linker_symbol_addr!(ebss)).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
        );
        println!("mapping physical memory");
        memory_set.push_kernel_area(
            MapArea::new(
                (linker_symbol_addr!(ekernel)).into(),
                MEMORY_END.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
        );
        println!("mapping memory-mapped registers");
        for pair in MMIO {
            memory_set.push_kernel_area(
                MapArea::new(
                    (*pair).0.into(),
                    ((*pair).0 + (*pair).1).into(),
                    MapType::Identical,
                    MapPermission::R | MapPermission::W,
                ),
            );
        }
        memory_set
    }
    /// Build a private address space. The caller publishes it only after success.
    pub fn from_elf(inode: &Inode) -> Option<(Self, usize, usize)> {
        let plan = super::elf::Plan::read(inode.byte_size(), |offset, buf| {
            inode.read_at(offset, buf)
        })?;
        let mut space = Self::try_new_bare()?;
        space.map_trampoline()?;
        for segment in &plan.segments {
            let mut permissions = MapPermission::U;
            permissions.set(MapPermission::R, segment.flags & 4 != 0);
            permissions.set(MapPermission::W, segment.flags & 2 != 0);
            permissions.set(MapPermission::X, segment.flags & 1 != 0);
            space.insert_framed_area(segment.address.into(), segment.end.into(), permissions)?;
            let mut copied = 0;
            while copied < segment.file_size {
                let addr = VirtAddr::from(segment.address + copied);
                let offset = addr.page_offset();
                let count = (PAGE_SIZE - offset).min(segment.file_size - copied);
                let frame = space.translate(addr.floor())?.ppn().get_bytes_array();
                if inode.read_at(segment.file_offset + copied, &mut frame[offset..offset + count])
                    != count
                {
                    return None;
                }
                copied += count;
            }
        }
        let stack_bottom = plan.end + PAGE_SIZE;
        let stack_top = stack_bottom + USER_STACK_SIZE;
        space.insert_framed_area(
            stack_bottom.into(), stack_top.into(),
            MapPermission::R | MapPermission::W | MapPermission::U,
        )?;
        space.insert_framed_area(
            TRAP_CONTEXT.into(), TRAMPOLINE.into(), MapPermission::R | MapPermission::W,
        )?;
        Some((space, stack_top, plan.entry))
    }

    /// Clone a user space without exposing partially copied mappings.
    pub fn from_existed_user(user_space: &MemorySet) -> Option<MemorySet> {
        let mut memory_set = Self::try_new_bare()?;
        memory_set.map_trampoline()?;
        for area in &user_space.areas {
            memory_set.try_push(MapArea::from_another(area))?;
            for vpn in area.vpn_range {
                let src = user_space.translate(vpn)?.ppn().get_bytes_array();
                let dst = memory_set.translate(vpn)?.ppn().get_bytes_array();
                dst.copy_from_slice(src);
            }
        }
        Some(memory_set)
    }
    ///Refresh TLB with `sfence.vma`
    pub fn activate(&self) {
        let satp = self.page_table.token();
        unsafe {
            satp::write(satp::Satp::from_bits(satp));
            asm!("sfence.vma");
        }
    }
    ///Translate throuth pagetable
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.page_table.translate(vpn)
    }
}
/// map area structure, controls a contiguous piece of virtual memory
pub struct MapArea {
    vpn_range: VPNRange,
    data_frames: Vec<FrameTracker>,
    map_type: MapType,
    map_perm: MapPermission,
}

impl MapArea {
    pub fn new(
        start_va: VirtAddr,
        end_va: VirtAddr,
        map_type: MapType,
        map_perm: MapPermission,
    ) -> Self {
        let start_vpn: VirtPageNum = start_va.floor();
        let end_vpn: VirtPageNum = end_va.ceil();
        Self {
            vpn_range: VPNRange::new(start_vpn, end_vpn),
            data_frames: Vec::new(),
            map_type,
            map_perm,
        }
    }
    pub fn from_another(another: &MapArea) -> Self {
        Self {
            vpn_range: VPNRange::new(another.vpn_range.get_start(), another.vpn_range.get_end()),
            data_frames: Vec::new(),
            map_type: another.map_type,
            map_perm: another.map_perm,
        }
    }
    fn try_map(&mut self, page_table: &mut PageTable) -> Option<()> {
        let framed = self.map_type == MapType::Framed;
        if framed {
            let count = self.vpn_range.get_end().0 - self.vpn_range.get_start().0;
            self.data_frames.try_reserve_exact(count).ok()?;
        }
        let checkpoint = page_table.checkpoint();
        let flags = PTEFlags::from_bits(self.map_perm.bits).unwrap();
        for vpn in self.vpn_range {
            let mapped = if framed {
                frame_alloc().and_then(|frame| {
                    page_table.try_map(vpn, frame.ppn, flags)?;
                    self.data_frames.push(frame);
                    Some(())
                })
            } else {
                page_table.try_map(vpn, PhysPageNum(vpn.0), flags)
            };
            if mapped.is_none() {
                for mapped_vpn in self.vpn_range {
                    if mapped_vpn == vpn {
                        break;
                    }
                    page_table.unmap(mapped_vpn);
                }
                page_table.rollback_paths(checkpoint);
                return None;
            }
        }
        Some(())
    }

    fn unmap(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            page_table.unmap(vpn);
        }
        self.data_frames.clear();
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
/// map type for memory set: identical or framed
pub enum MapType {
    Identical,
    Framed,
}

bitflags! {
    /// map permission corresponding to that in pte: `R W X U`
    pub struct MapPermission: u8 {
        ///Readable
        const R = 1 << 1;
        ///Writable
        const W = 1 << 2;
        ///Excutable
        const X = 1 << 3;
        ///Accessible in U mode
        const U = 1 << 4;
    }
}

#[allow(unused)]
///Check PageTable running correctly
pub fn remap_test() {
    let mut kernel_space = KERNEL_SPACE.exclusive_access();
    let mid_text: VirtAddr = ((linker_symbol_addr!(stext) + linker_symbol_addr!(etext)) / 2).into();
    let mid_rodata: VirtAddr =
        ((linker_symbol_addr!(srodata) + linker_symbol_addr!(erodata)) / 2).into();
    let mid_data: VirtAddr = ((linker_symbol_addr!(sdata) + linker_symbol_addr!(edata)) / 2).into();
    assert!(
        !kernel_space
            .page_table
            .translate(mid_text.floor())
            .unwrap()
            .writable(),
    );
    assert!(
        !kernel_space
            .page_table
            .translate(mid_rodata.floor())
            .unwrap()
            .writable(),
    );
    assert!(
        !kernel_space
            .page_table
            .translate(mid_data.floor())
            .unwrap()
            .executable(),
    );
    println!("remap_test passed!");
}
