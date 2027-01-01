use asterune_platform::time::{Duration, Instant};

use asterune_game_core::schedule::{FRAME, SystemTimings};

use crate::render::GpuPassTimings;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub(super) enum Stage {
    AvatarPoll,
    NetPoll,
    GuiFocusScan,
    RemoteInterp,
    Physics,
    Script,
    Ragdoll,
    SyncParts,
    StaticBundle,
    CustomMeshes,
    GeometryMeshes,
    SurfaceAppearances,
    Decals,
    Particles,
    Entities,
    AvatarTransforms,
    CoreUi,
    GuiPointer,
    Colliders,
    Camera,
    Sky,
    Submerged,
    Audio,
    LightCollect,
    Occluders,
    LightGrid,
    Uniforms,
    PostSettings,
    DebugStats,
    GuiBuild,
    EntitySystems,
    EntityWork,
    RenderCull,
    RenderAcquire,
    RenderLocalShadows,
    RenderSunShadows,
    RenderOpaque,
    RenderTransparent,
    RenderGlow,
    RenderPost,
    RenderGui,
    RenderSubmitQueue,
    RenderWait,
    VrWait,
    VrSubmit,
    RenderSubmit,
}

impl Stage {
    const COUNT: usize = Self::RenderSubmit as usize + 1;

    const NAMES: [&'static str; Self::COUNT] = [
        "avatar_poll",
        "net_poll",
        "gui_focus_scan",
        "remote_interp",
        "physics",
        "script",
        "ragdoll",
        "sync_parts",
        "static_bundle",
        "custom_meshes",
        "geometry_meshes",
        "surface_appearances",
        "decals",
        "particles",
        "entities",
        "avatar_transforms",
        "core_ui",
        "gui_pointer",
        "colliders",
        "camera",
        "sky",
        "submerged",
        "audio",
        "light_collect",
        "occluders",
        "light_grid",
        "uniforms",
        "post_settings",
        "debug_stats",
        "gui_build",
        "  script.entities",
        "  entities.work",
        "  render.cull",
        "  render.acquire",
        "  render.local_shadows",
        "  render.sun_shadows",
        "  render.opaque",
        "  render.transparent",
        "  render.glow",
        "  render.post",
        "  render.gui",
        "  render.submit",
        "render_wait",
        "vr.wait",
        "  render.xr_submit",
        "render_submit",
    ];
}

#[derive(Clone, Copy, Default, serde::Serialize)]
pub(super) struct FrameCounters {
    pub(super) parts: usize,
    pub(super) instances: usize,
    pub(super) dynamic_meshes: usize,
    pub(super) multi_draw_meshes: usize,
    pub(super) multi_draw_calls: usize,
    pub(super) multi_draw_commands: usize,
    pub(super) multi_draw_shadow_calls: usize,
    pub(super) geometry_arena_bytes: u64,
    pub(super) shadow_cache_bytes: u64,
    pub(super) static_instances: usize,
    pub(super) static_submitted: usize,
    pub(super) static_batches: usize,
    pub(super) decals: usize,
    pub(super) particles: usize,
    pub(super) occluders: usize,
    pub(super) local_lights: usize,
    pub(super) submitted_lights: usize,
    pub(super) shadowed_lights: usize,
    pub(super) light_grid_jobs: usize,
    pub(super) light_grid_uploads: usize,
    pub(super) light_grid_rebuild_ms: f64,
    pub(super) gui_elements: usize,
    pub(super) gui_layout_requests: usize,
    pub(super) gui_layout_passes: usize,
    pub(super) gui_layout_rects: usize,
    pub(super) render_scale_percent: usize,
    pub(super) entities: usize,
    pub(super) entity_chunks: usize,
    pub(super) entity_chunks_uploaded: usize,
    pub(super) entity_bytes_uploaded: u64,
    pub(super) entity_meshes: usize,
    pub(super) entity_systems_ms: f64,
}

