use super::*;
use asterune_platform::time::{Duration, Instant};
use std::sync::Arc;

use asterune_runtime::baked_lighting::{
    self, BakeQuality, IRRADIANCE_INTERIOR, IRRADIANCE_TILE, ProbeGridBake, ProbeGridOrCube,
    ReflectionBake, ScenarioLayer, ScenarioWeights, VISIBILITY_INTERIOR, VISIBILITY_TILE,
    f16_value, rgb9e5,
};
use glam::Vec3;

use super::super::{
    Holding, LightProbesUniform, ProbeVolumeDescription, TILES_PER_ROW, VolumeEntry, rows_for,
    slot_of,
};
use super::context::{BakeContext, BakeKit, CAPTURE_SLOTS, CaptureAtlas};
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::multi_draw::MultiDrawMeshes;
use crate::render::gfx::Gfx;
use crate::render::lighting::light_probes::{
    PROBE_FAR, PROBE_NEAR, ReflectionProbeDescription, cube_face_view_proj,
};
use crate::render::scene::Frustum;
use crate::render::{TerrainScene, bind, buffers};

const CAPTURE_SIZE: [u32; 2] = [16, 32];
const MAX_PROBES_PER_STEP: u32 = 4096;
const FIXED_STEP_PROBES: u32 = 96;
const INTEGRATE_GROUPS: u32 =
    (IRRADIANCE_INTERIOR * IRRADIANCE_INTERIOR + VISIBILITY_INTERIOR * VISIBILITY_INTERIOR) + 1;
const INSIDE_SHARE: f32 = 0.25;

enum VolumePhase {
    Capture { bounce: u8, next: u32 },
    Refine { list: Vec<u32>, next: u32 },
}

struct VolumeBake {
    description: ProbeVolumeDescription,
    context: BakeContext,
    phase: VolumePhase,
    probes: Vec<[f32; 4]>,
    order: Vec<u32>,
    recapture: Option<Vec<u32>>,
    stats: wgpu::Buffer,
    done: u32,
    planned: u32,
    refined: bool,
    scenario: Option<String>,
}

struct ReflectionBakeState {
    description: ReflectionProbeDescription,
    context: BakeContext,
    face: u32,
}

enum Current {
    Volume(Box<VolumeBake>),
    Reflection(Box<ReflectionBakeState>),
}

pub(crate) struct BakeJob {
    targets: Vec<BakeTarget>,
    quality: BakeQuality,
    index: usize,
    current: Option<Current>,
    outputs: Vec<BakeOutput>,
    outcome: Option<BakeOutcome>,
    cancelled: bool,
    captures: Option<CaptureAtlas>,
    integrate_params: wgpu::Buffer,
    per_step: u32,
    last_step: Option<Instant>,
    target_frame: Duration,
    progress: BakeProgress,
    spans: Vec<(f32, f32)>,
    passes: Vec<(Option<String>, ProbeGridOrCube)>,
    batched: MultiDrawMeshes,
    read: Option<Readback>,
    pub(in crate::render::lighting::probes) waits: bool,
}

struct Readback {
    buffers: Vec<wgpu::Buffer>,
    arrived: usize,
    arrivals: std::sync::mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
}

fn begin_capture_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    colour: &wgpu::TextureView,
    depth: &wgpu::TextureView,
) -> wgpu::RenderPass<'a> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("probe_bake_capture"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            depth_slice: None,
            view: colour,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(crate::render::depth::DEPTH_CLEAR),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        timestamp_writes: crate::render::gpu_scopes::render("probe_bake_capture"),
        ..Default::default()
    })
}

pub(crate) struct FaceCasters<'a> {
    individual: &'a [&'a GpuMesh],
    batched: &'a MultiDrawMeshes,
}

enum Step {
    Working,
    Passed,
    Done(BakeOutput),
}

fn merge_passes(passes: Vec<(Option<String>, ProbeGridOrCube)>) -> Result<ProbeGridOrCube, String> {
    let mut passes = passes.into_iter();
    let Some((None, mut base)) = passes.next() else {
        return Err("a bake's first pass is not its base".into());
    };
    for (scenario, pass) in passes {
        let scenario = scenario.ok_or("a bake has two bases")?;
        match (&mut base, pass) {
            (ProbeGridOrCube::Grid(base), ProbeGridOrCube::Grid(pass))
                if pass.irradiance.len() == base.irradiance.len() =>
            {
                base.scenarios.push(ScenarioLayer {
                    scenario,
                    data: pass.irradiance,
                });
            }
            (ProbeGridOrCube::Cube(base), ProbeGridOrCube::Cube(pass))
                if pass.size == base.size =>
            {
                base.scenarios.push(ScenarioLayer {
                    scenario,
                    data: pass.mips,
                });
            }
            _ => return Err("a bake's passes do not match".into()),
        }
    }
    Ok(base)
}

/// The integrate pass's uniforms. Must match `Params` in
/// `shaders/probe_integrate.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct IntegrateParams {
    tile: [u32; 4],
    probe: [f32; 4],
    sky: [f32; 4],
    depth: [f32; 4],
}

impl BakeJob {
    fn last_pass(&self) -> bool {
        let owner = self.targets[self.index].owner();
        self.targets
            .get(self.index + 1)
            .is_none_or(|next| next.owner() != owner)
    }

    fn finish_pass(&mut self, bake: ProbeGridOrCube) -> Result<Option<ProbeGridOrCube>, String> {
        let scenario = self.targets[self.index].scenario.clone();
        self.passes.push((scenario, bake));
        if !self.last_pass() {
            return Ok(None);
        }
        merge_passes(std::mem::take(&mut self.passes)).map(Some)
    }

