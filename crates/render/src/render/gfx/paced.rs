use std::cell::Cell;

thread_local! {
    static FRAME: Cell<(f32, bool)> = const { Cell::new((0.0, false)) };
}

pub(crate) fn begin_frame(seconds: f32) {
    FRAME.set((seconds, false));
}

pub(crate) fn wait(interval: f32, late: f32) -> bool {
    let (seconds, taken) = FRAME.get();
    let spare = seconds > 0.0 && seconds * 2.0 <= interval && late < interval * 0.5;
    if taken && spare {
        return true;
    }
    FRAME.set((seconds, true));
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_job_waits_only_with_frame_budget() {
        let interval = 1.0 / 60.0;
        begin_frame(1.0 / 200.0);
        assert!(!wait(interval, 0.0));
        assert!(wait(interval, 0.0));
        assert!(!wait(interval, interval * 0.6), "late by half its interval");
        begin_frame(1.0 / 200.0);
        assert!(!wait(interval, 0.0), "a new frame's slot is free");
        begin_frame(1.0 / 60.0);
        assert!(!wait(interval, 0.0));
        assert!(!wait(interval, 0.0), "no spare frame at 60 FPS");
    }
}