impl FrameCounters {
    fn accumulate(&mut self, other: Self) {
        self.parts += other.parts;
        self.instances += other.instances;
        self.dynamic_meshes += other.dynamic_meshes;
        self.multi_draw_meshes += other.multi_draw_meshes;
        self.multi_draw_calls += other.multi_draw_calls;
        self.multi_draw_commands += other.multi_draw_commands;
        self.multi_draw_shadow_calls += other.multi_draw_shadow_calls;
        self.geometry_arena_bytes += other.geometry_arena_bytes;
        self.shadow_cache_bytes += other.shadow_cache_bytes;
        self.static_instances += other.static_instances;
        self.static_submitted += other.static_submitted;
        self.static_batches += other.static_batches;
        self.decals += other.decals;
        self.particles += other.particles;
        self.occluders += other.occluders;
        self.local_lights += other.local_lights;
        self.submitted_lights += other.submitted_lights;
        self.shadowed_lights += other.shadowed_lights;
        self.light_grid_jobs += other.light_grid_jobs;
        self.light_grid_uploads += other.light_grid_uploads;
        self.light_grid_rebuild_ms = self.light_grid_rebuild_ms.max(other.light_grid_rebuild_ms);
        self.gui_elements += other.gui_elements;
        self.gui_layout_requests += other.gui_layout_requests;
        self.gui_layout_passes += other.gui_layout_passes;
        self.gui_layout_rects += other.gui_layout_rects;
        self.render_scale_percent += other.render_scale_percent;
        self.entities += other.entities;
        self.entity_chunks += other.entity_chunks;
        self.entity_chunks_uploaded += other.entity_chunks_uploaded;
        self.entity_bytes_uploaded += other.entity_bytes_uploaded;
        self.entity_meshes += other.entity_meshes;
        self.entity_systems_ms += other.entity_systems_ms;
    }

    fn mean(self, frames: usize) -> FrameCounterMeans {
        let frames = frames.max(1) as f64;
        FrameCounterMeans {
            parts: self.parts as f64 / frames,
            instances: self.instances as f64 / frames,
            dynamic_meshes: self.dynamic_meshes as f64 / frames,
            multi_draw_meshes: self.multi_draw_meshes as f64 / frames,
            multi_draw_calls: self.multi_draw_calls as f64 / frames,
            multi_draw_commands: self.multi_draw_commands as f64 / frames,
            multi_draw_shadow_calls: self.multi_draw_shadow_calls as f64 / frames,
            geometry_arena_bytes: self.geometry_arena_bytes as f64 / frames,
            shadow_cache_bytes: self.shadow_cache_bytes as f64 / frames,
            static_instances: self.static_instances as f64 / frames,
            static_submitted: self.static_submitted as f64 / frames,
            static_batches: self.static_batches as f64 / frames,
            decals: self.decals as f64 / frames,
            particles: self.particles as f64 / frames,
            occluders: self.occluders as f64 / frames,
            local_lights: self.local_lights as f64 / frames,
            submitted_lights: self.submitted_lights as f64 / frames,
            shadowed_lights: self.shadowed_lights as f64 / frames,
            light_grid_jobs_per_second: 0.0,
            light_grid_uploads_per_second: 0.0,
            light_grid_rebuild_ms: self.light_grid_rebuild_ms,
            gui_elements: self.gui_elements as f64 / frames,
            gui_layout_requests: self.gui_layout_requests as f64 / frames,
            gui_layout_passes: self.gui_layout_passes as f64 / frames,
            gui_layout_rects: self.gui_layout_rects as f64 / frames,
            render_scale_percent: self.render_scale_percent as f64 / frames,
            entities: self.entities as f64 / frames,
            entity_chunks: self.entity_chunks as f64 / frames,
            entity_chunks_uploaded: self.entity_chunks_uploaded as f64 / frames,
            entity_bytes_uploaded: self.entity_bytes_uploaded as f64 / frames,
            entity_meshes: self.entity_meshes as f64 / frames,
            entity_systems_ms: self.entity_systems_ms / frames,
        }
    }
}

