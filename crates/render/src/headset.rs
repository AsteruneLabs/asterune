use std::sync::atomic::{AtomicBool, Ordering};

static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Set before creating the renderer, so settings such as anti-aliasing
/// resolve for a headset.
pub fn set_active(active: bool) {
    ACTIVE.store(active, Ordering::Relaxed);
}
