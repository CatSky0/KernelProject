//! Single-hart anonymous byte stream with blocking file operations.
use super::File;
use super::ring::{CAPACITY, Ring};
use crate::inspect_abi::{PIPE_BROKEN, PIPE_WOULD_BLOCK};
use crate::mm::UserBuffer;
use crate::sync::UPSafeCell;
use crate::task::{TaskControlBlock, block_current_on_pipe, current_task, wake_pipe_waiter};
use alloc::collections::VecDeque;
use alloc::sync::{Arc, Weak};
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const LIMIT: usize = 32;
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static WAITS: AtomicUsize = AtomicUsize::new(0);
static WAKES: AtomicUsize = AtomicUsize::new(0);
// 等待队列保存弱引用，避免管道队列延长已退出任务的生命周期。
type Waiters = VecDeque<Weak<TaskControlBlock>>;

pub(crate) fn counts() -> (usize, usize, usize, usize) {
    (LIVE.load(Relaxed), WAITS.load(Relaxed), WAKES.load(Relaxed), LIMIT)
}

struct State {
    committed: bool,
    ring: Ring,
    read_open: bool,
    write_open: bool,
    readers: Waiters,
    writers: Waiters,
}

struct Channel {
    id: usize,
    state: UPSafeCell<State>,
    #[cfg(feature = "trace")]
    origin: Option<crate::trace::Identity>,
}

struct End {
    channel: Arc<Channel>,
    write: bool,
}

#[cfg(feature = "trace")]
fn identity() -> Option<crate::trace::Identity> {
    current_task().map(|t| t.trace.identity(t.getpid())).filter(|i| i.active())
}

impl Channel {
    #[cfg(feature = "trace")]
    fn trace(&self, kind: crate::trace::Kind, value: usize) {
        if let Some(task) = identity().or(self.origin) {
            task.record(crate::timer::get_time(), kind, self.id as i64, value);
        }
    }

    // 只唤醒仍在等待当前管道和读写方向的任务，匹配检查会过滤陈旧队列项。
    fn wake(&self, waiters: Waiters, write: bool) {
        for waiter in waiters {
            if let Some(task) = waiter.upgrade() {
                if wake_pipe_waiter(task, self.id, write) {
                    WAKES.fetch_add(1, Relaxed);
                }
            }
        }
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        if !self.state.exclusive_access().committed {
            return;
        }
        #[cfg(feature = "trace")]
        self.trace(crate::trace::Kind::PipeFree, 0);
        LIVE.fetch_sub(1, Relaxed);
    }
}

impl Drop for End {
    fn drop(&mut self) {
        let mut s = self.channel.state.exclusive_access();
        if !s.committed {
            return;
        }
        // 端点由 Arc 共享，最后一个引用释放后才关闭该方向并唤醒对端。
        let waiters = if self.write {
            s.write_open = false;
            core::mem::take(&mut s.readers)
        } else {
            s.read_open = false;
            core::mem::take(&mut s.writers)
        };
        drop(s);
        #[cfg(feature = "trace")]
        self.channel.trace(crate::trace::Kind::PipeClose, usize::from(self.write));
        self.channel.wake(waiters, !self.write);
    }
}

impl End {
    // 唤醒后重新检查缓冲区与端点状态，唤醒本身不保证仍有数据可读。
    fn input(&self, mut buf: UserBuffer, nonblocking: bool) -> isize {
        if self.write { return -1; }
        if buf.len() == 0 { return 0; }
        loop {
            let mut s = self.channel.state.exclusive_access();
            if s.ring.len() != 0 {
                let n = buf.buffers.iter_mut().map(|part| s.ring.pop(part)).sum::<usize>();
                let waiters = core::mem::take(&mut s.writers);
                drop(s);
                #[cfg(feature = "trace")]
                self.channel.trace(crate::trace::Kind::PipeIo, n * 2);
                self.channel.wake(waiters, true);
                return n as isize;
            }
            // 先读完已缓冲的数据，写端全部关闭且缓冲区为空时才返回 EOF。
            if !s.write_open { return 0; }
            if nonblocking { return PIPE_WOULD_BLOCK; }
            if s.readers.try_reserve(1).is_err() { return -1; }
            // 先登记读等待者再阻塞，单核内核在这段路径中不会切换到其他任务。
            s.readers.push_back(Arc::downgrade(&current_task().unwrap()));
            drop(s);
            // No task can run between queue publication and the switch.
            WAITS.fetch_add(1, Relaxed);
            block_current_on_pipe(self.channel.id, false);
        }
    }

    fn output(&self, buf: UserBuffer, nonblocking: bool) -> isize {
        if !self.write { return -1; }
        if buf.len() == 0 { return 0; }
        loop {
            let mut s = self.channel.state.exclusive_access();
            // 读端全部关闭后返回 PIPE_BROKEN，避免写者等待无人读取的管道。
            if !s.read_open { return PIPE_BROKEN; }
            // 有空间时允许部分写入，实际传输量受缓冲区剩余容量限制。
            if s.ring.len() < CAPACITY {
                let n = buf.buffers.iter().map(|part| s.ring.push(part)).sum::<usize>();
                let waiters = core::mem::take(&mut s.readers);
                drop(s);
                #[cfg(feature = "trace")]
                self.channel.trace(crate::trace::Kind::PipeIo, n * 2 + 1);
                self.channel.wake(waiters, false);
                return n as isize;
            }
            if nonblocking { return PIPE_WOULD_BLOCK; }
            // 满缓冲区使写者阻塞，读者取走数据后再唤醒写者，形成背压。
            if s.writers.try_reserve(1).is_err() { return -1; }
            s.writers.push_back(Arc::downgrade(&current_task().unwrap()));
            drop(s);
            WAITS.fetch_add(1, Relaxed);
            block_current_on_pipe(self.channel.id, true);
        }
    }
}

impl File for End {
    fn readable(&self) -> bool { !self.write }
    fn writable(&self) -> bool { self.write }
    fn read(&self, buf: UserBuffer) -> isize { self.input(buf, false) }
    fn write(&self, buf: UserBuffer) -> isize { self.output(buf, false) }
    fn try_read(&self, buf: UserBuffer) -> isize { self.input(buf, true) }
    fn try_write(&self, buf: UserBuffer) -> isize { self.output(buf, true) }
}

pub(crate) fn open() -> Option<(Arc<dyn File + Send + Sync>, Arc<dyn File + Send + Sync>)> {
    if LIVE.load(Relaxed) >= LIMIT { return None; }
    let id = NEXT_ID.try_update(Relaxed, Relaxed,
        |id| id.checked_add(1).filter(|n| *n <= isize::MAX as usize)).ok()?;
    let channel = Arc::try_new(Channel {
        id,
        #[cfg(feature = "trace")]
        origin: identity(),
        state: unsafe { UPSafeCell::new(State {
            committed: false, ring: Ring::new(), read_open: true, write_open: true,
            readers: Waiters::new(), writers: Waiters::new(),
        }) },
    }).ok()?;
    let read = Arc::try_new(End { channel: channel.clone(), write: false }).ok()?;
    let write = Arc::try_new(End { channel: channel.clone(), write: true }).ok()?;
    // 所有对象分配成功后才计入存活数，提前失败由 Arc 回收且不会减少 LIVE。
    channel.state.exclusive_access().committed = true;
    LIVE.fetch_add(1, Relaxed);
    #[cfg(feature = "trace")]
    channel.trace(crate::trace::Kind::PipeCreate, CAPACITY);
    Some((read, write))
}
