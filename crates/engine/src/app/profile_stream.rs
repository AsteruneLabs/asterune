use asterune_platform::time::{Duration, Instant};

use asterune_game_core::profiler::{
    self, CounterSpec, FrameRecord, Header, ProfileStream, TrackSpec,
};
use asterune_game_core::schedule::{Role, SystemTimings};

use super::performance::{FrameCounters, FrameStages, Stage};
use crate::network::NetworkStats;
use crate::render::GpuPassTimings;
use crate::render::schedule::FRAME;

const GROUPS: &[(&str, &str, &str, &[(Stage, &str, &str)])] = &[
    ("ragdoll", "Ragdolls", "physics", &[]),
    (
        "scene",
        "Scene sync",
        "rendering",
        &[
            (Stage::SyncParts, "Objects", "rendering"),
            (Stage::StaticBundle, "Static batches", "rendering"),
            (Stage::CustomMeshes, "Custom meshes", "rendering"),
            (Stage::GeometryMeshes, "Geometry meshes", "rendering"),
            (
                Stage::SurfaceAppearances,
                "Surface appearances",
                "rendering",
            ),
            (Stage::Decals, "Decals", "rendering"),
            (Stage::Particles, "Particles", "rendering"),
            (Stage::AvatarTransforms, "Avatars", "animation"),
        ],
    ),
    (
        "interface",
        "Interface",
        "ui",
        &[
            (Stage::CoreUi, "Core UI", "ui"),
            (Stage::GuiPointer, "Pointer", "ui"),
        ],
    ),
    (
        "prepare",
        "Render prep",
        "rendering",
        &[
            (Stage::Colliders, "Colliders", "physics"),
            (Stage::Camera, "Camera", "rendering"),
            (Stage::Sky, "Sky", "rendering"),
            (Stage::Submerged, "Water", "rendering"),
            (Stage::Audio, "Audio", "audio"),
            (Stage::LightCollect, "Light collect", "rendering"),
            (Stage::Occluders, "Occluders", "rendering"),
            (Stage::LightGrid, "Light grid", "rendering"),
            (Stage::Uniforms, "Uniforms", "rendering"),
            (Stage::PostSettings, "Post settings", "rendering"),
            (Stage::DebugStats, "Debug stats", "engine"),
            (Stage::GuiBuild, "GUI build", "ui"),
        ],
    ),
    (
        "render",
        "Render",
        "rendering",
        &[
            (Stage::RenderCull, "Cull", "rendering"),
            (Stage::RenderAcquire, "Present wait", "wait"),
            (Stage::RenderLocalShadows, "Local shadows", "rendering"),
            (Stage::RenderSunShadows, "Sun shadows", "rendering"),
            (Stage::RenderOpaque, "Opaque", "rendering"),
            (Stage::RenderTransparent, "Transparent", "rendering"),
            (Stage::RenderGlow, "Glow", "rendering"),
            (Stage::RenderPost, "Post", "rendering"),
            (Stage::RenderGui, "GUI", "ui"),
            (Stage::RenderSubmitQueue, "Queue submit", "rendering"),
        ],
    ),
];

fn group_total(id: &str) -> Option<Stage> {
    match id {
        "ragdoll" => Some(Stage::Ragdoll),
        "render" => Some(Stage::RenderSubmit),
        _ => None,
    }
}

const COUNTERS: &[(&str, &str, &str, &str)] = &[
    ("objects", "Objects", "count", "Scene"),
    ("instances", "Instances", "count", "Scene"),
    ("draws", "Draw calls", "count", "Rendering"),
    ("batches", "Static batches", "count", "Rendering"),
    (
        "staticDrawn",
        "Static instances drawn",
        "count",
        "Rendering",
    ),
    ("dynamicMeshes", "Dynamic meshes", "count", "Rendering"),
    ("particles", "Particles", "count", "Rendering"),
    ("decals", "Decals", "count", "Rendering"),
    ("renderScale", "Render scale", "percent", "Rendering"),
    ("lights", "Local lights", "count", "Lighting"),
    ("lightsDrawn", "Lights drawn", "count", "Lighting"),
    ("shadowedLights", "Shadowed lights", "count", "Lighting"),
    ("guiElements", "GUI elements", "count", "Interface"),
    ("guiRects", "GUI rects laid out", "count", "Interface"),
    ("astraHeap", "Astra heap", "bytes", "Memory"),
    ("resident", "Process memory", "bytes", "Memory"),
    ("received", "Received", "bytes/s", "Network"),
    ("sent", "Sent", "bytes/s", "Network"),
    ("rtt", "Round trip", "ms", "Network"),
    ("loss", "Packet loss", "percent", "Network"),
];

const RESIDENT_EVERY: Duration = Duration::from_millis(250);
const RATE_WINDOW: Duration = Duration::from_millis(500);

pub(super) struct FrameInput<'a> {
    pub(super) role: Role,
    pub(super) frame: u64,
    pub(super) interval_ms: f64,
    pub(super) cpu_ms: f64,
    pub(super) stages: &'a FrameStages,
    pub(super) systems: &'a SystemTimings,
    pub(super) gpu: Option<GpuPassTimings>,
    pub(super) counters: &'a FrameCounters,
    pub(super) draws: usize,
    pub(super) astra_heap: Option<usize>,
    pub(super) network: NetworkStats,
}

