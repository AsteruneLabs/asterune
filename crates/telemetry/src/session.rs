use asterune_platform::time::Instant;
use std::collections::{BTreeMap, HashMap};

use crate::crash;
use crate::schema::{
    End, FRAME_STAGES, Frames, HITCH_MS, Histogram, Hitch, LogLine, OTHER_STAGES, Origin,
    STAGE_SAMPLE_EVERY, Scene, Session, Stage, StageTotal, Timing, round_up_pow2,
};

const WORST_HITCHES: usize = 16;
const HITCH_STAGES: usize = 6;
const LOG_LINES: usize = 60;
const LOG_KEYS: usize = 400;

pub struct Collector {
    pub started: Instant,
    day: u64,
    frames: Frames,
    milestones: BTreeMap<String, f64>,
    timings: BTreeMap<String, Timing>,
    scene: Scene,
    graphics: BTreeMap<String, String>,
    counters: BTreeMap<String, u64>,
    log: HashMap<(String, String, String), u64>,
}

impl Collector {
    pub fn new(started: Instant, day: u64) -> Self {
        Self {
            started,
            day,
            frames: Frames::default(),
            milestones: BTreeMap::new(),
            timings: BTreeMap::new(),
            scene: Scene::default(),
            graphics: BTreeMap::new(),
            counters: BTreeMap::new(),
            log: HashMap::new(),
        }
    }

    pub fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub fn frame(
        &mut self,
        work_ms: f32,
        gpu_ms: Option<f32>,
        activity: Option<&str>,
        stages: impl FnOnce() -> Vec<(&'static str, f32)>,
    ) {
        self.frames.count += 1;
        self.frames.work.add(work_ms);
        if let Some(gpu) = gpu_ms {
            self.frames
                .gpu
                .get_or_insert_with(Histogram::default)
                .add(gpu);
        }
        let hitch = work_ms >= HITCH_MS;
        let sampled = self.frames.count % STAGE_SAMPLE_EVERY == 1;
        if !hitch && !sampled {
            return;
        }
        let mut stages = stages();
        if sampled {
            for (name, ms) in &stages {
                let total = self.frames.stages.entry((*name).to_owned()).or_default();
                total.samples += 1;
                total.total_ms += f64::from(ms.max(0.0));
            }
        }
        if !hitch {
            return;
        }
        let at = (self.seconds() * 10.0).round() / 10.0;
        let activity = activity.map(str::to_owned);
        let hitches = &mut self.frames.hitches;
        hitches.over_50 += 1;
        hitches.over_100 += u64::from(work_ms >= 100.0);
        hitches.over_250 += u64::from(work_ms >= 250.0);
        hitches.over_1000 += u64::from(work_ms >= 1000.0);
        let full = hitches.worst.len() >= WORST_HITCHES;
        if full
            && hitches
                .worst
                .last()
                .is_some_and(|least| least.ms >= work_ms)
        {
            return;
        }
        stages.sort_by(|left, right| right.1.total_cmp(&left.1));
        let hitch = Hitch {
            at,
            ms: work_ms,
            stages: stages
                .into_iter()
                .filter(|(_, ms)| *ms >= 0.5)
                .take(HITCH_STAGES)
                .map(|(name, ms)| Stage {
                    name: name.to_owned(),
                    ms: (ms * 10.0).round() / 10.0,
                })
                .collect(),
            activity,
        };
        let at = hitches
            .worst
            .iter()
            .position(|worse| worse.ms < work_ms)
            .unwrap_or(hitches.worst.len());
        hitches.worst.insert(at, hitch);
        hitches.worst.truncate(WORST_HITCHES);
    }

    pub fn milestone(&mut self, name: &str) {
        if !self.milestones.contains_key(name) {
            let seconds = self.seconds();
            self.milestones.insert(name.to_owned(), seconds);
        }
    }

    pub fn timing(&mut self, name: &str, seconds: f64) {
        let timing = self.timings.entry(name.to_owned()).or_default();
        timing.count += 1;
        timing.total_seconds += seconds;
        timing.worst_seconds = timing.worst_seconds.max(seconds);
    }

    pub fn scene(&mut self, instances: u64, parts: u64, entities: u64) {
        self.scene.instances = self.scene.instances.max(round_up_pow2(instances));
        self.scene.parts = self.scene.parts.max(round_up_pow2(parts));
        self.scene.entities = self.scene.entities.max(round_up_pow2(entities));
    }

    pub fn graphics(&mut self, key: &str, value: String) {
        self.graphics.insert(key.to_owned(), value);
    }

    pub fn count(&mut self, key: &str, by: u64) {
        *self.counters.entry(key.to_owned()).or_default() += by;
    }

    pub fn tally(&mut self, key: &str, total: u64) {
        if total == 0 && !self.counters.contains_key(key) {
            return;
        }
        let counter = self.counters.entry(key.to_owned()).or_default();
        *counter = (*counter).max(total);
    }

    pub fn log(&mut self, level: &str, area: &str, source: Option<&str>, message: &str) {
        if area == "script" || area.starts_with("telemetry") {
            return;
        }
        let message = if self.log.len() < LOG_KEYS {
            crash::log_text(area, source, message)
        } else {
            "(other)".to_owned()
        };
        *self
            .log
            .entry((level.to_owned(), area.to_owned(), message))
            .or_default() += 1;
    }

    pub fn session(&self, origin: Origin, end: End) -> Session {
        let mut log: Vec<LogLine> = self
            .log
            .iter()
            .map(|((level, area, message), count)| LogLine {
                level: level.clone(),
                area: area.clone(),
                message: message.clone(),
                count: *count,
            })
            .collect();
        log.sort_by(|left, right| {
            right
                .count
                .cmp(&left.count)
                .then_with(|| left.level.cmp(&right.level))
                .then_with(|| left.message.cmp(&right.message))
        });
        log.truncate(LOG_LINES);
        Session {
            origin,
            day: self.day,
            seconds: (self.seconds() * 10.0).round() / 10.0,
            end,
            milestones: self.milestones.clone(),
            timings: self.timings.clone(),
            frames: Frames {
                stages: largest_stages(&self.frames.stages),
                ..self.frames.clone()
            },
            scene: self.scene.clone(),
            peak_memory_mb: asterune_log::peak_memory_bytes().map(|bytes| bytes >> 20),
            graphics: self.graphics.clone(),
            counters: self.counters.clone(),
            log,
        }
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.started, self.day);
    }
}

