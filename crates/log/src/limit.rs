use asterune_platform::time::{Duration, Instant};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use tracing::Level;

use crate::record::Record;

pub(crate) const WINDOW: Duration = Duration::from_secs(10);

pub(crate) const BURST: u32 = 5;

pub(crate) const BUDGET: u32 = 2000;

const KEYS: usize = 4096;

struct Slot {
    opened: Instant,
    passed: u32,
    held: u32,
    sample: Option<Record>,
}

#[derive(Default)]
struct Budget {
    used: u32,
    held: u64,
}

pub(crate) struct Limiter {
    slots: HashMap<u64, Slot>,
    next_close: Instant,
    budget_opened: Instant,
    engine: Budget,
    scripts: Budget,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Write,
    Hold,
}

impl Limiter {
    pub fn new(now: Instant) -> Self {
        Self {
            slots: HashMap::new(),
            next_close: now + WINDOW,
            budget_opened: now,
            engine: Budget::default(),
            scripts: Budget::default(),
        }
    }

    pub fn admit(
        &mut self,
        record: &Record,
        site: &str,
        now: Instant,
        out: &mut Vec<Record>,
    ) -> Verdict {
        self.expire(now, out);
        let key = key(site, &record.message, record.is_script());
        if let Some(slot) = self.slots.get_mut(&key)
            && slot.passed >= BURST
        {
            slot.held += 1;
            if slot.sample.is_none() {
                slot.sample = Some(record.clone());
            }
            return Verdict::Hold;
        }
        let budget = if record.is_script() {
            &mut self.scripts
        } else {
            &mut self.engine
        };
        if budget.used >= BUDGET {
            budget.held += 1;
            return Verdict::Hold;
        }
        budget.used += 1;
        let slot = self.slots.entry(key).or_insert_with(|| Slot {
            opened: now,
            passed: 0,
            held: 0,
            sample: None,
        });
        slot.passed += 1;
        Verdict::Write
    }

    pub fn expire(&mut self, now: Instant, out: &mut Vec<Record>) {
        if now.duration_since(self.budget_opened) >= WINDOW {
            for (budget, whose) in [(&mut self.engine, ""), (&mut self.scripts, "script ")] {
                let held = std::mem::take(budget).held;
                if held > 0 {
                    out.push(Record::new(
                        Level::WARN,
                        "asterune_log",
                        format!(
                            "Log rate limit reached: {held} {whose}lines dropped in the last {} s",
                            WINDOW.as_secs()
                        ),
                    ));
                }
            }
            self.budget_opened = now;
        }
        if now < self.next_close {
            return;
        }
        let crowded = self.slots.len() > KEYS;
        self.slots.retain(|_, slot| {
            let closed = now.duration_since(slot.opened) >= WINDOW;
            if !closed {
                return true;
            }
            if let Some(sample) = slot.sample.take()
                && slot.held > 0
            {
                out.push(summary(sample, slot.held, now.duration_since(slot.opened)));
            }
            slot.opened = now;
            slot.passed = 0;
            slot.held = 0;
            !crowded
        });
        let first = self.slots.values().map(|slot| slot.opened).min();
        self.next_close = first.unwrap_or(now) + WINDOW;
    }

    pub fn drain(&mut self, now: Instant, out: &mut Vec<Record>) {
        for slot in self.slots.values_mut() {
            if let Some(sample) = slot.sample.take()
                && slot.held > 0
            {
                out.push(summary(sample, slot.held, now.duration_since(slot.opened)));
            }
            slot.held = 0;
        }
    }
}

fn summary(mut sample: Record, held: u32, over: Duration) -> Record {
    let seconds = over.as_secs().max(1);
    let times = if held == 1 { "time" } else { "times" };
    sample.message = format!(
        "{} (repeated {held} more {times} in {seconds} s)",
        sample.message
    );
    sample.time = asterune_platform::time::SystemTime::now();
    sample
}

