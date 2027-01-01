use std::cell::{Cell, RefCell};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Phase {
    #[default]
    Serial,
    Parallel,
}

impl Phase {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Serial => "serial",
            Self::Parallel => "parallel",
        }
    }
}

const VIOLATION_BUDGET: usize = 16;

thread_local! {
    static PHASE: Cell<Phase> = const { Cell::new(Phase::Serial) };
    static WRITES: RefCell<Violations> = const {
        RefCell::new(Violations { seen: Vec::new(), dropped: 0 })
    };
    static REBUILDS: RefCell<Violations> = const {
        RefCell::new(Violations { seen: Vec::new(), dropped: 0 })
    };
    static ERRORS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

struct Violations {
    seen: Vec<String>,
    dropped: usize,
}

impl Violations {
    fn note(&mut self, what: &str) {
        if self.seen.iter().any(|seen| seen == what) {
            return;
        }
        if self.seen.len() >= VIOLATION_BUDGET {
            self.dropped += 1;
            return;
        }
        self.seen.push(what.to_owned());
    }

    fn drain(&mut self) -> (Vec<String>, usize) {
        let dropped = std::mem::take(&mut self.dropped);
        (std::mem::take(&mut self.seen), dropped)
    }
}

#[inline]
pub fn phase() -> Phase {
    PHASE.with(Cell::get)
}

#[inline]
pub fn in_parallel() -> bool {
    phase() == Phase::Parallel
}

pub struct PhaseGuard(Phase);

impl PhaseGuard {
    pub fn parallel() -> Self {
        let previous = PHASE.with(|cell| cell.replace(Phase::Parallel));
        Self(previous)
    }
}

impl Drop for PhaseGuard {
    fn drop(&mut self) {
        PHASE.with(|cell| cell.set(self.0));
    }
}

#[must_use]
pub fn allow_datamodel_write(what: &str) -> bool {
    if !in_parallel() {
        return true;
    }
    WRITES.with(|writes| writes.borrow_mut().note(what));
    false
}

pub fn note_datamodel_write(what: &str) {
    let _ = allow_datamodel_write(what);
}

pub fn drain_datamodel_writes() -> (Vec<String>, usize) {
    WRITES.with(|writes| writes.borrow_mut().drain())
}

pub fn note_cache_rebuild(what: &str) {
    if !in_parallel() {
        return;
    }
    REBUILDS.with(|rebuilds| rebuilds.borrow_mut().note(what));
}

pub fn drain_cache_rebuilds() -> (Vec<String>, usize) {
    REBUILDS.with(|rebuilds| rebuilds.borrow_mut().drain())
}

#[must_use]
pub fn defer_error_in_parallel(message: &str) -> bool {
    if !in_parallel() {
        return false;
    }
    ERRORS.with(|errors| errors.borrow_mut().push(message.to_owned()));
    true
}

pub fn drain_deferred_errors() -> Vec<String> {
    ERRORS.with(|errors| std::mem::take(&mut *errors.borrow_mut()))
}