#[derive(Clone, Copy, Default, serde::Serialize)]
struct FrameCounterMeans {
    parts: f64,
    instances: f64,
    dynamic_meshes: f64,
    multi_draw_meshes: f64,
    multi_draw_calls: f64,
    multi_draw_commands: f64,
    multi_draw_shadow_calls: f64,
    geometry_arena_bytes: f64,
    shadow_cache_bytes: f64,
    static_instances: f64,
    static_submitted: f64,
    static_batches: f64,
    decals: f64,
    particles: f64,
    occluders: f64,
    local_lights: f64,
    submitted_lights: f64,
    shadowed_lights: f64,
    light_grid_jobs_per_second: f64,
    light_grid_uploads_per_second: f64,
    light_grid_rebuild_ms: f64,
    gui_elements: f64,
    gui_layout_requests: f64,
    gui_layout_passes: f64,
    gui_layout_rects: f64,
    render_scale_percent: f64,
    entities: f64,
    entity_chunks: f64,
    entity_chunks_uploaded: f64,
    entity_bytes_uploaded: f64,
    entity_meshes: f64,
    entity_systems_ms: f64,
}

pub(super) struct StageClock {
    mark: Instant,
}

impl StageClock {
    pub(super) fn new() -> Self {
        Self {
            mark: Instant::now(),
        }
    }

    pub(super) fn lap(&mut self) -> f64 {
        let now = Instant::now();
        let elapsed = (now - self.mark).as_secs_f64() * 1_000.0;
        self.mark = now;
        elapsed
    }
}

#[derive(Clone, Copy)]
pub(super) struct FrameStages([f64; Stage::COUNT]);

impl Default for FrameStages {
    fn default() -> Self {
        Self([0.0; Stage::COUNT])
    }
}

impl std::ops::Index<Stage> for FrameStages {
    type Output = f64;
    fn index(&self, stage: Stage) -> &f64 {
        &self.0[stage as usize]
    }
}

impl FrameStages {
    pub(super) fn hitch_parts(&self) -> Vec<(&'static str, f32)> {
        const LEFT_OUT: [Stage; 6] = [
            Stage::RenderSubmit,
            Stage::EntityWork,
            Stage::EntitySystems,
            Stage::RenderAcquire,
            Stage::VrWait,
            Stage::VrSubmit,
        ];
        (0..Stage::COUNT)
            .filter(|index| LEFT_OUT.iter().all(|stage| *stage as usize != *index))
            .map(|index| (Stage::NAMES[index].trim_start(), self.0[index] as f32))
            .collect()
    }

    pub(super) fn display_wait_ms(&self) -> f64 {
        self[Stage::RenderAcquire] + self[Stage::VrWait] + self[Stage::VrSubmit]
    }

    pub(super) fn follow(&mut self, sample: &Self, amount: f64) {
        for (average, current) in self.0.iter_mut().zip(sample.0) {
            *average += (current - *average) * amount;
        }
    }

    pub(super) fn game_ms(&self) -> f64 {
        self.0[Stage::AvatarPoll as usize..=Stage::Ragdoll as usize]
            .iter()
            .sum()
    }

    pub(super) fn draw_ms(&self) -> f64 {
        self.0[Stage::SyncParts as usize..=Stage::GuiBuild as usize]
            .iter()
            .sum::<f64>()
            + self[Stage::RenderSubmit]
    }

    pub(super) fn wait_ms(&self) -> f64 {
        self[Stage::RenderWait] + self[Stage::VrWait]
    }

