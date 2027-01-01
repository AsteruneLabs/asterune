use crate::instance::{Census, InstanceComponent, StatsMetric};
use crate::session::StatsReportMessage;
use crate::world::World;

const BYTES_PER_MIB: f64 = 1024.0 * 1024.0;
const REPORT_INTERVAL: f64 = 10.0;
pub(crate) const MAX_REPORT_BYTES: usize = 64 * 1024;
const MAX_PENDING_REPORTS: usize = 256;
const REFRESH_INTERVAL: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StatsInputs {
    pub script_memory_bytes: usize,
    pub active_scripts: usize,
    pub pending_requests: usize,
    pub physics_ms: f32,
    pub script_ms: f32,
    pub total_ms: f32,
    pub delta_seconds: f32,
    pub parallel_groups: usize,
    pub parallel_items: usize,
}

#[derive(Debug)]
pub(crate) struct StatsState {
    inputs: StatsInputs,
    refreshed_at: Option<asterune_platform::time::Instant>,
    refreshed_with_frame: bool,
    census: Option<((u64, u64, u64), Census)>,
    reports: Vec<StatsReportMessage>,
    last_report: std::collections::HashMap<String, f64>,
    rng: u64,
}

impl Default for StatsState {
    fn default() -> Self {
        Self {
            inputs: StatsInputs::default(),
            refreshed_at: None,
            refreshed_with_frame: false,
            census: None,
            reports: Vec::new(),
            last_report: Default::default(),
            rng: 0x9e37_79b9_7f4a_7c15,
        }
    }
}