    pub fn baking(&self) -> Option<BakeOwner> {
        self.current.as_ref().map(|current| match current {
            Current::Volume(volume) => (volume.description.id, ComponentKind::LightProbeVolume),
            Current::Reflection(probe) => (probe.description.id, ComponentKind::ReflectionProbe),
        })
    }

    fn quality_index(&self) -> usize {
        usize::from(self.quality.to_wire())
    }

    /// The volumes and reflection probes the captures must not see: the
    /// target under way and the ones after it, which show what they did
    /// before the bake (an older bake, or none). Each target sees the same
    /// whatever was baked before, so baking again bakes the same.
    fn hidden(&self) -> Vec<BakeOwner> {
        let mut owners: Vec<BakeOwner> = self.targets[self.index.min(self.targets.len())..]
            .iter()
            .map(BakeTarget::owner)
            .collect();
        owners.dedup();
        owners
    }
}

fn progress_spans(targets: &[BakeTarget]) -> Vec<(f32, f32)> {
    let work: Vec<f32> = targets
        .iter()
        .map(|target| match &target.kind {
            BakeTargetKind::Volume(volume) => {
                pass_probes(volume, &target.scenario_lights, &[]).len() as f32
                    * f32::from(volume.bounces.max(1))
            }
            BakeTargetKind::Reflection(_) => 6.0,
        })
        .collect();
    let total: f32 = work.iter().sum::<f32>().max(1.0);
    let mut at = 0.0;
    work.iter()
        .map(|work| {
            let from = at;
            at += work / total;
            (from, at)
        })
        .collect()
}

impl Gfx {
    pub fn start_bake(&mut self, request: BakeRequest) {
        if let Some(job) = self.bake.as_mut()
            && job.outcome.is_none()
        {
            job.cancelled = true;
        }
        self.finish_cancelled_bake();
        if self.bake_kit.is_none() {
            self.bake_kit = Some(BakeKit::new(self));
        }
        let targets = request.targets.len();
        let spans = progress_spans(&request.targets);
        self.bake = Some(Box::new(BakeJob {
            targets: request.targets,
            quality: request.quality,
            index: 0,
            current: None,
            outputs: Vec::new(),
            outcome: None,
            cancelled: false,
            captures: None,
            integrate_params: buffers::storage(
                &self.device,
                "probe_integrate_params",
                std::mem::size_of::<IntegrateParams>() as u64 * u64::from(CAPTURE_SLOTS),
            ),
            per_step: 4,
            last_step: None,
            target_frame: Duration::from_millis(34),
            progress: BakeProgress {
                fraction: 0.0,
                target: 0,
                targets,
                stage: BakeStage::Preparing,
                scenario: None,
            },
            spans,
            passes: Vec::new(),
            batched: MultiDrawMeshes::new(true),
            read: None,
            waits: asterune_platform::HAS_THREADS,
        }));
    }

    pub fn set_bake_frame_budget(&mut self, budget: Duration) {
        if let Some(job) = self.bake.as_mut() {
            job.target_frame = budget;
        }
    }

    pub fn cancel_bake(&mut self) {
        if let Some(job) = self.bake.as_mut()
            && job.outcome.is_none()
        {
            job.cancelled = true;
        }
    }

    pub fn bake_progress(&self) -> Option<BakeProgress> {
        self.bake
            .as_ref()
            .filter(|job| job.outcome.is_none())
            .map(|job| job.progress.clone())
    }

    pub fn baking(&self) -> Option<BakeOwner> {
        self.bake.as_ref().and_then(|job| job.baking())
    }

    pub fn take_bake_outcome(&mut self) -> Option<BakeOutcome> {
        if self.bake.as_ref().is_some_and(|job| job.outcome.is_some()) {
            let mut job = self.bake.take().expect("checked");
            return job.outcome.take();
        }
        None
    }

    fn finish_cancelled_bake(&mut self) {
        if let Some(mut job) = self.bake.take()
            && let Some(Current::Volume(volume)) = job.current.take()
        {
            self.release_baked_volume(volume.description.id);
        }
    }

    fn release_baked_volume(&mut self, id: u64) {
        self.probe_volumes
            .entries
            .retain(|entry| !(entry.description.id == id && entry.is_baking()));
    }

    fn pin_baked_volume(&mut self, id: u64, bake: &Arc<ProbeGridOrCube>) {
        let before = self
            .probe_volumes
            .entry(id)
            .map(|entry| entry.description.baked_lighting.clone());
        self.probe_volumes
            .entries
            .retain(|entry| !(entry.description.id == id && !entry.is_baking()));
        if let Some(entry) = self.probe_volumes.baking_entry_mut(id) {
            entry.holding = Holding::Pinned {
                bake: Arc::clone(bake),
                before: before.unwrap_or_else(|| entry.description.baked_lighting.clone()),
            };
        }
    }

