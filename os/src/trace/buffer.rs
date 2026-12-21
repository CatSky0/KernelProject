use super::event::Event;

pub(super) const MAX_CAPACITY: usize = 32768;

pub(super) struct Capture {
    #[cfg(feature = "deadline-metrics")]
    pub(super) timer_start: [usize; 13],
    pub(super) sleep_events: bool,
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
    events: [Event; MAX_CAPACITY],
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
            events: [Event::EMPTY; MAX_CAPACITY],
            capture: None,
            next_seq: 1,
            next_session: 1,
        }
    }

    pub(super) fn begin(&mut self, owner: usize, capacity: usize, now: usize) -> Option<usize> {
        if self.capture.is_some() || capacity > MAX_CAPACITY {
            return None;
        }
        let session = self.next_session;
        self.next_session = session.checked_add(1)?;
        self.capture = Some(Capture {
            sleep_events: capacity > 8192,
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
        if capture.session != session || capture.capacity == 0 || capture.end.is_some() {
            return;
        }
        capture.sleep_events |= matches!(
            event.kind, super::event::Kind::Sleep | super::event::Kind::SleepWake | super::event::Kind::SleepReturn
        );
        event.seq = self.next_seq;
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .expect("trace sequence exhausted");
        if capture.stored < capture.capacity {
            self.events[capture.stored] = event;
            capture.stored += 1;
        } else {
            capture.dropped += 1;
        }
    }

    pub(super) fn events(&self, capture: &Capture) -> &[Event] {
        &self.events[..capture.stored]
    }
}
