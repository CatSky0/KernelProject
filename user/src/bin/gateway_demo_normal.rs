#![no_std]
#![no_main]

#[unsafe(no_mangle)]
pub fn main() -> i32 {
    user_lib::ipc_gateway::run_demo(false)
}
