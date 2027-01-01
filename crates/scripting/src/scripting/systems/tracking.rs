use std::cell::{Cell, RefCell};

use crate::instance::InstanceId;
use crate::instance::ecs::ComponentKey;

const WRITTEN_LIMIT: usize = 1 << 16;

#[derive(Clone, Debug, Default)]
pub(crate) struct Tracking {
    pub(crate) reads: Vec<ComponentKey>,
    pub(crate) writes: Vec<(ComponentKey, u64)>,
    pub(crate) written: Vec<(InstanceId, ComponentKey, u8)>,
    pub(crate) rows: u64,
}

thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static TRACK: RefCell<Tracking> = RefCell::new(Tracking::default());
}

pub(crate) struct Guard {
    outer: Option<Tracking>,
    was_active: bool,
    done: bool,
}

pub(crate) fn begin() -> Guard {
    let was_active = ACTIVE.with(|active| active.replace(true));
    let previous = TRACK.with(|track| std::mem::take(&mut *track.borrow_mut()));
    Guard {
        outer: was_active.then_some(previous),
        was_active,
        done: false,
    }
}

impl Guard {
    pub(crate) fn finish(mut self) -> Tracking {
        self.done = true;
        self.restore()
    }

    fn restore(&mut self) -> Tracking {
        let outer = self.outer.take().unwrap_or_default();
        ACTIVE.with(|active| active.set(self.was_active));
        TRACK.with(|track| std::mem::replace(&mut *track.borrow_mut(), outer))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.done {
            self.restore();
        }
    }
}

#[inline]
fn active() -> bool {
    ACTIVE.with(Cell::get)
}

#[inline]
pub(crate) fn note_read(key: ComponentKey) {
    if !active() {
        return;
    }
    TRACK.with(|track| {
        let mut track = track.borrow_mut();
        if !track.reads.contains(&key) {
            track.reads.push(key);
        }
    });
}

#[inline]
pub(crate) fn note_write(id: InstanceId, key: ComponentKey, field: u8) {
    if !active() {
        return;
    }
    TRACK.with(|track| {
        let mut track = track.borrow_mut();
        let bit = 1u64 << (field & 63);
        match track.writes.iter_mut().find(|(written, _)| *written == key) {
            Some((_, mask)) => *mask |= bit,
            None => track.writes.push((key, bit)),
        }
        if track.written.len() < WRITTEN_LIMIT {
            track.written.push((id, key, field));
        }
    });
}

#[inline]
pub(crate) fn note_rows(count: usize) {
    if !active() {
        return;
    }
    TRACK.with(|track| track.borrow_mut().rows += count as u64);
}
