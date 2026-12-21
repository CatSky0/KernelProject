#![no_std]
#![no_main]
#[unsafe(no_mangle)]
pub fn main() -> i32 {
    assert_eq!(user_lib::write(4, b"exec"), 4);
    0
}
