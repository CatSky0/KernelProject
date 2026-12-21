//! Shared validation and load plan for static RV64 ELF executables.
use alloc::vec::Vec;

const PAGE_SIZE: usize = 4096;
const HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;

pub(super) struct Segment {
    pub address: usize,
    pub end: usize,
    pub file_offset: usize,
    pub file_size: usize,
    pub flags: u32,
}

pub(super) struct Plan {
    pub entry: usize,
    pub end: usize,
    pub segments: Vec<Segment>,
}

impl Plan {
    pub(super) fn read(length: usize, mut read_at: impl FnMut(usize, &mut [u8]) -> usize) -> Option<Self> {
        let mut header = [0; HEADER_SIZE];
        if length < HEADER_SIZE
            || read_at(0, &mut header) != HEADER_SIZE
            || &header[..7] != b"\x7fELF\x02\x01\x01"
            || half(&header, 16) != 2
            || half(&header, 18) != 243
            || half(&header, 54) as usize != PROGRAM_HEADER_SIZE
        {
            return None;
        }
        let entry = word(&header, 24)?;
        let headers = word(&header, 32)?;
        let count = half(&header, 56) as usize;
        if !(1..=32).contains(&count)
            || headers.checked_add(count * PROGRAM_HEADER_SIZE)? > length
        {
            return None;
        }
        let mut plan = Self { entry, end: PAGE_SIZE, segments: Vec::new() };
        plan.segments.try_reserve_exact(count).ok()?;
        let mut total_bytes = 0;
        let mut executable_entry = false;
        for index in 0..count {
            let mut ph = [0; PROGRAM_HEADER_SIZE];
            if read_at(headers + index * PROGRAM_HEADER_SIZE, &mut ph) != PROGRAM_HEADER_SIZE {
                return None;
            }
            if u32::from_le_bytes(ph[..4].try_into().unwrap()) != 1 {
                continue;
            }
            let flags = u32::from_le_bytes(ph[4..8].try_into().unwrap());
            let file_offset = word(&ph, 8)?;
            let address = word(&ph, 16)?;
            let file_size = word(&ph, 32)?;
            let size = word(&ph, 40)?;
            if file_size > size {
                return None;
            }
            if size == 0 {
                continue;
            }
            let end = address.checked_add(size)?;
            if address < plan.end
                || end > 0x1000_0000
                || (file_size != 0 && file_offset.checked_add(file_size)? > length)
                || flags & 7 == 0
                || (flags & 2 != 0 && flags & 4 == 0)
            {
                return None;
            }
            let mapped_end = end.next_multiple_of(PAGE_SIZE);
            total_bytes += mapped_end - (address & !(PAGE_SIZE - 1));
            if total_bytes > 16 * 1024 * 1024 {
                return None;
            }
            executable_entry |= flags & 1 != 0 && address <= entry && entry < address + file_size;
            plan.end = mapped_end;
            plan.segments.push(Segment { address, end, file_offset, file_size, flags });
        }
        (executable_entry && entry % 2 == 0).then_some(plan)
    }
}

fn half(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn word(bytes: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())).ok()
}