    pub(crate) fn bake_step(
        &mut self,
        meshes: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) {
        let Some(mut job) = self.bake.take() else {
            return;
        };
        if job.outcome.is_some() {
            self.bake = Some(job);
            return;
        }
        if job.cancelled {
            if let Some(Current::Volume(volume)) = job.current.take() {
                self.release_baked_volume(volume.description.id);
            }
            job.outcome = Some(BakeOutcome::Cancelled);
            self.bake = Some(job);
            return;
        }
        let now = Instant::now();
        if crate::fixed_timestep().is_some() {
            job.per_step = FIXED_STEP_PROBES;
        } else if let Some(last) = job.last_step {
            let frame = now - last;
            if frame > job.target_frame {
                job.per_step = (job.per_step * 3 / 4).max(1);
            } else if frame < job.target_frame * 4 / 5 {
                job.per_step = (job.per_step + job.per_step / 8 + 1).min(MAX_PROBES_PER_STEP);
            }
        }
        job.last_step = Some(now);
        self.flush_model_updates();
        let casters: Vec<&GpuMesh> = meshes
            .iter()
            .copied()
            .filter(|mesh| mesh.base_color[3] >= 0.9 && !mesh.shadow_only.get())
            .collect();
        let mut individual = casters.clone();
        let mut batched = std::mem::take(&mut job.batched);
        batched.prepare(self, &mut individual, None);
        let faces = FaceCasters {
            individual: &individual,
            batched: &batched,
        };
        let mut budget = job.per_step;
        while budget > 0 {
            if job.current.is_none() {
                if job.index >= job.targets.len() {
                    job.outcome = Some(BakeOutcome::Finished(std::mem::take(&mut job.outputs)));
                    break;
                }
                match self.begin_target(&mut job, &casters, static_world, terrain) {
                    Ok(current) => job.current = Some(current),
                    Err(error) => {
                        job.outcome = Some(BakeOutcome::Failed(error));
                        break;
                    }
                }
            }
            match self.continue_target(&mut job, &faces, static_world, terrain, &mut budget) {
                Ok(Step::Done(output)) => {
                    job.outputs.push(output);
                    job.current = None;
                    job.index += 1;
                }
                Ok(Step::Passed) => {
                    job.current = None;
                    job.index += 1;
                }
                Ok(Step::Working) => {}
                Err(error) => {
                    if let Some(Current::Volume(volume)) = job.current.take() {
                        self.release_baked_volume(volume.description.id);
                    }
                    job.outcome = Some(BakeOutcome::Failed(error));
                    break;
                }
            }
        }
        job.batched = batched;
        self.write_light_probes();
        self.bake = Some(job);
    }