#[derive(Default)]
pub(super) struct ClientProfile {
    stream: Option<(Role, ProfileStream)>,
    resident: Option<(Instant, u64)>,
    rate: Option<(Instant, u64, u64)>,
    rates: (f64, f64),
}

fn header(role: Role) -> Header {
    let mut tracks = profiler::schedule::tracks(role);
    for (id, label, category, children) in GROUPS {
        tracks.push(TrackSpec::new(*id, *label, category));
        for (stage, label, category) in *children {
            tracks.push(
                TrackSpec::new(format!("{id}.{}", *stage as usize), *label, category).under(*id),
            );
        }
    }
    Header {
        role: match role {
            Role::Client => "Client",
            Role::Server => "Server",
            Role::Solo => "Solo",
        }
        .to_owned(),
        tracks,
        gpu: FRAME.iter().map(|spec| spec.label.to_owned()).collect(),
        counters: COUNTERS
            .iter()
            .map(|(id, label, unit, group)| CounterSpec::new(*id, *label, unit, group))
            .collect(),
        tick_hz: None,
    }
}

impl ClientProfile {
    pub(super) fn active(&self) -> bool {
        profiler::streaming() && crate::log_pipe().is_some()
    }

    pub(super) fn begin_frame(&self, at: Instant) {
        if let Some((_, stream)) = &self.stream {
            stream.begin_frame(at);
        } else if profiler::streaming() {
            profiler::sampler::begin_frame(at);
        }
    }

    pub(super) fn record(&mut self, input: FrameInput<'_>) {
        if !self.active() {
            return;
        }
        let now = Instant::now();
        if self
            .stream
            .as_ref()
            .is_none_or(|(role, _)| *role != input.role)
        {
            self.stream = Some((input.role, ProfileStream::new(header(input.role))));
        }
        let resident = match self.resident {
            Some((at, bytes)) if now.duration_since(at) < RESIDENT_EVERY => bytes,
            _ => {
                let bytes = profiler::resident_bytes().unwrap_or_default();
                self.resident = Some((now, bytes));
                bytes
            }
        };
        let network = input.network;
        match self.rate {
            Some((at, received, sent)) if now.duration_since(at) >= RATE_WINDOW => {
                let seconds = now.duration_since(at).as_secs_f64();
                self.rates = (
                    network.bytes_received.saturating_sub(received) as f64 / seconds,
                    network.bytes_sent.saturating_sub(sent) as f64 / seconds,
                );
                self.rate = Some((now, network.bytes_received, network.bytes_sent));
            }
            Some(_) => {}
            None => self.rate = Some((now, network.bytes_received, network.bytes_sent)),
        }

        let mut tracks = Vec::with_capacity(128);
        profiler::schedule::values(input.role, input.systems, &mut tracks);
        for (id, _, _, children) in GROUPS {
            let slot = tracks.len();
            tracks.push(0.0);
            let mut sum = 0.0;
            for (stage, _, _) in *children {
                let ms = input.stages[*stage] as f32;
                sum += ms;
                tracks.push(ms);
            }
            tracks[slot] = group_total(id).map_or(sum, |stage| input.stages[stage] as f32);
        }
        let gpu = input.gpu.map(|gpu| {
            FRAME
                .iter()
                .map(|spec| gpu.pass_ms[spec.pass.index()])
                .collect()
        });
        let counters = input.counters;
        let values = vec![
            counters.parts as f64,
            counters.instances as f64,
            input.draws as f64,
            counters.static_batches as f64,
            counters.static_submitted as f64,
            counters.dynamic_meshes as f64,
            counters.particles as f64,
            counters.decals as f64,
            counters.render_scale_percent as f64,
            counters.local_lights as f64,
            counters.submitted_lights as f64,
            counters.shadowed_lights as f64,
            counters.gui_elements as f64,
            counters.gui_layout_rects as f64,
            input.astra_heap.unwrap_or_default() as f64,
            resident as f64,
            self.rates.0,
            self.rates.1,
            f64::from(network.rtt_ms),
            f64::from(network.packet_loss_percent),
        ];
        debug_assert_eq!(values.len(), COUNTERS.len());
        let (_, stream) = self.stream.as_mut().expect("made above");
        stream.record(FrameRecord {
            index: input.frame,
            interval_ms: input.interval_ms as f32,
            cpu_ms: input.cpu_ms as f32,
            tracks,
            gpu,
            counters: values,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_fills_every_header_slot() {
        let role = Role::Solo;
        let header = header(role);
        let mut tracks = Vec::new();
        profiler::schedule::values(role, &SystemTimings::default(), &mut tracks);
        let groups: usize = GROUPS
            .iter()
            .map(|(_, _, _, children)| 1 + children.len())
            .sum();
        assert_eq!(tracks.len() + groups, header.tracks.len());
        assert_eq!(header.counters.len(), COUNTERS.len());
        let ids: std::collections::HashSet<&str> = header
            .tracks
            .iter()
            .map(|track| track.id.as_str())
            .collect();
        assert_eq!(ids.len(), header.tracks.len(), "track ids are unique");
        for track in &header.tracks {
            if let Some(parent) = &track.parent {
                assert!(ids.contains(parent.as_str()), "{} has no parent", track.id);
            }
        }
    }
}
