use std::cell::Cell;

thread_local! {
    static REQUESTS: Cell<u64> = const { Cell::new(0) };
    static PASSES: Cell<u64> = const { Cell::new(0) };
    static RECTS: Cell<u64> = const { Cell::new(0) };
    static NANOS: Cell<u64> = const { Cell::new(0) };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GuiLayoutStats {
    pub requests: u64,
    pub passes: u64,
    pub rects: u64,
}

impl GuiLayoutStats {
    pub fn take() -> Self {
        Self {
            requests: REQUESTS.replace(0),
            passes: PASSES.replace(0),
            rects: RECTS.replace(0),
        }
    }

    pub fn peek() -> Self {
        Self {
            requests: REQUESTS.get(),
            passes: PASSES.get(),
            rects: RECTS.get(),
        }
    }

    pub fn since(self, earlier: Self) -> Self {
        Self {
            requests: self.requests.saturating_sub(earlier.requests),
            passes: self.passes.saturating_sub(earlier.passes),
            rects: self.rects.saturating_sub(earlier.rects),
        }
    }
}

pub(crate) fn note_request() {
    REQUESTS.set(REQUESTS.get() + 1);
}

pub(crate) fn note_pass(rects: usize) {
    PASSES.set(PASSES.get() + 1);
    RECTS.set(RECTS.get() + rects as u64);
}

pub(crate) fn note_time(spent: asterune_platform::time::Duration) {
    NANOS.set(NANOS.get() + spent.as_nanos() as u64);
}

pub fn layout_nanos() -> u64 {
    NANOS.get()
}
