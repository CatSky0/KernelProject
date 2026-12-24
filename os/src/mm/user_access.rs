use super::{PTEFlags, PageTable, UserBuffer, VirtAddr};
use alloc::{string::String, vec::Vec};

const USER_LIMIT: usize = 1usize << 38;
const MAX_TRANSFER: usize = 1024 * 1024;

pub(crate) fn buffer(
    token: usize,
    pointer: *const u8,
    length: usize,
    writable: bool,
) -> Option<UserBuffer> {
    if length > MAX_TRANSFER {
        return None;
    }
    let start = pointer as usize;
    // 先检查地址加法是否溢出，再用结束地址判断整个区间是否位于用户空间。
    let end = start.checked_add(length)?;
    if length != 0 && (start == 0 || end > USER_LIMIT) {
        return None;
    }
    let table = PageTable::from_token(token);
    let mut slices = Vec::new();
    if length != 0 {
        slices.try_reserve_exact((start % 4096 + length).div_ceil(4096)).ok()?;
    }
    let mut cursor = start;
    // 连续的用户虚拟地址可能映射到不同物理页，逐页检查权限并生成页内切片。
    while cursor < end {
        let address = VirtAddr::from(cursor);
        let entry = table.translate(address.floor())?;
        if !entry.is_valid()
            || !entry.flags().contains(PTEFlags::U)
            || !entry.readable()
            || (writable && !entry.writable())
        {
            return None;
        }
        let offset = address.page_offset();
        let count = (4096 - offset).min(end - cursor);
        slices.push(&mut entry.ppn().get_bytes_array()[offset..offset + count]);
        cursor += count;
    }
    Some(UserBuffer::new(slices))
}

pub(crate) fn path(token: usize, pointer: *const u8) -> Option<String> {
    let start = pointer as usize;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(27).ok()?;
    let table = PageTable::from_token(token);
    for offset in 0..28 {
        let address = start.checked_add(offset)?;
        if address == 0 || address >= USER_LIMIT {
            return None;
        }
        let va = VirtAddr::from(address);
        let pte = table.translate(va.floor())?;
        if !pte.is_valid() || !pte.flags().contains(PTEFlags::U) || !pte.readable() {
            return None;
        }
        let byte = pte.ppn().get_bytes_array()[va.page_offset()];
        if byte == 0 {
            if bytes.is_empty() || bytes.contains(&b'/') {
                return None;
            }
            return String::from_utf8(bytes).ok();
        }
        if offset == 27 {
            break;
        }
        bytes.push(byte);
    }
    None
}