    pub(super) fn named(&self) -> impl Iterator<Item = (&'static str, f64)> + '_ {
        Stage::NAMES.iter().copied().zip(self.0.iter().copied())
    }
}

impl std::ops::IndexMut<Stage> for FrameStages {
    fn index_mut(&mut self, stage: Stage) -> &mut f64 {
        &mut self.0[stage as usize]
    }
}

#[derive(serde::Serialize)]
struct StageReport {
    name: &'static str,
    mean_ms: f64,
    p50_ms: f64,
    p95_ms: f64,
    p99_ms: f64,
    max_ms: f64,
    share_percent: f64,
}

#[derive(serde::Serialize)]
struct GpuPassReport {
    name: &'static str,
    mean_ms: f64,
    p95_ms: f64,
}

#[derive(serde::Serialize)]
struct GpuScopeReport {
    stage: &'static str,
    name: &'static str,
    mean_ms: f64,
    per_frame: f64,
}

#[derive(serde::Serialize)]
struct DesktopPerformanceReport {
    scene: String,
    gpu_resources: Option<crate::render::GpuResources>,
    sample_seconds: f64,
    frames: usize,
    parts: usize,
    fps_mean: f64,
    fps_p1_low: f64,
    frame_interval_ms_mean: f64,
    frame_interval_ms_stddev: f64,
    frame_interval_ms_p95: f64,
    frame_interval_ms_p99: f64,
    frame_interval_ms_max: f64,
    frames_over_16_67_ms: usize,
    frames_over_20_ms: usize,
    first_frame_seconds: Option<f64>,
    cpu_frame_ms_mean: f64,
    cpu_frame_ms_p95: f64,
    cpu_frame_ms_p99: f64,
    cpu_frame_ms_excluding_present_wait: f64,
    fps_cpu_limit: f64,
    gpu_frame_ms_mean: Option<f64>,
    gpu_span_ms_mean: Option<f64>,
    gpu_passes: Vec<GpuPassReport>,
    gpu_scopes: Vec<GpuScopeReport>,
    stages: Vec<StageReport>,
    engine_systems: Vec<StageReport>,
    counters: FrameCounterMeans,
    worst_frame_intervals: Vec<PerformanceFrameSample>,
    frame_intervals_ms: Vec<f64>,
}

#[derive(Clone, Copy, serde::Serialize)]
struct PerformanceFrameSample {
    frame: usize,
    interval_ms: f64,
    cpu_frame_ms: f64,
    physics_ms: f64,
    mesh_sync_ms: f64,
    render_submit_ms: f64,
}

static ENGINE_STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

pub(crate) fn note_engine_start() {
    ENGINE_STARTED.get_or_init(Instant::now);
}

pub(super) struct PerformanceMonitor {
    first_frame_seconds: Option<f64>,
    output: Option<std::path::PathBuf>,
    scene: String,
    duration: Duration,
    warmup_frames: usize,
    paused: Option<Instant>,
    started: Option<Instant>,
    seen_frames: usize,
    complete: bool,
    enabled: bool,
    intervals: Vec<f64>,
    cpu_frames: Vec<f64>,
    stages: Vec<FrameStages>,
    systems: Vec<SystemTimings>,
    gpu: Vec<GpuPassTimings>,
    counters: FrameCounters,
    last_counters: FrameCounters,
    previous_stages: Option<PerformanceFrameSample>,
    worst_frame_intervals: Vec<PerformanceFrameSample>,
    gpu_resources: Option<crate::render::GpuResources>,
}

impl PerformanceMonitor {
    pub(super) fn from_env() -> Self {
        let output: Option<std::path::PathBuf> = asterune_env::PERF_PATH.os().map(Into::into);
        let seconds = asterune_env::PERF_SECONDS.parse::<f64>();
        Self {
            enabled: output.is_some() || seconds.is_some(),
            first_frame_seconds: None,
            output,
            scene: asterune_env::ENGINE_SCRIPT.string().unwrap_or_default(),
            duration: Duration::from_secs_f64(seconds.unwrap_or(10.0)),
            warmup_frames: asterune_env::PERF_WARMUP_FRAMES.parse().unwrap_or(60),
            started: None,
            paused: None,
            seen_frames: 0,
            complete: false,
            intervals: Vec::new(),
            cpu_frames: Vec::new(),
            stages: Vec::new(),
            systems: Vec::new(),
            gpu: Vec::new(),
            counters: FrameCounters::default(),
            last_counters: FrameCounters::default(),
            previous_stages: None,
            worst_frame_intervals: Vec::new(),
            gpu_resources: None,
        }
    }

    pub(super) fn wants_gpu_resources(&self) -> bool {
        self.enabled && self.started.is_some() && self.gpu_resources.is_none() && !self.complete
    }

    pub(super) fn set_gpu_resources(&mut self, resources: Option<crate::render::GpuResources>) {
        self.gpu_resources = resources;
    }

    pub(super) fn pause(&mut self) {
        if self.started.is_some() && self.paused.is_none() {
            self.paused = Some(Instant::now());
        }
    }

