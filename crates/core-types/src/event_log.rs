use std::collections::VecDeque;

const MIN_CAPACITY: usize = 256;

#[derive(Debug)]
pub struct EventLog<T> {
    events: VecDeque<T>,
    first: u64,
    frame_start: u64,
}

impl<T> Default for EventLog<T> {
    fn default() -> Self {
        Self {
            events: VecDeque::new(),
            first: 0,
            frame_start: 0,
        }
    }
}

impl<T> EventLog<T> {
    pub fn push(&mut self, event: T) {
        self.events.push_back(event);
    }

    pub fn end(&self) -> u64 {
        self.first + self.events.len() as u64
    }

    pub fn since(&self, cursor: u64) -> impl Iterator<Item = &T> {
        let cursor = if cursor > self.end() { 0 } else { cursor };
        let skip = cursor
            .saturating_sub(self.first)
            .min(self.events.len() as u64) as usize;
        self.events.iter().skip(skip)
    }

    pub fn next_after(&self, cursor: u64) -> Option<(&T, u64)> {
        let cursor = if cursor > self.end() { 0 } else { cursor };
        let at = cursor.max(self.first);
        let event = self.events.get((at - self.first) as usize)?;
        Some((event, at + 1))
    }

    pub fn begin_frame(&mut self) {
        while self.first < self.frame_start && self.events.pop_front().is_some() {
            self.first += 1;
        }
        self.frame_start = self.end();
        let floor = self.events.len().max(MIN_CAPACITY);
        if self.events.capacity() > floor * 4 {
            self.events.shrink_to(floor * 2);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn burst_releases_capacity_after_readers_catch_up() {
        let mut log = EventLog::default();
        for event in 0..100_000u32 {
            log.push(event);
        }
        let cursor = log.end();
        log.begin_frame();
        log.push(7);
        assert_eq!(log.since(cursor).copied().collect::<Vec<_>>(), vec![7]);
        log.begin_frame();
        log.begin_frame();
        assert!(log.is_empty());
        assert!(log.events.capacity() <= MIN_CAPACITY * 2);
        log.push(8);
        assert_eq!(log.since(cursor).copied().collect::<Vec<_>>(), vec![8]);
    }
}