impl StatsState {
    fn roll(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn process_resident_bytes() -> Option<usize> {
    asterune_log::resident_memory_bytes().and_then(|bytes| usize::try_from(bytes).ok())
}

fn format_memory(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / BYTES_PER_MIB)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

impl World {
    pub fn set_script_memory(&mut self, bytes: usize) {
        self.stats.inputs.script_memory_bytes = bytes;
    }

    pub fn refresh_stats(&mut self, inputs: StatsInputs) {
        let now = asterune_platform::time::Instant::now();
        let has_frame = inputs.delta_seconds > 0.0;
        self.stats.inputs = inputs;
        // Figures taken before any frame never hold back the first frame's.
        if let Some(last) = self.stats.refreshed_at
            && now.duration_since(last) < REFRESH_INTERVAL
            && (self.stats.refreshed_with_frame || !has_frame)
        {
            return;
        }
        self.stats.refreshed_at = Some(now);
        self.stats.refreshed_with_frame = has_frame;
        let script_bytes = inputs.script_memory_bytes;
        let process_bytes = process_resident_bytes()
            .unwrap_or(script_bytes)
            .max(script_bytes);
        let active_animations = self.animations().active_tracks().count();
        let active_tweens = self.active_tween_count();
        let arena = self.instances();
        let counted_at = (
            arena.identity(),
            arena.topology_revision(),
            arena.tag_revision(),
        );
        let census = match self.stats.census.take() {
            Some((at, census)) if at == counted_at => census,
            _ => self.instances().census(),
        };
        let sleeping = self.sleeping_body_count();
        let count = |n: usize| (n as f64, n.to_string());
        let millis = |ms: f32| (f64::from(ms), format!("{ms:.2} ms"));
        for id in &census.stats_items {
            let Some(InstanceComponent::StatsItem(item)) =
                self.node_mut(*id).map(|node| &mut node.component)
            else {
                continue;
            };
            let (value, string_value) = match item.metric {
                StatsMetric::None => continue,
                StatsMetric::InstanceCount => count(census.instances),
                StatsMetric::PartCount => count(census.parts),
                StatsMetric::PlayerCount => count(census.players),
                StatsMetric::SleepingPartCount => count(sleeping),
                StatsMetric::LuaHeapBytes => (script_bytes as f64, format_memory(script_bytes)),
                StatsMetric::ProcessResidentBytes => {
                    (process_bytes as f64, format_memory(process_bytes))
                }
                StatsMetric::ActiveScriptCount => count(inputs.active_scripts),
                StatsMetric::ActiveAnimationCount => count(active_animations),
                StatsMetric::ActiveTweenCount => count(active_tweens),
                StatsMetric::PhysicsStepTimeMs => millis(inputs.physics_ms),
                StatsMetric::ScriptStepTimeMs => millis(inputs.script_ms),
                StatsMetric::StepTimeMs => millis(inputs.total_ms),
                StatsMetric::FramesPerSecond => {
                    let fps = if inputs.delta_seconds > 0.0 {
                        1.0 / f64::from(inputs.delta_seconds)
                    } else {
                        0.0
                    };
                    (fps, format!("{fps:.0}"))
                }
                StatsMetric::AwakePartCount => count(census.parts.saturating_sub(sleeping)),
                StatsMetric::ConstraintCount => count(census.constraints),
                StatsMetric::TaggedInstanceCount => count(census.tagged),
                StatsMetric::ParallelGroupCount => count(inputs.parallel_groups),
                StatsMetric::ParallelItemCount => count(inputs.parallel_items),
                StatsMetric::PendingRequestCount => count(inputs.pending_requests),
            };
            item.value = value;
            item.string_value = string_value;
        }
        self.stats.census = Some((counted_at, census));
    }

    pub fn memory_usage_mb(&self, total: bool) -> f64 {
        let script = self.stats.inputs.script_memory_bytes;
        let bytes = if total {
            process_resident_bytes().unwrap_or(script).max(script)
        } else {
            script
        };
        bytes as f64 / BYTES_PER_MIB
    }

    pub fn report_stats(
        &mut self,
        category: &str,
        data: serde_json::Value,
        percentage: i64,
    ) -> Result<bool, String> {
        let category = category.trim();
        if category.is_empty() || category.len() > 128 {
            return Err("category must contain 1 to 128 bytes".into());
        }
        if !(0..=100).contains(&percentage) {
            return Err("percentage must be between 0 and 100".into());
        }
        if percentage == 0 || self.stats.roll() * 100.0 >= percentage as f32 {
            return Ok(false);
        }
        let encoded = serde_json::to_vec(&data)
            .map_err(|error| format!("data cannot be encoded: {error}"))?;
        if encoded.len() > MAX_REPORT_BYTES {
            return Err("data exceeds 64 KiB".into());
        }
        let now = self.clock();
        if self
            .stats
            .last_report
            .get(category)
            .is_some_and(|previous| now - previous < REPORT_INTERVAL)
        {
            return Ok(false);
        }
        self.stats.last_report.insert(category.to_owned(), now);
        if self.stats.reports.len() == MAX_PENDING_REPORTS {
            self.stats.reports.remove(0);
        }
        self.stats.reports.push(StatsReportMessage {
            category: category.to_owned(),
            data,
        });
        Ok(true)
    }

    pub fn drain_stats_reports(&mut self) -> Vec<StatsReportMessage> {
        std::mem::take(&mut self.stats.reports)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_api::Object;

    #[test]
    fn stats_track_created_tagged_and_destroyed_parts() {
        let mut world = World::new();
        let counted = |world: &mut World| {
            world.stats.refreshed_at = None;
            world.refresh_stats(StatsInputs::default());
            [
                StatsMetric::InstanceCount,
                StatsMetric::PartCount,
                StatsMetric::TaggedInstanceCount,
            ]
            .map(|metric| {
                let items = world.instances().iter();
                let mut values = items.filter_map(|node| match &node.component {
                    InstanceComponent::StatsItem(item) if item.metric == metric => Some(item.value),
                    _ => None,
                });
                values.next().expect("the place has the item")
            })
        };
        let [instances, parts, tagged] = counted(&mut world);
        let made = [0; 3].map(|_| world.spawn(Object::block()));
        assert_eq!(
            counted(&mut world),
            [instances + 3.0, parts + 3.0, tagged],
            "three made"
        );
        world.instances_mut().add_tag(made[0], "Door").unwrap();
        assert_eq!(
            counted(&mut world),
            [instances + 3.0, parts + 3.0, tagged + 1.0],
            "one tagged"
        );
        world.instances_mut().destroy(made[0]).unwrap();
        assert_eq!(
            counted(&mut world),
            [instances + 2.0, parts + 2.0, tagged],
            "that one destroyed"
        );
    }
}
