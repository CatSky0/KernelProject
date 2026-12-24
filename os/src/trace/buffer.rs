use super::event::Event;

#[cfg(feature = "trace-wide")]
type Slot = Event;

// 紧凑槽位省略连续事件序号，导出时由本轮首序号和槽位下标还原。
#[cfg(not(feature = "trace-wide"))]
#[derive(Clone, Copy)]
struct Slot {
    time: usize,
    pid: usize,
    task: usize,
    arg0: i64,
    arg1: usize,
    kind: super::event::Kind,
    level: u8,
}

#[cfg(not(feature = "trace-wide"))]
impl Slot {
    const EMPTY: Self = Self {
        time: 0, pid: 0, task: 0, arg0: 0, arg1: 0,
        kind: super::event::Kind::Create, level: 0,
    };

    fn pack(e: Event) -> Self {
        Self { time: e.time, pid: e.pid, task: e.task, kind: e.kind,
            arg0: e.arg0, arg1: e.arg1, level: e.level.try_into().expect("queue level") }
    }

    fn unpack(self, seq: usize) -> Event {
        Event { seq, time: self.time, pid: self.pid, task: self.task,
            kind: self.kind, arg0: self.arg0, arg1: self.arg1, level: self.level.into() }
    }
}

pub(super) const SLOT_BYTES: usize = core::mem::size_of::<Slot>();

// 事件空间在内核中固定预留，采集时无需按事件动态分配内存。
pub(super) const MAX_CAPACITY: usize = 32768;

pub(super) struct Capture {
    #[cfg(feature = "deadline-metrics")]
    pub(super) timer_start: [usize; 13],
    pub(super) sleep_events: bool,
    pub(super) pipe_events: bool,
    #[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
    previous: Option<[[usize; 3]; 3]>,
    pub(super) owner: usize,
    pub(super) session: usize,
    pub(super) start: usize,
    pub(super) end: Option<usize>,
    pub(super) capacity: usize,
    pub(super) first: usize,
    pub(super) stored: usize,
    pub(super) dropped: usize,
}

pub(super) struct Buffer {
    events: [Slot; MAX_CAPACITY],
    pub(super) capture: Option<Capture>,
    next_seq: usize,
    next_session: usize,
}

#[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
impl Capture {
    pub(super) fn restore_overruns(&mut self) -> Option<[[usize; 3]; 3]> {
        self.previous.take().map(crate::task::monitor::finish_overruns)
    }
}

impl Buffer {
    pub(super) const fn new() -> Self {
        Self {
            events: [Slot::EMPTY; MAX_CAPACITY],
            capture: None,
            next_seq: 1,
            next_session: 1,
        }
    }

    // 一次只保留一个会话，停止后仍需释放该会话才可重新开始。
    pub(super) fn begin(&mut self, owner: usize, capacity: usize, now: usize) -> Option<usize> {
        if self.capture.is_some() || capacity > MAX_CAPACITY {
            return None;
        }
        let session = self.next_session;
        self.next_session = session.checked_add(1)?;
        self.capture = Some(Capture {
            sleep_events: capacity > 8192,
            pipe_events: false,
            #[cfg(feature = "deadline-metrics")]
            timer_start: crate::timer::statistics(),
            #[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
            previous: Some(crate::task::monitor::begin_overruns()),
            owner,
            session,
            start: now,
            end: None,
            capacity,
            first: self.next_seq,
            stored: 0,
            dropped: 0,
        });
        Some(session)
    }

    pub(super) fn release_owner(&mut self, owner: usize) -> bool {
        let Some(_capture) = self.capture.as_mut().filter(|c| c.owner == owner) else {
            return false;
        };
        #[cfg(all(feature = "gateway-stats", feature = "mlfq-runtime"))]
        let _ = _capture.restore_overruns();
        self.capture = None;
        true
    }

    pub(super) fn record(&mut self, session: usize, mut event: Event) {
        let Some(capture) = self.capture.as_mut() else {
            return;
        };
        // 只接收当前仍在采集且容量非零的会话，停止后不再写入。
        if capture.session != session || capture.capacity == 0 || capture.end.is_some() {
            return;
        }
        capture.sleep_events |= matches!(
            event.kind, super::event::Kind::Sleep | super::event::Kind::SleepWake | super::event::Kind::SleepReturn
        );
        use super::event::Kind;
        capture.pipe_events |= matches!(event.kind, Kind::PipeCreate | Kind::PipeReadBlock
            | Kind::PipeWriteBlock | Kind::PipeWake | Kind::PipeClose | Kind::PipeIo | Kind::PipeFree);
        event.seq = self.next_seq;
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .expect("trace sequence exhausted");
        // 写满后保留已有记录，丢弃后续事件并用 dropped 累计丢弃数。
        if capture.stored < capture.capacity {
            #[cfg(feature = "trace-wide")]
            { self.events[capture.stored] = event; }
            #[cfg(not(feature = "trace-wide"))]
            { self.events[capture.stored] = Slot::pack(event); }
            capture.stored += 1;
        } else {
            capture.dropped += 1;
        }
    }

    // 只遍历本轮已写入的槽位，避免读到上一轮残留的事件。
    pub(super) fn events(&self, capture: &Capture) -> impl Iterator<Item = Event> + '_ {
        let _first = capture.first;
        let slots = self.events[..capture.stored].iter().copied();
        #[cfg(feature = "trace-wide")]
        let events = slots;
        #[cfg(not(feature = "trace-wide"))]
        let events = slots.enumerate().map(move |(i, slot)| slot.unpack(_first+i));
        events
    }
}
