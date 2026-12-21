#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate user_lib;

use alloc::vec;
use user_lib::{OpenFlags, close, open, read, write};

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    let expected = (0..8193)
        .map(|index| ((index * 31 + 7) % 251) as u8)
        .collect::<alloc::vec::Vec<_>>();
    let descriptor = open("persist_data\0", OpenFlags::RDONLY);
    if descriptor < 0 {
        let descriptor = open("persist_data\0", OpenFlags::CREATE | OpenFlags::WRONLY);
        assert!(descriptor >= 0);
        assert_eq!(
            write(descriptor as usize, &expected),
            expected.len() as isize
        );
        assert_eq!(close(descriptor as usize), 0);
        println!("[persist] WRITE OK");
    } else {
        let mut actual = vec![0; expected.len()];
        assert_eq!(
            read(descriptor as usize, &mut actual),
            expected.len() as isize
        );
        assert_eq!(actual, expected);
        assert_eq!(read(descriptor as usize, &mut actual[..1]), 0);
        assert_eq!(close(descriptor as usize), 0);
        println!("[persist] READ OK");
    }
    0
}
