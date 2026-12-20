//! KernelProject RV64 read-only inspection ABI, also included by user_lib.
pub const INSPECT: usize = 1007;
pub const FILE_SIZE: usize = 1008;
pub const TIME_US: usize = 1009;
pub const INFO: usize = 0;
pub const PS: usize = 1;
pub const SCHED: usize = 2;
pub const FREE: usize = 3;
pub const FILES: usize = 4;
pub const LIMIT: usize = 8192;
