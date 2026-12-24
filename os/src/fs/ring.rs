//! Bounded byte queue shared by the two pipe endpoints.
pub(super) const CAPACITY: usize = 256;

pub(super) struct Ring {
    data: [u8; CAPACITY],
    // 用 len 区分空和满，无需为区分首尾指针而留出一个空槽。
    head: usize,
    len: usize,
}

impl Ring {
    pub(super) const fn new() -> Self {
        Self { data: [0; CAPACITY], head: 0, len: 0 }
    }

    pub(super) fn len(&self) -> usize { self.len }

    pub(super) fn push(&mut self, source: &[u8]) -> usize {
        let n = source.len().min(CAPACITY - self.len);
        // 跨越数组末端时分两段复制，逻辑上的字节顺序仍保持 FIFO。
        let tail = (self.head + self.len) % CAPACITY;
        let end = n.min(CAPACITY - tail);
        self.data[tail..tail + end].copy_from_slice(&source[..end]);
        self.data[..n - end].copy_from_slice(&source[end..n]);
        self.len += n;
        n
    }

    pub(super) fn pop(&mut self, destination: &mut [u8]) -> usize {
        let n = destination.len().min(self.len);
        let end = n.min(CAPACITY - self.head);
        destination[..end].copy_from_slice(&self.data[self.head..self.head + end]);
        destination[end..n].copy_from_slice(&self.data[..n - end]);
        self.head = (self.head + n) % CAPACITY;
        self.len -= n;
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_wraps_in_fifo_order() {
        let mut r = Ring::new();
        let bytes = core::array::from_fn::<_, CAPACITY, _>(|i| i as u8);
        assert_eq!(r.push(&bytes), CAPACITY);
        assert_eq!(r.push(&[99]), 0);
        let mut short = [0; 199];
        assert_eq!(r.pop(&mut short), 199);
        assert_eq!(short, bytes[..199]);
        assert_eq!(r.push(&[223; 150]), 150);
        let mut rest = [0; CAPACITY];
        assert_eq!(r.pop(&mut rest), CAPACITY - 199 + 150);
        assert_eq!(&rest[..CAPACITY - 199], &bytes[199..]);
        assert!(rest[CAPACITY - 199..CAPACITY - 199 + 150].iter().all(|&v| v == 223));
        assert_eq!(r.pop(&mut rest), 0);
        assert_eq!(r.len(), 0);
    }
}