fn key(site: &str, message: &str, digits: bool) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    site.hash(&mut hasher);
    for byte in message.bytes() {
        if digits || !byte.is_ascii_digit() {
            byte.hash(&mut hasher);
        }
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(message: &str) -> Record {
        Record::new(Level::WARN, "asterune_engine::render", message)
    }

    #[test]
    fn burst_limit_summarizes_repeats() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        let mut written = 0;
        for frame in 0..100 {
            let record = line(&format!("Image 'a.png' failed to load (attempt {frame})"));
            if limiter.admit(&record, "gui_images.rs:40", start, &mut out) == Verdict::Write {
                written += 1;
            }
        }
        assert_eq!(written, BURST);
        assert!(out.is_empty());
        limiter.expire(start + WINDOW, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out[0].message,
            "Image 'a.png' failed to load (attempt 5) (repeated 95 more times in 10 s)"
        );
        out.clear();
        let record = line("Image 'a.png' failed to load (attempt 100)");
        assert_eq!(
            limiter.admit(&record, "gui_images.rs:40", start + WINDOW, &mut out),
            Verdict::Write
        );
    }

    #[test]
    fn script_lines_differing_in_numbers_are_not_deduplicated() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        let mut admit = |message: &str| {
            let record = Record::new(Level::INFO, crate::SCRIPT, message);
            limiter.admit(&record, "script", start, &mut out) == Verdict::Write
        };
        assert!((0..100).all(|frame| admit(&format!("frame {frame}: E pressed"))));
        let same = (0..100).filter(|_| admit("tick 1")).count();
        assert_eq!(same as u32, BURST);
    }

    #[test]
    fn script_flood_preserves_engine_log_budget() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        let mut written = 0;
        for frame in 0..(BUDGET + 500) {
            let record = Record::new(Level::INFO, crate::SCRIPT, format!("at {frame}"));
            if limiter.admit(&record, "script", start, &mut out) == Verdict::Write {
                written += 1;
            }
        }
        assert_eq!(written, BUDGET);
        assert_eq!(
            limiter.admit(&line("Device lost"), "gfx.rs:1", start, &mut out),
            Verdict::Write
        );
        limiter.expire(start + WINDOW, &mut out);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].message.contains("500 script lines dropped"));
    }

    #[test]
    fn dropped_lines_preserve_slot_count() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        for frame in 0..(BUDGET * 5) {
            let record = Record::new(Level::INFO, crate::SCRIPT, format!("at {frame}"));
            limiter.admit(&record, "script", start, &mut out);
        }
        assert_eq!(limiter.slots.len(), BUDGET as usize);
    }

    #[test]
    fn rate_windows_expire_independently() {
        let start = Instant::now();
        let later = start + WINDOW / 2;
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        for (message, at) in [("early", start), ("late", later)] {
            for _ in 0..(BURST + 2) {
                limiter.admit(&line(message), "x.rs:1", at, &mut out);
            }
        }
        let mut closed_by = |now: Instant| {
            let mut out = Vec::new();
            limiter.expire(now, &mut out);
            out.into_iter()
                .map(|record| record.message)
                .collect::<Vec<_>>()
        };
        let just = Duration::from_millis(1);
        assert_eq!(closed_by(start + WINDOW - just), [""; 0]);
        assert_eq!(
            closed_by(start + WINDOW),
            ["early (repeated 2 more times in 10 s)"]
        );
        assert_eq!(closed_by(later + WINDOW - just), [""; 0]);
        assert_eq!(
            closed_by(later + WINDOW),
            ["late (repeated 2 more times in 10 s)"]
        );
    }

    #[test]
    fn different_lines_and_sites_are_separate() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        for _ in 0..BURST {
            limiter.admit(&line("a"), "x.rs:1", start, &mut out);
        }
        assert_eq!(
            limiter.admit(&line("a"), "x.rs:1", start, &mut out),
            Verdict::Hold
        );
        assert_eq!(
            limiter.admit(&line("b"), "x.rs:1", start, &mut out),
            Verdict::Write
        );
        assert_eq!(
            limiter.admit(&line("a"), "y.rs:1", start, &mut out),
            Verdict::Write
        );
    }

    #[test]
    fn budget_caps_flood_of_distinct_lines() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        let mut written = 0u32;
        for index in 0..(BUDGET + 500) {
            let message: String = format!("{index:x}")
                .chars()
                .map(|c| (b'g' + c.to_digit(16).unwrap() as u8) as char)
                .collect();
            if limiter.admit(&line(&message), "x.rs:1", start, &mut out) == Verdict::Write {
                written += 1;
            }
        }
        assert_eq!(written, BUDGET);
        limiter.expire(start + WINDOW, &mut out);
        assert!(
            out.iter()
                .any(|record| record.message.contains("500 lines dropped")),
            "{out:?}"
        );
    }

    #[test]
    fn drain_reports_pending_lines() {
        let start = Instant::now();
        let mut limiter = Limiter::new(start);
        let mut out = Vec::new();
        for _ in 0..(BURST + 1) {
            limiter.admit(&line("same"), "x.rs:1", start, &mut out);
        }
        limiter.drain(start + Duration::from_secs(3), &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].message, "same (repeated 1 more time in 3 s)");
    }
}
