//! Exercise the real capture buffer with a deterministic accounting stand-in.
#![allow(dead_code)]
#[path = "../src/trace/buffer.rs"]
mod buffer;
#[path = "../src/trace/event.rs"]
mod event;

mod task {
    pub mod monitor {
        use std::cell::Cell;

        thread_local! { pub static RESTORES: Cell<usize> = const { Cell::new(0) }; }
        pub fn begin_overruns() -> [[usize; 3]; 3] {
            [[5, 17, 9]; 3]
        }
        pub fn finish_overruns(previous: [[usize; 3]; 3]) -> [[usize; 3]; 3] {
            assert_eq!(previous, [[5, 17, 9]; 3]);
            RESTORES.with(|count| count.set(count.get() + 1));
            [[2, 7, 4]; 3]
        }
    }
}

#[test]
fn restore_once_for_active_disabled_and_frozen_sessions() {
    use buffer::Buffer;
    use task::monitor::RESTORES;
    let mut buffer = Buffer::new();
    for (capacity, freeze) in [(64, false), (0, false), (64, true), (0, true)] {
        RESTORES.with(|count| count.set(0));
        assert!(buffer.begin(17, capacity, 1).is_some());
        assert!(!buffer.release_owner(18));
        assert!(buffer.capture.is_some());
        RESTORES.with(|count| assert_eq!(count.get(), 0));
        if freeze {
            let c = buffer.capture.as_mut().unwrap();
            c.end = Some(2);
            assert_eq!(c.restore_overruns(), Some([[2, 7, 4]; 3]));
        }
        assert!(buffer.release_owner(17));
        assert!(!buffer.release_owner(17));
        assert!(buffer.capture.is_none());
        RESTORES.with(|count| assert_eq!(count.get(), 1));
    }
}