    pub(super) fn record(
        &mut self,
        interval_ms: f64,
        cpu_frame_ms: f64,
        stages: FrameStages,
        systems: SystemTimings,
        counters: FrameCounters,
        gpu: Option<GpuPassTimings>,
    ) {
        self.last_counters = counters;
        if self.first_frame_seconds.is_none() {
            self.first_frame_seconds = ENGINE_STARTED.get().map(|t| t.elapsed().as_secs_f64());
        }
        if !self.enabled || self.complete {
            return;
        }
        self.seen_frames += 1;
        if self.seen_frames <= self.warmup_frames {
            if self.seen_frames == self.warmup_frames {
                crate::render::gpu_scopes::reset();
            }
            return;
        }
        if let (Some(paused), Some(started)) = (self.paused.take(), self.started.as_mut()) {
            *started += paused.elapsed();
        }
        let started = *self.started.get_or_insert_with(Instant::now);
        self.counters.accumulate(counters);
        if let Some(mut previous) = self.previous_stages.replace(PerformanceFrameSample {
            frame: self.intervals.len(),
            interval_ms: 0.0,
            cpu_frame_ms,
            physics_ms: stages[Stage::Physics],
            mesh_sync_ms: stages[Stage::SyncParts]
                + stages[Stage::StaticBundle]
                + stages[Stage::CustomMeshes]
                + stages[Stage::GeometryMeshes]
                + stages[Stage::SurfaceAppearances],
            render_submit_ms: stages[Stage::RenderSubmit],
        }) {
            previous.interval_ms = interval_ms;
            self.worst_frame_intervals.push(previous);
            self.worst_frame_intervals
                .sort_by(|left, right| right.interval_ms.total_cmp(&left.interval_ms));
            self.worst_frame_intervals.truncate(16);
        }
        self.intervals.push(interval_ms);
        self.cpu_frames.push(cpu_frame_ms);
        self.stages.push(stages);
        self.systems.push(systems);
        self.gpu.extend(gpu);
        if started.elapsed() < self.duration {
            return;
        }
        self.complete = true;
        self.publish(started.elapsed().as_secs_f64());
    }