    fn begin_target(
        &mut self,
        job: &mut BakeJob,
        casters: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) -> Result<Current, String> {
        let target = job.targets[job.index].clone();
        job.progress.target = job.index;
        job.progress.stage = BakeStage::Preparing;
        job.progress.scenario = target.scenario.clone();
        let quality = job.quality_index();
        match &target.kind {
            BakeTargetKind::Volume(volume) => {
                let radius = volume_reach(volume.size);
                let context = BakeContext::new(
                    self,
                    &target.lights,
                    volume.position,
                    radius,
                    quality,
                    casters,
                    static_world,
                    terrain,
                );
                let count = volume.probe_count();
                let rows = rows_for(count);
                self.release_baked_volume(volume.id);
                let Some((first_row, grew)) =
                    self.probe_volumes.allocate(&self.device, &self.queue, rows)
                else {
                    return Err("the probe atlases are full".into());
                };
                self.probe_volumes.entries.push(VolumeEntry {
                    description: volume.clone(),
                    first_row,
                    rows,
                    holding: Holding::Baking { shown: false },
                    composed: Vec::new(),
                });
                if grew {
                    self.rebind_probe_atlases();
                }
                let base = target
                    .scenario
                    .is_some()
                    .then(|| match job.passes.first() {
                        Some((None, ProbeGridOrCube::Grid(base))) => Some(base),
                        _ => None,
                    })
                    .flatten();
                if target.scenario.is_some() && base.is_none() {
                    return Err("a scenario pass came before its base".into());
                }
                let probes = match base {
                    Some(base) => base.probes.clone(),
                    None => vec![[0.0, 0.0, 0.0, 1.0]; count as usize],
                };
                let order = pass_probes(volume, &target.scenario_lights, &probes);
                let start = match base {
                    Some(base) => {
                        let mut start = base.clone();
                        let texels = IRRADIANCE_INTERIOR as usize * IRRADIANCE_INTERIOR as usize;
                        for &probe in &order {
                            let at = probe as usize * texels;
                            start.irradiance[at..at + texels].fill([0; 4]);
                        }
                        start
                    }
                    None => ProbeGridBake::empty(volume.resolution, volume.size.to_array()),
                };
                super::super::upload_grid(
                    &self.queue,
                    &self.probe_volumes.atlas,
                    first_row,
                    &start,
                    &ScenarioWeights::default(),
                );
                self.write_probe_data(volume.id, &probes);
                if base.is_some()
                    && let Some(entry) = self.probe_volumes.baking_entry_mut(volume.id)
                {
                    entry.holding = Holding::Baking { shown: true };
                }
                let stats = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("probe_bake_stats"),
                    size: u64::from(count) * 48,
                    usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                    mapped_at_creation: false,
                });
                let recapture = base.map(|_| {
                    order
                        .iter()
                        .copied()
                        .filter(|&probe| {
                            let [x, y, z, _] = probes[probe as usize];
                            x != 0.0 || y != 0.0 || z != 0.0
                        })
                        .collect()
                });
                Ok(Current::Volume(Box::new(VolumeBake {
                    description: volume.clone(),
                    context,
                    phase: VolumePhase::Capture { bounce: 0, next: 0 },
                    probes,
                    stats,
                    done: 0,
                    planned: order.len() as u32 * u32::from(volume.bounces.max(1)),
                    recapture,
                    order,
                    refined: false,
                    scenario: target.scenario.clone(),
                })))
            }
            BakeTargetKind::Reflection(probe) => {
                let radius = reflection_reach(probe.size);
                let context = BakeContext::new(
                    self,
                    &target.lights,
                    probe.position,
                    radius,
                    quality,
                    casters,
                    static_world,
                    terrain,
                );
                Ok(Current::Reflection(Box::new(ReflectionBakeState {
                    description: probe.clone(),
                    context,
                    face: 0,
                })))
            }
        }
    }

    fn continue_target(
        &mut self,
        job: &mut BakeJob,
        casters: &FaceCasters<'_>,
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
        budget: &mut u32,
    ) -> Result<Step, String> {
        let inputs = job.targets[job.index].inputs;
        let quality = job.quality;
        let (from, to) = job.spans[job.index];
        let overall = |within: f32| (from + (to - from) * within.clamp(0.0, 1.0)).min(0.999);
        let size = CAPTURE_SIZE[job.quality_index()];
        if job.captures.as_ref().is_none_or(|faces| faces.size != size) {
            job.captures = Some(CaptureAtlas::new(&self.device, size));
        }
        let captures = job.captures.as_ref().expect("made above");
        let hidden = job.hidden();
        let Some(current) = job.current.as_mut() else {
            return Ok(Step::Working);
        };
        match current {
            Current::Reflection(probe) => {
                job.progress.stage = BakeStage::Reflecting;
                if job.read.is_none()
                    && !self.bake_reflection_step(
                        probe,
                        &hidden,
                        casters,
                        static_world,
                        terrain,
                        budget,
                    )
                {
                    job.progress.fraction = overall(probe.face as f32 / 7.0);
                    return Ok(Step::Working);
                }
                let id = probe.description.id;
                let cube = self.read_reflection_bake(inputs, quality, &mut job.read, job.waits)?;
                let Some(cube) = cube else {
                    *budget = 0;
                    return Ok(Step::Working);
                };
                let Some(merged) = job.finish_pass(ProbeGridOrCube::Cube(cube))? else {
                    return Ok(Step::Passed);
                };
                let Some(cube) = merged.as_cube() else {
                    return Err("a reflection probe baked a grid".into());
                };
                let bytes = baked_lighting::encode_reflection(cube);
                let bake = Arc::new(merged);
                self.reflection_probes
                    .show_bake(&self.device, &self.queue, id, &bake);
                Ok(Step::Done(BakeOutput { id, bake, bytes }))
            }
            Current::Volume(volume) => {
                let Some(entry) = self.probe_volumes.baking_entry(volume.description.id) else {
                    return Err("the volume went away while it was baking".into());
                };
                let first_row = entry.first_row;
                if self.world_bind_generation.get() != volume.context.bound_generation {
                    volume.context.bind(self);
                }
                self.write_bake_block(&volume.context, volume.description.id, &hidden);
                let bounces = volume.description.bounces.max(1);
                let mut finished = false;
                let mut batch: Vec<u32> = Vec::with_capacity(CAPTURE_SLOTS as usize);
                while *budget > 0 && !finished {
                    batch.clear();
                    let take = CAPTURE_SLOTS;
                    let count = volume.order.len() as u32;
                    match &mut volume.phase {
                        VolumePhase::Capture { bounce, next } if *next >= count => {
                            if *bounce == 0 && !volume.refined {
                                let list = match volume.recapture.take() {
                                    Some(list) => Some(list),
                                    None => self.relocate(volume, &mut job.read, job.waits)?,
                                };
                                let Some(list) = list else {
                                    *budget = 0;
                                    break;
                                };
                                volume.refined = true;
                                volume.planned += list.len() as u32;
                                volume.phase = VolumePhase::Refine { list, next: 0 };
                            } else if *bounce + 1 >= bounces {
                                finished = true;
                            } else {
                                *bounce += 1;
                                *next = 0;
                            }
                            continue;
                        }
                        VolumePhase::Capture { bounce, next } => {
                            job.progress.stage = if *bounce == 0 {
                                BakeStage::Placing
                            } else {
                                BakeStage::Bouncing(*bounce + 1)
                            };
                            let end = (*next + take).min(count);
                            batch.extend_from_slice(&volume.order[*next as usize..end as usize]);
                            *next = end;
                        }
                        VolumePhase::Refine { list, next } if *next as usize >= list.len() => {
                            if volume.scenario.is_none()
                                && !self.finish_relocation(volume, &mut job.read, job.waits)?
                            {
                                *budget = 0;
                                break;
                            }
                            let before = volume.order.len() as u32;
                            let probes = &volume.probes;
                            volume
                                .order
                                .retain(|&probe| probes[probe as usize][3] > 0.0);
                            let dropped = before - volume.order.len() as u32;
                            volume.planned -= dropped * u32::from(bounces - 1);
                            let count = volume.order.len() as u32;
                            if let Some(entry) =
                                self.probe_volumes.baking_entry_mut(volume.description.id)
                            {
                                entry.holding = Holding::Baking { shown: true };
                            }
                            volume.phase = if bounces > 1 {
                                VolumePhase::Capture { bounce: 1, next: 0 }
                            } else {
                                VolumePhase::Capture {
                                    bounce: 0,
                                    next: count,
                                }
                            };
                            continue;
                        }
                        VolumePhase::Refine { list, next } => {
                            let end = (*next as usize + take as usize).min(list.len());
                            batch.extend_from_slice(&list[*next as usize..end]);
                            *next = end as u32;
                        }
                    }
                    self.capture_probes(
                        volume,
                        captures,
                        &job.integrate_params,
                        first_row,
                        &batch,
                        casters,
                        static_world,
                        terrain,
                    );
                    volume.done += batch.len() as u32;
                    *budget = budget.saturating_sub(batch.len() as u32);
                }
                job.progress.fraction = overall(volume.done as f32 / volume.planned.max(1) as f32);
                if !finished {
                    return Ok(Step::Working);
                }
                job.progress.stage = BakeStage::Saving;
                let grid = self.read_volume_bake(
                    volume,
                    first_row,
                    inputs,
                    quality,
                    &mut job.read,
                    job.waits,
                )?;
                let Some(grid) = grid else {
                    *budget = 0;
                    return Ok(Step::Working);
                };
                let id = volume.description.id;
                let Some(merged) = job.finish_pass(ProbeGridOrCube::Grid(grid))? else {
                    self.release_baked_volume(id);
                    return Ok(Step::Passed);
                };
                let Some(grid) = merged.as_grid() else {
                    return Err("a volume baked a cube".into());
                };
                let bytes = baked_lighting::encode_grid(grid);
                let bake = Arc::new(merged);
                self.pin_baked_volume(id, &bake);
                if let Some(entry) = self
                    .probe_volumes
                    .entries
                    .iter_mut()
                    .find(|entry| entry.description.id == id)
                {
                    entry.composed = vec![f32::NAN];
                    entry.compose(
                        &self.queue,
                        &self.probe_volumes.atlas,
                        &ScenarioWeights::default(),
                    );
                }
                Ok(Step::Done(BakeOutput { id, bake, bytes }))
            }
        }
    }

    fn write_bake_block(&self, context: &BakeContext, baking: u64, hidden: &[BakeOwner]) {
        let camera = Vec3::from_slice(&context.template.camera_pos[..3]);
        let mut entries: Vec<&VolumeEntry> = self.probe_volumes.shown_entries(camera);
        entries.retain(|entry| {
            let id = entry.description.id;
            id != baking && !hidden.contains(&(id, ComponentKind::LightProbeVolume))
        });
        if let Some(entry) = self.probe_volumes.baking_entry(baking) {
            entries.push(entry);
            entries.sort_by(|a, b| super::super::volume_order(&a.description, &b.description));
        }
        let volumes: Vec<_> = entries.iter().map(|entry| entry.gpu()).collect();
        let reflection = self.reflection_probes.gpu_probes_except(hidden);
        let block = LightProbesUniform::new(&reflection, &volumes);
        self.queue
            .write_buffer(&context.probe_uniform, 0, bytemuck::bytes_of(&block));
    }

    fn write_probe_data(&self, id: u64, probes: &[[f32; 4]]) {
        let Some(entry) = self.probe_volumes.baking_entry(id) else {
            return;
        };
        let rows = entry.rows;
        let mut bytes = vec![0_u8; (TILES_PER_ROW * rows) as usize * 8];
        for (index, [x, y, z, valid]) in probes.iter().enumerate() {
            let at = index * 8;
            for (channel, value) in [
                super::super::f16_signed(*x),
                super::super::f16_signed(*y),
                super::super::f16_signed(*z),
                baked_lighting::f16_bits(*valid),
            ]
            .iter()
            .enumerate()
            {
                bytes[at + channel * 2..at + channel * 2 + 2].copy_from_slice(&value.to_le_bytes());
            }
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.probe_volumes.atlas.data,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: entry.first_row,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(TILES_PER_ROW * 8),
                rows_per_image: Some(rows),
            },
            wgpu::Extent3d {
                width: TILES_PER_ROW,
                height: rows,
                depth_or_array_layers: 1,
            },
        );
    }

    fn probe_position(volume: &VolumeBake, index: u32) -> Vec3 {
        let description = &volume.description;
        let corner = description.probe_corner(description.probe_coordinate(index));
        let [x, y, z, _] = volume.probes[index as usize];
        description.position + description.rotation * (corner + Vec3::new(x, y, z))
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "render-terrain"), allow(unused_variables))]
    fn capture_probes(
        &self,
        volume: &VolumeBake,
        atlas: &CaptureAtlas,
        params_buffer: &wgpu::Buffer,
        first_row: u32,
        indices: &[u32],
        casters: &FaceCasters<'_>,
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) {
        if indices.is_empty() {
            return;
        }
        let kit = self.bake_kit.as_ref().expect("made when the bake began");
        let size = atlas.size;
        let spacing = volume.description.spacing();
        let template = &volume.context.template;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("probe_bake_capture"),
            });
        let mut params = Vec::with_capacity(indices.len());
        {
            let mut pass = begin_capture_pass(&mut encoder, &atlas.colour, &atlas.depth);
            let mut faces = Vec::with_capacity(indices.len() * 6);
            for (slot, &index) in indices.iter().enumerate() {
                let position = Self::probe_position(volume, index);
                for face in 0..6 {
                    let camera = slot * 6 + face as usize;
                    let view_proj = self.bake_face_view(&volume.context, camera, position, face);
                    faces.push((face * size, slot as u32 * size, camera, position, view_proj));
                }
                params.push(IntegrateParams {
                    tile: [
                        slot_of(first_row, index),
                        index,
                        u32::from(volume.description.sky_occlusion),
                        size,
                    ],
                    probe: position.extend(spacing.length() * 1.5).to_array(),
                    sky: [
                        template.ambient[0],
                        template.ambient[1],
                        template.ambient[2],
                        template.lighting_params[2],
                    ],
                    depth: [PROBE_NEAR, PROBE_FAR, 0.2, 50.0],
                });
            }
            let viewport = |pass: &mut wgpu::RenderPass<'_>, x: u32, y: u32| {
                pass.set_viewport(x as f32, y as f32, size as f32, size as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, size, size);
            };
            let camera = |index: usize| &volume.context.faces[index].bind_group;
            if !casters.individual.is_empty() {
                pass.set_pipeline(&kit.dynamic);
                for &(x, y, index, _, view_proj) in &faces {
                    viewport(&mut pass, x, y);
                    self.draw_bake_individual(&mut pass, camera(index), view_proj, casters);
                }
            }
            if casters.batched.active() || static_world.is_some() {
                pass.set_pipeline(&kit.static_world);
                for &(x, y, index, _, view_proj) in &faces {
                    viewport(&mut pass, x, y);
                    self.draw_bake_batched(
                        &mut pass,
                        camera(index),
                        view_proj,
                        casters,
                        static_world,
                    );
                }
            }
            #[cfg(feature = "render-terrain")]
            if let Some(scene) = terrain {
                for &(x, y, index, position, view_proj) in &faces {
                    viewport(&mut pass, x, y);
                    self.draw_bake_terrain(
                        &mut pass,
                        camera(index),
                        view_proj,
                        position,
                        kit,
                        scene,
                    );
                }
            }
        }
        self.queue
            .write_buffer(params_buffer, 0, bytemuck::cast_slice(&params));
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe_integrate_bg"),
            layout: &kit.integrate_layout,
            entries: &[
                bind::view(0, &atlas.colour),
                bind::view(1, &atlas.depth),
                bind::buffer(2, params_buffer),
                bind::view(3, &self.probe_volumes.atlas.irradiance_view),
                bind::view(4, &self.probe_volumes.atlas.visibility_view),
                bind::buffer(5, &volume.stats),
                bind::view(6, &self.camera_resources.environment_views[0]),
                bind::sampler(7, &self.camera_resources.environment_sampler),
            ],
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("probe_integrate"),
                timestamp_writes: crate::render::gpu_scopes::compute("probe_integrate"),
            });
            pass.set_pipeline(&kit.integrate);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(INTEGRATE_GROUPS, indices.len() as u32, 1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    fn bake_face_view(
        &self,
        context: &BakeContext,
        camera: usize,
        position: Vec3,
        face: u32,
    ) -> glam::Mat4 {
        let view_proj = cube_face_view_proj(position, face);
        let mut uniforms = context.template;
        uniforms.view_proj = view_proj.to_cols_array_2d();
        uniforms.camera_pos[..3].copy_from_slice(&position.to_array());
        self.queue.write_buffer(
            &context.faces[camera].buffer,
            0,
            bytemuck::bytes_of(&uniforms),
        );
        view_proj
    }

    #[allow(clippy::too_many_arguments)]
    #[cfg_attr(not(feature = "render-terrain"), allow(unused_variables))]
    fn draw_bake_face<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        context: &'a BakeContext,
        camera: usize,
        position: Vec3,
        face: u32,
        kit: &'a BakeKit,
        casters: &FaceCasters<'a>,
        static_world: Option<&'a WorldRenderBundle>,
        terrain: Option<&'a TerrainScene>,
        sky: bool,
    ) {
        let view_proj = self.bake_face_view(context, camera, position, face);
        let camera = &context.faces[camera].bind_group;
        self.draw_bake_meshes(pass, camera, view_proj, kit, casters, static_world);
        #[cfg(feature = "render-terrain")]
        if let Some(scene) = terrain {
            self.draw_bake_terrain(pass, camera, view_proj, position, kit, scene);
        }
        if sky {
            self.reflection_probes.capturer.draw_sky(pass, face);
        }
    }

    fn draw_bake_meshes<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        camera: &'a wgpu::BindGroup,
        view_proj: glam::Mat4,
        kit: &'a BakeKit,
        casters: &FaceCasters<'a>,
        static_world: Option<&'a WorldRenderBundle>,
    ) {
        pass.set_pipeline(&kit.dynamic);
        self.draw_bake_individual(pass, camera, view_proj, casters);
        pass.set_pipeline(&kit.static_world);
        self.draw_bake_batched(pass, camera, view_proj, casters, static_world);
    }

    fn draw_bake_individual(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        camera: &wgpu::BindGroup,
        view_proj: glam::Mat4,
        casters: &FaceCasters<'_>,
    ) {
        let frustum = Frustum::from_view_projection(view_proj);
        pass.set_bind_group(0, camera, &[]);
        for mesh in casters.individual {
            if !frustum.intersects(mesh.bounds()) {
                continue;
            }
            pass.set_bind_group(1, mesh.bind_group(), &[]);
            pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
            pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
        }
    }

    fn draw_bake_batched<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        camera: &'a wgpu::BindGroup,
        view_proj: glam::Mat4,
        casters: &FaceCasters<'a>,
        static_world: Option<&'a WorldRenderBundle>,
    ) {
        casters.batched.draw_groups(self, pass, camera);
        if let Some(world) = static_world {
            pass.set_bind_group(0, camera, &[]);
            pass.set_bind_group(1, &self.static_model_bg, &[]);
            world.encode_cells_in(pass, &Frustum::from_view_projection(view_proj));
        }
    }

    #[cfg(feature = "render-terrain")]
    fn draw_bake_terrain<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        camera: &'a wgpu::BindGroup,
        view_proj: glam::Mat4,
        position: Vec3,
        kit: &'a BakeKit,
        terrain: &'a TerrainScene,
    ) {
        self.draw_terrain_with(
            pass,
            terrain,
            &kit.terrain,
            camera,
            view_proj,
            position,
            PROBE_FAR,
        );
    }

    fn read_stats(
        &self,
        volume: &VolumeBake,
        read: &mut Option<Readback>,
        waits: bool,
    ) -> Result<Option<Vec<[f32; 12]>>, String> {
        let data = self.read_back(read, waits, || {
            let bytes = u64::from(volume.description.probe_count()) * 48;
            let readback = buffers::readback(&self.device, "probe_bake_stats_readback", bytes);
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("probe_bake_stats_copy"),
                });
            encoder.copy_buffer_to_buffer(&volume.stats, 0, &readback, 0, bytes);
            self.queue.submit(std::iter::once(encoder.finish()));
            vec![readback]
        })?;
        Ok(data.map(|data| {
            let values: &[f32] = bytemuck::cast_slice(&data[0]);
            values.as_chunks::<12>().0.to_vec()
        }))
    }

    fn read_back(
        &self,
        read: &mut Option<Readback>,
        waits: bool,
        copy: impl FnOnce() -> Vec<wgpu::Buffer>,
    ) -> Result<Option<Vec<Vec<u8>>>, String> {
        let waited = read.get_or_insert_with(|| {
            let buffers = copy();
            let (sender, arrivals) = std::sync::mpsc::channel();
            for buffer in &buffers {
                let sender = sender.clone();
                buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        let _ = sender.send(result);
                    });
            }
            Readback {
                buffers,
                arrived: 0,
                arrivals,
            }
        });
        let _ = self.device.poll(if waits {
            wgpu::PollType::wait_indefinitely()
        } else {
            wgpu::PollType::Poll
        });
        while let Ok(arrival) = waited.arrivals.try_recv() {
            arrival.map_err(|_| "the GPU did not hand the bake back")?;
            waited.arrived += 1;
        }
        if waited.arrived < waited.buffers.len() {
            return if waits {
                Err("the GPU did not hand the bake back".into())
            } else {
                Ok(None)
            };
        }
        let Some(done) = read.take() else {
            return Ok(None);
        };
        let data = done.buffers.iter().map(|buffer| {
            let mapped = buffer.slice(..).get_mapped_range();
            mapped
                .map(|data| data.to_vec())
                .map_err(|error| format!("{error:?}"))
        });
        data.collect::<Result<_, _>>().map(Some)
    }

    fn relocate(
        &self,
        volume: &mut VolumeBake,
        read: &mut Option<Readback>,
        waits: bool,
    ) -> Result<Option<Vec<u32>>, String> {
        let [rx, ry, rz] = volume.description.resolution;
        let Some(stats) = self.read_stats(volume, read, waits)? else {
            return Ok(None);
        };
        let spacing = volume.description.spacing();
        let nearest = spacing.min_element();
        let limit = spacing * 0.45;
        let inverse = volume.description.rotation.inverse();
        let mut moved = Vec::new();
        for (index, stat) in stats.iter().enumerate() {
            let inside = stat[0];
            let back_distance = stat[1];
            let front_distance = stat[2];
            let back = Vec3::new(stat[4], stat[5], stat[6]);
            let front = Vec3::new(stat[8], stat[9], stat[10]);
            let push = if inside > INSIDE_SHARE && back_distance < 1e8 {
                back * (back_distance + nearest * 0.1)
            } else if front_distance < nearest * 0.25 {
                -front * (nearest * 0.25 - front_distance)
            } else {
                continue;
            };
            let cell = [
                index as u32 % rx,
                index as u32 / rx % ry,
                index as u32 / (rx * ry),
            ];
            let mut push = inverse * push;
            let mut low = -limit;
            let mut high = limit;
            for axis in 0..3 {
                let last = [rx, ry, rz][axis] - 1;
                if cell[axis] == 0 {
                    push[axis] = push[axis].abs();
                    low[axis] = 0.0;
                } else if cell[axis] == last {
                    push[axis] = -push[axis].abs();
                    high[axis] = 0.0;
                }
            }
            let probe = &mut volume.probes[index];
            let offset = (Vec3::new(probe[0], probe[1], probe[2]) + push).clamp(low, high);
            if offset.distance(Vec3::new(probe[0], probe[1], probe[2])) > 1e-3 {
                probe[0] = offset.x;
                probe[1] = offset.y;
                probe[2] = offset.z;
                moved.push(index as u32);
            } else if inside > INSIDE_SHARE {
                probe[3] = 0.0;
            }
        }
        self.write_probe_data(volume.description.id, &volume.probes);
        Ok(Some(moved))
    }

    fn finish_relocation(
        &self,
        volume: &mut VolumeBake,
        read: &mut Option<Readback>,
        waits: bool,
    ) -> Result<bool, String> {
        let Some(stats) = self.read_stats(volume, read, waits)? else {
            return Ok(false);
        };
        for (probe, stat) in volume.probes.iter_mut().zip(&stats) {
            if stat[0] > INSIDE_SHARE {
                probe[3] = 0.0;
            }
        }
        self.write_probe_data(volume.description.id, &volume.probes);
        Ok(true)
    }

    fn read_volume_bake(
        &self,
        volume: &VolumeBake,
        first_row: u32,
        inputs: u64,
        quality: BakeQuality,
        read: &mut Option<Readback>,
        waits: bool,
    ) -> Result<Option<ProbeGridBake>, String> {
        let description = &volume.description;
        let count = description.probe_count() as usize;
        let rows = rows_for(count as u32);
        let copy = |texture: &wgpu::Texture, tile: u32| {
            let width = TILES_PER_ROW * tile;
            let height = rows * tile;
            let bytes_per_row = width * 8;
            let readback = buffers::readback(
                &self.device,
                "probe_bake_atlas_readback",
                u64::from(bytes_per_row * height),
            );
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("probe_bake_atlas_copy"),
                });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: first_row * tile,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            self.queue.submit(std::iter::once(encoder.finish()));
            readback
        };
        let atlas = &self.probe_volumes.atlas;
        let data = self.read_back(read, waits, || {
            vec![
                copy(&atlas.irradiance, IRRADIANCE_TILE),
                copy(&atlas.visibility, VISIBILITY_TILE),
            ]
        })?;
        let Some([irradiance_bytes, visibility_bytes]) = data.as_deref() else {
            return Ok(None);
        };
        let half = |bytes: &[u8], at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let mut grid = ProbeGridBake::empty(description.resolution, description.size.to_array());
        grid.inputs = inputs;
        grid.quality = quality;
        grid.bounces = description.bounces;
        grid.probes = volume.probes.clone();
        for probe in 0..count {
            let column = probe % TILES_PER_ROW as usize;
            let row = probe / TILES_PER_ROW as usize;
            for (tile, interior, bytes) in [
                (IRRADIANCE_TILE, IRRADIANCE_INTERIOR, irradiance_bytes),
                (VISIBILITY_TILE, VISIBILITY_INTERIOR, visibility_bytes),
            ] {
                let width = (TILES_PER_ROW * tile) as usize;
                for y in 0..interior {
                    for x in 0..interior {
                        let px = column * tile as usize + 1 + x as usize;
                        let py = row * tile as usize + 1 + y as usize;
                        let at = (py * width + px) * 8;
                        let texel = (y * interior + x) as usize;
                        if interior == IRRADIANCE_INTERIOR {
                            grid.irradiance[probe * (interior * interior) as usize + texel] = [
                                half(bytes, at),
                                half(bytes, at + 2),
                                half(bytes, at + 4),
                                half(bytes, at + 6),
                            ];
                        } else {
                            grid.visibility[probe * (interior * interior) as usize + texel] =
                                [half(bytes, at), half(bytes, at + 2)];
                        }
                    }
                }
            }
        }
        Ok(Some(grid))
    }

    fn bake_reflection_step(
        &mut self,
        probe: &mut ReflectionBakeState,
        hidden: &[BakeOwner],
        casters: &FaceCasters<'_>,
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
        budget: &mut u32,
    ) -> bool {
        if self.world_bind_generation.get() != probe.context.bound_generation {
            probe.context.bind(self);
        }
        self.write_bake_block(&probe.context, u64::MAX, hidden);
        let kit = self.bake_kit.as_ref().expect("made when the bake began");
        let cube = self.reflection_probes.bake_cube(&self.device);
        while probe.face < 6 && *budget > 0 {
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("reflection_bake_face"),
                });
            {
                let mut pass = begin_capture_pass(&mut encoder, &cube.fine, &cube.depth);
                self.draw_bake_face(
                    &mut pass,
                    &probe.context,
                    probe.face as usize,
                    probe.description.position,
                    probe.face,
                    kit,
                    casters,
                    static_world,
                    terrain,
                    true,
                );
            }
            cube.resolve_face(&mut encoder, probe.face);
            self.queue.submit(std::iter::once(encoder.finish()));
            probe.face += 1;
            *budget = budget.saturating_sub(1);
        }
        if probe.face < 6 {
            return false;
        }
        self.reflection_probes
            .filter_bake(&self.device, &self.queue);
        true
    }

    fn read_reflection_bake(
        &self,
        inputs: u64,
        quality: BakeQuality,
        read: &mut Option<Readback>,
        waits: bool,
    ) -> Result<Option<ReflectionBake>, String> {
        let cube = self.reflection_probes.bake_cube(&self.device);
        let size = cube.texture.width();
        let levels = cube.texture.mip_level_count();
        let row = |level: u32| {
            let edge = (size >> level).max(1);
            (edge, (edge * 8).div_ceil(256) * 256)
        };
        let copy = |level: u32| {
            let (edge, bytes_per_row) = row(level);
            let readback = buffers::readback(
                &self.device,
                "reflection_bake_readback",
                u64::from(bytes_per_row * edge * 6),
            );
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("reflection_bake_copy"),
                });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &cube.texture,
                    mip_level: level,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bytes_per_row),
                        rows_per_image: Some(edge),
                    },
                },
                wgpu::Extent3d {
                    width: edge,
                    height: edge,
                    depth_or_array_layers: 6,
                },
            );
            self.queue.submit(std::iter::once(encoder.finish()));
            readback
        };
        let data = self.read_back(read, waits, || (0..levels).map(copy).collect())?;
        let Some(data) = data else {
            return Ok(None);
        };
        let mut mips = Vec::with_capacity(levels as usize);
        for (level, data) in (0..levels).zip(&data) {
            let (edge, bytes_per_row) = row(level);
            let half = |at: usize| f16_value(u16::from_le_bytes([data[at], data[at + 1]]));
            let mut texels = Vec::with_capacity((edge * edge * 6) as usize);
            for face in 0..6 {
                for y in 0..edge {
                    for x in 0..edge {
                        let at = ((face * edge + y) * bytes_per_row + x * 8) as usize;
                        texels.push(rgb9e5([half(at), half(at + 2), half(at + 4)]));
                    }
                }
            }
            mips.push(texels);
        }
        Ok(Some(ReflectionBake {
            inputs,
            quality,
            size,
            mips,
            scenarios: Vec::new(),
        }))
    }
}

fn scenario_reaches_probe(lights: &[(Vec3, f32)], position: Vec3, spacing: f32) -> bool {
    lights
        .iter()
        .any(|(light, range)| light.distance(position) <= range * 2.0 + spacing)
}

fn pass_probes(
    volume: &ProbeVolumeDescription,
    lights: &[(Vec3, f32)],
    probes: &[[f32; 4]],
) -> Vec<u32> {
    let count = volume.probe_count();
    if lights.is_empty() {
        return (0..count).collect();
    }
    let spacing = volume.spacing().length();
    (0..count)
        .filter(|&index| {
            let corner = volume.probe_corner(volume.probe_coordinate(index));
            let [x, y, z, valid] = probes
                .get(index as usize)
                .copied()
                .unwrap_or([0.0, 0.0, 0.0, 1.0]);
            let position = volume.position + volume.rotation * (corner + Vec3::new(x, y, z));
            valid > 0.0 && scenario_reaches_probe(lights, position, spacing)
        })
        .collect()
}