fn largest_stages(stages: &BTreeMap<String, StageTotal>) -> BTreeMap<String, StageTotal> {
    if stages.len() <= FRAME_STAGES {
        return stages.clone();
    }
    let mut largest: Vec<_> = stages.iter().collect();
    largest.sort_by(|left, right| right.1.total_ms.total_cmp(&left.1.total_ms));
    let rest = largest.split_off(FRAME_STAGES - 1);
    let mut kept: BTreeMap<_, _> = largest
        .into_iter()
        .map(|(name, total)| (name.clone(), total.clone()))
        .collect();
    let other = kept.entry(OTHER_STAGES.to_owned()).or_default();
    for (_, total) in rest {
        other.samples = other.samples.max(total.samples);
        other.total_ms += total.total_ms;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_log_sends_source_instead_of_text() {
        let mut collector = Collector::new(Instant::now(), 0);
        let source = "crates/engine/src/app/state/place_change.rs:239";
        collector.log(
            "error",
            "engine.app.state",
            Some(source),
            "Cannot enter Castle",
        );
        collector.log(
            "error",
            "engine.app.state",
            Some(source),
            "Cannot enter Keep",
        );
        collector.log("warn", "script", None, "hello");
        let log: Vec<_> = collector
            .log
            .iter()
            .map(|((_, area, message), count)| (area.as_str(), message.as_str(), *count))
            .collect();
        assert_eq!(log, [("engine.app.state", source, 2)]);
    }

    #[test]
    fn frame_stages_fit_server_and_keep_sum() {
        const SERVER_LIMIT: usize = 32;
        const NAMES: [&str; 40] = [
            "s00", "s01", "s02", "s03", "s04", "s05", "s06", "s07", "s08", "s09", "s10", "s11",
            "s12", "s13", "s14", "s15", "s16", "s17", "s18", "s19", "s20", "s21", "s22", "s23",
            "s24", "s25", "s26", "s27", "s28", "s29", "s30", "s31", "s32", "s33", "s34", "s35",
            "s36", "s37", "s38", "s39",
        ];
        let mut collector = Collector::new(Instant::now(), 0);
        for _ in 0..=STAGE_SAMPLE_EVERY {
            collector.frame(1.0, None, None, || {
                (0u8..)
                    .zip(NAMES)
                    .map(|(ms, name)| (name, f32::from(ms)))
                    .collect()
            });
        }
        let stages = largest_stages(&collector.frames.stages);
        assert_eq!(stages.len(), SERVER_LIMIT);
        assert_eq!(stages["s39"].total_ms, 78.0);
        assert_eq!(stages["other"].total_ms, 72.0);
        assert_eq!(stages["other"].samples, 2);
        assert!(!stages.contains_key("s08") && stages.contains_key("s09"));
    }
}