    fn publish(&mut self, sample_seconds: f64) {
        let frames = self.intervals.len();
        let cpu_frame_mean = mean(&self.cpu_frames);
        let acquire_mean = mean(
            &self
                .stages
                .iter()
                .map(FrameStages::display_wait_ms)
                .collect::<Vec<_>>(),
        );
        let cpu_without_wait = (cpu_frame_mean - acquire_mean).max(0.0);
        let mut stages: Vec<StageReport> = (0..Stage::COUNT)
            .map(|index| {
                let samples: Vec<f64> = self.stages.iter().map(|frame| frame.0[index]).collect();
                let stage_mean = mean(&samples);
                StageReport {
                    name: Stage::NAMES[index],
                    mean_ms: stage_mean,
                    p50_ms: percentile(&samples, 0.50),
                    p95_ms: percentile(&samples, 0.95),
                    p99_ms: percentile(&samples, 0.99),
                    max_ms: maximum(&samples),
                    share_percent: if cpu_frame_mean > 0.0 {
                        stage_mean / cpu_frame_mean * 100.0
                    } else {
                        0.0
                    },
                }
            })
            .collect();
        stages.sort_by(|left, right| right.mean_ms.total_cmp(&left.mean_ms));
        let mut engine_systems: Vec<StageReport> = FRAME
            .iter()
            .map(|spec| {
                let samples: Vec<f64> = self
                    .systems
                    .iter()
                    .map(|frame| f64::from(frame.get(spec.system)))
                    .collect();
                let system_mean = mean(&samples);
                StageReport {
                    name: spec.label,
                    mean_ms: system_mean,
                    p50_ms: percentile(&samples, 0.50),
                    p95_ms: percentile(&samples, 0.95),
                    p99_ms: percentile(&samples, 0.99),
                    max_ms: maximum(&samples),
                    share_percent: if cpu_frame_mean > 0.0 {
                        system_mean / cpu_frame_mean * 100.0
                    } else {
                        0.0
                    },
                }
            })
            .collect();
        engine_systems.sort_by(|left, right| right.mean_ms.total_cmp(&left.mean_ms));
        let gpu_frame_ms_mean = (!self.gpu.is_empty()).then(|| {
            mean(
                &self
                    .gpu
                    .iter()
                    .map(|frame| f64::from(frame.total_ms()))
                    .collect::<Vec<_>>(),
            )
        });
        let gpu_span_ms_mean = (!self.gpu.is_empty()).then(|| {
            mean(
                &self
                    .gpu
                    .iter()
                    .map(|frame| f64::from(frame.span_ms))
                    .collect::<Vec<_>>(),
            )
        });
        let mut gpu_passes: Vec<GpuPassReport> = if self.gpu.is_empty() {
            Vec::new()
        } else {
            crate::render::schedule::FRAME
                .iter()
                .map(|spec| {
                    let samples: Vec<f64> = self
                        .gpu
                        .iter()
                        .map(|frame| f64::from(frame.pass_ms[spec.pass.index()]))
                        .collect();
                    GpuPassReport {
                        name: spec.label,
                        mean_ms: mean(&samples),
                        p95_ms: percentile(&samples, 0.95),
                    }
                })
                .collect()
        };
        gpu_passes.sort_by(|left, right| right.mean_ms.total_cmp(&left.mean_ms));

        let mut counters = self.counters.mean(frames);
        counters.light_grid_jobs_per_second =
            self.counters.light_grid_jobs as f64 / sample_seconds.max(1e-6);
        counters.light_grid_uploads_per_second =
            self.counters.light_grid_uploads as f64 / sample_seconds.max(1e-6);

        let mut sorted_intervals = self.intervals.clone();
        sorted_intervals.sort_by(f64::total_cmp);
        let low_count = (frames / 100).max(1);
        let fps_p1_low =
            1_000.0 / mean(&sorted_intervals[frames.saturating_sub(low_count)..]).max(1e-6);

        let report = DesktopPerformanceReport {
            scene: self.scene.clone(),
            gpu_resources: self.gpu_resources,
            sample_seconds,
            frames,
            parts: counters.parts.round() as usize,
            fps_mean: 1_000.0 / mean(&self.intervals).max(1e-6),
            fps_p1_low,
            frame_interval_ms_mean: mean(&self.intervals),
            frame_interval_ms_stddev: stddev(&self.intervals),
            frame_interval_ms_p95: percentile(&self.intervals, 0.95),
            frame_interval_ms_p99: percentile(&self.intervals, 0.99),
            frame_interval_ms_max: maximum(&self.intervals),
            frames_over_16_67_ms: count_over(&self.intervals, 16.667),
            frames_over_20_ms: count_over(&self.intervals, 20.0),
            first_frame_seconds: self.first_frame_seconds,
            cpu_frame_ms_mean: cpu_frame_mean,
            cpu_frame_ms_p95: percentile(&self.cpu_frames, 0.95),
            cpu_frame_ms_p99: percentile(&self.cpu_frames, 0.99),
            cpu_frame_ms_excluding_present_wait: cpu_without_wait,
            fps_cpu_limit: 1_000.0 / cpu_without_wait.max(1e-6),
            gpu_frame_ms_mean,
            gpu_span_ms_mean,
            gpu_scopes: crate::render::gpu_scopes::report()
                .into_iter()
                .map(|(stage, name, mean_ms, per_frame)| GpuScopeReport {
                    stage,
                    name,
                    mean_ms,
                    per_frame,
                })
                .collect(),
            gpu_passes,
            stages,
            engine_systems,
            counters,
            worst_frame_intervals: self.worst_frame_intervals.clone(),
            frame_intervals_ms: self.intervals.clone(),
        };
        tracing::info!("{}", summarize(&report));
        let Some(path) = self.output.as_ref() else {
            return;
        };
        match serde_json::to_vec_pretty(&report)
            .map_err(anyhow::Error::from)
            .and_then(|data| asterune_platform::fs::write(path, data).map_err(anyhow::Error::from))
        {
            Ok(()) => tracing::info!("Saved performance report {}", path.display()),
            Err(error) => tracing::error!("Failed to save performance report: {error:#}"),
        }
    }
}

fn summarize(report: &DesktopPerformanceReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "\n===== engine performance =====");
    let _ = writeln!(
        out,
        "  {:.1} fps mean   {:.1} fps 1% low   {} frames over {:.1}s",
        report.fps_mean, report.fps_p1_low, report.frames, report.sample_seconds
    );
    let _ = writeln!(
        out,
        "  frame {:.2} ms mean  p95 {:.2}  p99 {:.2}  max {:.2}",
        report.frame_interval_ms_mean,
        report.frame_interval_ms_p95,
        report.frame_interval_ms_p99,
        report.frame_interval_ms_max
    );
    let _ = writeln!(
        out,
        "  cpu   {:.2} ms mean  ({:.2} ms excluding presentation/runtime calls, approx. {:.0} fps CPU-limited)",
        report.cpu_frame_ms_mean, report.cpu_frame_ms_excluding_present_wait, report.fps_cpu_limit
    );
    if let Some(gpu) = report.gpu_frame_ms_mean {
        let passes = report
            .gpu_passes
            .iter()
            .take(5)
            .map(|pass| format!("{} {:.2}", pass.name, pass.mean_ms))
            .collect::<Vec<_>>()
            .join("  ");
        let _ = writeln!(out, "  gpu   {gpu:.2} ms mean  ({passes})");
    }
    let _ = writeln!(
        out,
        "  scene {:.0} parts  {:.0} static instances in {:.0} batches ({:.0} submitted)  {:.0} dynamic meshes  {:.0} particles",
        report.counters.parts,
        report.counters.static_instances,
        report.counters.static_batches,
        report.counters.static_submitted,
        report.counters.dynamic_meshes,
        report.counters.particles
    );
    let _ = writeln!(
        out,
        "  light grid {:.1} rebuild jobs/s, {:.1} uploads/s over {:.0} occluders, worst rebuild {:.1} ms off-thread",
        report.counters.light_grid_jobs_per_second,
        report.counters.light_grid_uploads_per_second,
        report.counters.occluders,
        report.counters.light_grid_rebuild_ms
    );
    let _ = writeln!(
        out,
        "  gui {:.0} elements drawn  {:.1} layout requests/frame, {:.1} of them resolved, {:.0} rects laid out",
        report.counters.gui_elements,
        report.counters.gui_layout_requests,
        report.counters.gui_layout_passes,
        report.counters.gui_layout_rects
    );
    let _ = writeln!(
        out,
        "  {:<20} {:>9} {:>9} {:>9} {:>7}",
        "stage", "mean ms", "p95 ms", "max ms", "share"
    );
    for stage in report.stages.iter().filter(|stage| stage.mean_ms >= 0.005) {
        let _ = writeln!(
            out,
            "  {:<20} {:>9.3} {:>9.3} {:>9.3} {:>6.1}%",
            stage.name, stage.mean_ms, stage.p95_ms, stage.max_ms, stage.share_percent
        );
    }
    let _ = writeln!(
        out,
        "  {:<20} {:>9} {:>9} {:>9} {:>7}",
        "engine system", "mean ms", "p95 ms", "max ms", "share"
    );
    for system in report
        .engine_systems
        .iter()
        .filter(|system| system.mean_ms >= 0.005)
        .take(12)
    {
        let _ = writeln!(
            out,
            "  {:<20} {:>9.3} {:>9.3} {:>9.3} {:>6.1}%",
            system.name, system.mean_ms, system.p95_ms, system.max_ms, system.share_percent
        );
    }
    let _ = writeln!(out, "==============================");
    out
}

fn mean(samples: &[f64]) -> f64 {
    samples.iter().sum::<f64>() / samples.len().max(1) as f64
}

fn stddev(samples: &[f64]) -> f64 {
    let average = mean(samples);
    let variance = samples
        .iter()
        .map(|sample| (sample - average).powi(2))
        .sum::<f64>()
        / samples.len().max(1) as f64;
    variance.sqrt()
}

fn maximum(samples: &[f64]) -> f64 {
    samples.iter().copied().reduce(f64::max).unwrap_or(0.0)
}

fn count_over(samples: &[f64], threshold: f64) -> usize {
    samples.iter().filter(|sample| **sample > threshold).count()
}

fn percentile(samples: &[f64], fraction: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted[((sorted.len() - 1) as f64 * fraction).round() as usize]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_and_tail_stats() {
        let samples: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&samples, 0.0), 1.0);
        assert_eq!(percentile(&samples, 0.5), 51.0);
        assert_eq!(percentile(&samples, 0.99), 99.0);
        assert_eq!(maximum(&samples), 100.0);
        assert_eq!(count_over(&samples, 90.0), 10);
    }
}
