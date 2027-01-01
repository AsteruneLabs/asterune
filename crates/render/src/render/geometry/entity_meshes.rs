use std::num::NonZeroU64;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use asterune_runtime::entities::storage::{ChunkView, ComponentId, QueryState};
use asterune_runtime::entities::{Entities, MeshAsset};
use bytemuck::{Pod, Zeroable};
use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::render::constants::SHADOW_CASCADES;
use crate::render::geometry::bundle::StaticInstance;
use crate::render::geometry::impostors::ENTITY_IMPOSTOR_SLOTS;
use crate::render::geometry::mesh::Geometry;
use crate::render::geometry::mesh::{GpuMesh, SurfaceBinding};
use crate::render::geometry::mesh_lod::EntityLevel;
use crate::render::gfx::pipeline_cache;
use crate::render::materials::material_variants::with_variant;
use crate::render::scene::{BoundingSphere, Frustum};
use crate::render::shaders::Wgsl;
use crate::render::world_variants::DrawNeeds;
use crate::render::{bind, buffers, layout};

const SHADER: Wgsl = Wgsl::new(|| wgsl!("entity_cull"));

const WORDS_PER_SLOT: u64 = 13;
const PREVIOUS_WORDS_PER_SLOT: u64 = 5;
const INSTANCE_BYTES: u64 = std::mem::size_of::<StaticInstance>() as u64;
const MATRIX_BYTES: u64 = 64;
const MAX_VISIBLE: u32 = 1 << 21;
const COARSE_RADII: f32 = 40.0;
const WIND: [f32; 2] = [0.8, 0.6];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct FrameUniform {
    planes: [[f32; 4]; 6],
    eye: [f32; 4],
    shadow: [f32; 4],
    counts: [u32; 4],
    wind: [f32; 4],
    limits: [f32; 4],
    cascades: [[[f32; 4]; 4]; SHADOW_CASCADES],
    fits: [[f32; 4]; SHADOW_CASCADES],
    casters: [f32; 4],
}

const LEAST_CASTERS: u64 = 1 << 18;

const LISTS: u64 = 1 + SHADOW_CASCADES as u64;

#[derive(Clone, Copy)]
pub(crate) struct CasterMaps {
    pub(crate) distance: f32,
    pub(crate) resolution: f32,
    pub(crate) cascades: [[[f32; 4]; 4]; SHADOW_CASCADES],
    pub(crate) blend: [[f32; 4]; SHADOW_CASCADES],
}

impl CasterMaps {
    fn fits(&self) -> [[f32; 4]; SHADOW_CASCADES] {
        std::array::from_fn(|cascade| {
            let across = glam::Mat4::from_cols_array_2d(&self.cascades[cascade]).row(0);
            let [x, y, scale, _] = self.blend[cascade];
            [x, y, scale, across.truncate().length()]
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct DrawRow {
    color: [f32; 4],
    size: [f32; 4],
    params: [f32; 4],
    part_meta: [u32; 4],
    shape: [u32; 4],
    offset: [f32; 4],
    rotation: [f32; 4],
    extra: [f32; 4],
}

struct Slots {
    start: u32,
    capacity: u32,
    len: u32,
    position_tick: u64,
    rotation_tick: u64,
    scale_tick: u64,
    mesh_tick: u64,
    tint_tick: u64,
    lod_tick: u64,
    wind_tick: u64,
    frame: u64,
    shadow: Option<ChunkShadow>,
    bounds: Option<ChunkBounds>,
}

#[derive(Clone, Copy)]
struct ChunkBounds {
    bounds: BoundingSphere,
    casts_shadow: bool,
}

#[derive(Clone, Copy)]
struct ChunkShadow {
    bounds: BoundingSphere,
    seen_to: f32,
    reach: f32,
}

impl ChunkShadow {
    fn round(&self, eye: glam::Vec3, distance: f32) -> Option<BoundingSphere> {
        let around = BoundingSphere {
            center: eye,
            radius: self.seen_to.min(distance) + self.reach * 2.0,
        };
        around.shared_with(self.bounds)
    }
}

#[derive(Clone, Copy)]
struct Upload {
    start: u32,
    capacity: u32,
    rows: u32,
    position_changed: bool,
    rotation_changed: bool,
    scale_changed: bool,
    mesh: bool,
    tint: bool,
    lod: bool,
    wind: bool,
    fresh: bool,
    position: usize,
    rotation: usize,
    scale: usize,
    asset: usize,
    color: usize,
    cull: usize,
    stiffness: usize,
    phase: usize,
}

struct Draw {
    geometry: Rc<Geometry>,
    depth_geometry: Option<Rc<Geometry>>,
    needs_solid: DrawNeeds,
    needs_masked: DrawNeeds,
    row: DrawRow,
    casts_shadow: bool,
    impostor: bool,
    fades: bool,
    of: (u32, u32),
    worn: Option<DrawnMaps>,
}

struct DrawnMaps {
    key: u64,
    group: wgpu::BindGroup,
    _maps: Rc<SurfaceBinding>,
}

#[derive(Clone)]
pub struct EntityWorn {
    pub handle: u32,
    pub part: u32,
    pub maps: Rc<SurfaceBinding>,
    pub material_slot: u32,
    pub color: [f32; 3],
}

struct Pictured {
    handle: u32,
    slot: u32,
    parts: Vec<PicturedPart>,
    center: glam::Vec3,
    extent: glam::Vec2,
    worn: Vec<Option<EntityWorn>>,
    taken: Option<Vec<Option<u64>>>,
}

struct PicturedPart {
    geometry: Rc<Geometry>,
    model: glam::Mat4,
    color: [f32; 3],
    material: u8,
}

const FINEST_PIXELS: f32 = 1.5;

fn level_begins(level: usize, finest: Option<f32>, stretch: glam::Vec3) -> f32 {
    match (level, finest) {
        (0, _) => 0.0,
        (_, Some(finest)) => -finest * stretch.max_element() / FINEST_PIXELS,
        _ => COARSE_RADII * (1u32 << (level - 1)) as f32,
    }
}

struct Gpu {
    capacity: u32,
    visible: u32,
    casters: u32,
    ranges_capacity: u32,
    draws_capacity: u32,
    data: wgpu::Buffer,
    previous_data: wgpu::Buffer,
    ranges: wgpu::Buffer,
    assets: wgpu::Buffer,
    counters: wgpu::Buffer,
    instances: wgpu::Buffer,
    previous: wgpu::Buffer,
    shadow_instances: wgpu::Buffer,
    indirect: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct EntityDrawStats {
    pub chunks: usize,
    pub chunks_uploaded: usize,
    pub bytes_uploaded: u64,
    pub meshes: usize,
}

#[derive(Clone)]
pub(crate) struct EntityCullPipelines {
    layout: wgpu::BindGroupLayout,
    count: wgpu::ComputePipeline,
    prefix: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
}

pub(crate) struct EntityMeshes {
    pipelines: EntityCullPipelines,
    depth_cube: Rc<Geometry>,
    uniform: wgpu::Buffer,
    gpu: Option<Gpu>,
    world: u64,
    query: Option<QueryState>,
    ids: Option<(ComponentId, ComponentId, ComponentId)>,
    slots: FxHashMap<(u32, u32), Slots>,
    free: FxHashMap<u32, Vec<u32>>,
    top: u32,
    frame: u64,
    ranges: Vec<[u32; 2]>,
    chunk_bounds: Vec<Option<ChunkBounds>>,
    visible_ranges: std::cell::RefCell<Vec<[u32; 2]>>,
    uploads: Vec<Upload>,
    copies: Vec<(u64, u64)>,
    draws: Vec<Draw>,
    handles: Vec<[u32; 2]>,
    draws_dirty: bool,
    mesh_revision: u64,
    handle_radius: Vec<f32>,
    shadow_reach: Vec<[f32; 2]>,
    shadow_dirty: bool,
    bounds_dirty: bool,
    shadow_bounds_wanted: std::cell::Cell<bool>,
    has_lod_range: bool,
    parts_most: u32,
    blend_levels: bool,
    pictured: Vec<Pictured>,
    impostors: bool,
    stats: EntityDrawStats,
    clock: asterune_platform::time::Instant,
    game_time: Option<f32>,
    wind_time: std::cell::Cell<(f32, f32)>,
    staging: Vec<Staging>,
    visited: Vec<ChunkSnapshot>,
    jobs: Vec<Job>,
    job_uploads: Vec<Upload>,
    picked: Vec<Upload>,
    draw_rows: Vec<DrawRow>,
}

impl EntityCullPipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("entity_cull_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                layout::storage(2, compute),
                layout::storage(3, compute),
                layout::storage(4, compute),
                layout::storage_mut(5, compute),
                layout::storage_mut(6, compute),
                layout::storage_mut(7, compute),
                layout::storage_mut(8, compute),
                layout::storage_mut(9, compute),
            ],
        });
        let shader = crate::render::builtin_shaders::module(device, "entity_cull", SHADER);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("entity_cull"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        Self {
            count: pipeline("cull_count"),
            prefix: pipeline("prefix"),
            write: pipeline("cull_write"),
            layout,
        }
    }
}

impl EntityMeshes {
    pub(crate) fn supported(device: &wgpu::Device, adapter_ok: bool) -> bool {
        adapter_ok && device.limits().max_storage_buffers_per_shader_stage >= 9
    }

    pub(crate) fn new(device: &wgpu::Device, pipelines: EntityCullPipelines) -> Self {
        let uniform = buffers::uniform(
            device,
            "entity_cull_frame",
            std::mem::size_of::<FrameUniform>() as u64,
        );
        let (cube_verts, cube_indices) = crate::mesh::cuboid_depth(glam::Vec3::ONE);
        let depth_cube = Geometry::from_device(device, &cube_verts, &cube_indices);
        Self {
            pipelines,
            depth_cube,
            uniform,
            gpu: None,
            world: 0,
            query: None,
            ids: None,
            slots: FxHashMap::default(),
            free: FxHashMap::default(),
            top: 0,
            frame: 0,
            ranges: Vec::new(),
            chunk_bounds: Vec::new(),
            visible_ranges: std::cell::RefCell::new(Vec::new()),
            uploads: Vec::new(),
            copies: Vec::new(),
            draws: Vec::new(),
            handles: Vec::new(),
            draws_dirty: true,
            mesh_revision: u64::MAX,
            handle_radius: Vec::new(),
            shadow_reach: Vec::new(),
            shadow_dirty: true,
            bounds_dirty: true,
            shadow_bounds_wanted: std::cell::Cell::new(true),
            has_lod_range: false,
            parts_most: 1,
            blend_levels: false,
            pictured: Vec::new(),
            impostors: false,
            stats: EntityDrawStats::default(),
            clock: asterune_platform::time::Instant::now(),
            game_time: None,
            wind_time: std::cell::Cell::new((0.0, 0.0)),
            staging: Vec::new(),
            visited: Vec::new(),
            jobs: Vec::new(),
            job_uploads: Vec::new(),
            picked: Vec::new(),
            draw_rows: Vec::new(),
        }
    }

    pub(crate) fn stats(&self) -> EntityDrawStats {
        self.stats
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.ranges.is_empty() || self.draws.is_empty()
    }

    pub(crate) fn set_shadow_bounds_wanted(&self, wanted: bool) {
        self.shadow_bounds_wanted.set(wanted);
    }

    pub(crate) fn shadow_bounds_known(&self) -> bool {
        !self.shadow_dirty
    }

    pub(crate) fn shadow_bounds(
        &self,
        eye: glam::Vec3,
        distance: f32,
    ) -> impl Iterator<Item = BoundingSphere> + '_ {
        self.slots
            .values()
            .filter_map(move |slots| slots.shadow?.round(eye, distance))
    }

    fn reset(&mut self) {
        self.slots.clear();
        self.free.clear();
        self.top = 0;
    }

    fn allocate(&mut self, capacity: u32) -> u32 {
        if let Some(start) = self.free.get_mut(&capacity).and_then(Vec::pop) {
            return start;
        }
        let start = self.top;
        self.top += capacity;
        start
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        entities: &Entities,
        mut geometry: impl FnMut(&MeshAsset, usize) -> Vec<EntityLevel>,
    ) {
        let world = entities.world();
        let ids = entities.ids();
        if self.world != world_id(entities) {
            self.world = world_id(entities);
            self.query = None;
            self.reset();
            self.mesh_revision = u64::MAX;
        }
        if self.mesh_revision != entities.meshes().revision() {
            self.mesh_revision = entities.meshes().revision();
            self.build_draws(entities, &mut geometry);
        }
        let mut query = self.query.take().unwrap_or_else(|| {
            world.read_query(
                &[ids.transform, ids.mesh],
                &[ids.renderable, ids.lod_range, ids.wind],
            )
        });
        self.ids = Some((ids.transform, ids.mesh, ids.renderable));
        let fields = entities.fields();
        let mut visited = std::mem::take(&mut self.visited);
        for _ in 0..2 {
            self.frame += 1;
            let frame = self.frame;
            self.ranges.clear();
            self.chunk_bounds.clear();
            self.uploads.clear();
            visited.clear();
            query.for_each_chunk_ref(world, |chunk| visited.push(snapshot(&chunk, &fields, &ids)));
            self.has_lod_range = visited.iter().any(|c| c.cull != 0);
            let shadow_wanted = self.shadow_bounds_wanted.get();
            let shadow_dirty = self.shadow_dirty;
            let bounds_dirty = self.bounds_dirty;
            let slots_ref = &self.slots;
            let handle_radius = &self.handle_radius;
            let shadow_reach = &self.shadow_reach;
            let needs_recompute: Vec<bool> = visited
                .iter()
                .map(|chunk| match slots_ref.get(&chunk.key) {
                    None => true,
                    Some(slots) => {
                        bounds_dirty
                            || (shadow_wanted && shadow_dirty)
                            || slots.len != chunk.len
                            || chunk.position_tick > slots.position_tick
                            || chunk.scale_tick > slots.scale_tick
                            || chunk.mesh_tick > slots.mesh_tick
                            || chunk.wind_tick > slots.wind_tick
                    }
                })
                .collect();
            let any_recompute = needs_recompute.iter().any(|&r| r);
            if any_recompute {
                let computed: Vec<(Option<ChunkBounds>, Option<ChunkShadow>)> = if visited.len() > 8
                {
                    asterune_runtime::entities::pool().install(|| {
                        visited
                            .par_iter()
                            .zip(needs_recompute.par_iter())
                            .map(|(chunk, &recompute)| {
                                if recompute {
                                    chunk_bounds_and_shadow(
                                        chunk,
                                        handle_radius,
                                        shadow_reach,
                                        shadow_wanted,
                                    )
                                } else {
                                    (None, None)
                                }
                            })
                            .collect()
                    })
                } else {
                    visited
                        .iter()
                        .zip(needs_recompute.iter())
                        .map(|(chunk, &recompute)| {
                            if recompute {
                                chunk_bounds_and_shadow(
                                    chunk,
                                    handle_radius,
                                    shadow_reach,
                                    shadow_wanted,
                                )
                            } else {
                                (None, None)
                            }
                        })
                        .collect()
                };
                for ((seen, (bounds, shadow)), recomputed) in
                    visited.drain(..).zip(computed).zip(needs_recompute)
                {
                    self.track(
                        seen,
                        frame,
                        recomputed.then_some(bounds),
                        (recomputed && shadow_wanted).then_some(shadow),
                    );
                }
            } else {
                for seen in visited.drain(..) {
                    self.track(seen, frame, None, None);
                }
            }
            self.bounds_dirty = false;
            self.shadow_dirty = !shadow_wanted;
            let free = &mut self.free;
            self.slots.retain(|_, slots| {
                let kept = slots.frame == frame;
                if !kept {
                    free.entry(slots.capacity).or_default().push(slots.start);
                }
                kept
            });
            if self.ensure_gpu(device, entities) {
                break;
            }
            self.reset();
        }
        self.visited = visited;
        self.query = Some(query);
        self.upload(device, queue);
        self.write_draws(queue);
    }

    fn build_draws(
        &mut self,
        entities: &Entities,
        geometry: &mut impl FnMut(&MeshAsset, usize) -> Vec<EntityLevel>,
    ) {
        use asterune_runtime::entities::MeshSource;
        self.draws.clear();
        self.handles.clear();
        self.pictured.clear();
        self.handle_radius.clear();
        self.shadow_reach.clear();
        self.shadow_dirty = true;
        self.bounds_dirty = true;
        self.impostors = false;
        self.parts_most = 1;
        let mut next_slot = 0u32;
        for (_, asset) in entities.meshes().iter() {
            self.handle_radius.push(asset.radius());
            self.shadow_reach.push([
                if asset.casts_shadow {
                    asset.radius()
                } else {
                    0.0
                },
                if asset.shadow_distance > 0.0 {
                    asset.shadow_distance
                } else {
                    f32::INFINITY
                },
            ]);
            let parts: Vec<(glam::Vec3, [f32; 3], glam::Vec3, glam::Quat, bool)> =
                match &asset.source {
                    MeshSource::Parts(parts) => parts
                        .iter()
                        .map(|p| (p.size, p.color, p.offset, p.rotation, p.sways))
                        .collect(),
                    _ => vec![(
                        asset.size,
                        asset.color,
                        glam::Vec3::ZERO,
                        glam::Quat::IDENTITY,
                        false,
                    )],
                };
            let stretch = |index: usize, size: glam::Vec3| {
                asset
                    .part_geometry(index)
                    .map_or(size, |geometry| geometry.scale_for(size))
            };
            let material_of = |index: usize| match &asset.source {
                MeshSource::Parts(parts) => parts
                    .get(index)
                    .and_then(|part| part.material)
                    .unwrap_or(asset.material),
                _ => asset.material,
            };
            let mut overlapping = parts.len() as u32;
            let first = self.draws.len() as u32;
            let slot =
                (asset.impostor_distance > 0.0 && next_slot < ENTITY_IMPOSTOR_SLOTS).then(|| {
                    next_slot += 1;
                    next_slot - 1
                });
            let impostor_distance = if slot.is_some() {
                asset.impostor_distance
            } else {
                0.0
            };
            let mut pictured: Vec<PicturedPart> = Vec::new();
            for (index, &(world_size, color, offset, rotation, sways)) in parts.iter().enumerate() {
                let size = stretch(index, world_size);
                let levels = geometry(asset, index);
                let fades =
                    asset.cull_distance > 0.0 || levels.len() > 1 || impostor_distance > 0.0;
                overlapping += u32::from(levels.len() > 1);
                let begins: Vec<f32> = levels
                    .iter()
                    .enumerate()
                    .map(|(lod, level)| level_begins(lod, level.finest, size))
                    .collect();
                for (lod, level) in levels.into_iter().enumerate() {
                    let geometry = level.geometry;
                    let template = StaticInstance::part(
                        glam::Mat4::from_scale(size),
                        [color[0], color[1], color[2], 1.0],
                        material_of(index),
                        "",
                        [0; 6],
                        0.0,
                    )
                    .with_extent(geometry.local_extent());
                    if lod == 0 && slot.is_some() {
                        pictured.push(PicturedPart {
                            geometry: Rc::clone(&geometry),
                            model: glam::Mat4::from_scale_rotation_translation(
                                size, rotation, offset,
                            ),
                            color,
                            material: material_of(index),
                        });
                    }
                    let row = DrawRow {
                        color: [color[0], color[1], color[2], asset.cull_distance],
                        size: [size.x, size.y, size.z, asset.radius()],
                        params: template.part_params(),
                        part_meta: template.part_meta,
                        shape: [geometry.index_count, u32::from(asset.casts_shadow), 0, 0],
                        offset: [offset.x, offset.y, offset.z, if sways { 1.0 } else { 0.0 }],
                        rotation: rotation.to_array(),
                        extra: [
                            asset.shadow_distance,
                            impostor_distance,
                            begins[lod],
                            begins.get(lod + 1).copied().unwrap_or(0.0),
                        ],
                    };
                    let needs_solid = DrawNeeds::of_meta(template.part_meta);
                    let mut needs_masked = needs_solid.clone();
                    needs_masked.alpha_mask = true;
                    let is_unit_block = matches!(
                        asset.source,
                        MeshSource::Shape(asterune_runtime::instance::object::Shape::Block)
                    ) && geometry.index_count == self.depth_cube.index_count
                        && !needs_solid.alpha_mask;
                    let depth_geometry = is_unit_block.then(|| Rc::clone(&self.depth_cube));
                    self.draws.push(Draw {
                        geometry,
                        depth_geometry,
                        needs_solid,
                        needs_masked,
                        row,
                        casts_shadow: asset.casts_shadow,
                        impostor: false,
                        fades,
                        of: (self.handles.len() as u32, index as u32),
                        worn: None,
                    });
                }
            }
            let with_card = parts.len() as u32 + u32::from(slot.is_some());
            self.parts_most = self.parts_most.max(overlapping.max(with_card));
            if let Some(slot) = slot {
                let spheres: Vec<(glam::Vec3, f32)> = parts
                    .iter()
                    .map(|&(size, _, offset, _, _)| (offset, size.length() * 0.5))
                    .collect();
                let (low, high) = spheres.iter().fold(
                    (
                        glam::Vec3::splat(f32::INFINITY),
                        glam::Vec3::splat(f32::NEG_INFINITY),
                    ),
                    |(low, high), &(c, r)| (low.min(c - r), high.max(c + r)),
                );
                let center = (low + high) * 0.5;
                let extent = crate::render::impostor_extent(
                    center,
                    pictured
                        .iter()
                        .flat_map(|part| part.geometry.corners(part.model)),
                );
                let geometry = Rc::clone(&pictured[0].geometry);
                self.draws.push(Draw {
                    geometry,
                    depth_geometry: None,
                    needs_solid: DrawNeeds::default(),
                    needs_masked: DrawNeeds {
                        alpha_mask: true,
                        ..DrawNeeds::default()
                    },
                    row: DrawRow {
                        color: [1.0, 1.0, 1.0, asset.cull_distance],
                        size: [extent.x, extent.y, 0.0, asset.radius()],
                        params: [0.0; 4],
                        part_meta: [0; 4],
                        shape: [4, 0, 1, slot],
                        offset: [center.x, center.y, center.z, 0.0],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        extra: [0.0, impostor_distance, 0.0, 0.0],
                    },
                    casts_shadow: false,
                    impostor: true,
                    fades: true,
                    of: (self.handles.len() as u32, 0),
                    worn: None,
                });
                self.pictured.push(Pictured {
                    handle: self.handles.len() as u32,
                    slot,
                    worn: vec![None; pictured.len()],
                    parts: pictured,
                    center,
                    extent,
                    taken: None,
                });
                self.impostors = true;
            }
            self.handles.push([first, self.draws.len() as u32 - first]);
        }
        self.draws_dirty = true;
    }

    fn track(
        &mut self,
        chunk: ChunkSnapshot,
        frame: u64,
        recomputed_bounds: Option<Option<ChunkBounds>>,
        recomputed_shadow: Option<Option<ChunkShadow>>,
    ) {
        let fresh = !self.slots.contains_key(&chunk.key);
        if fresh {
            let start = self.allocate(chunk.capacity);
            self.slots.insert(
                chunk.key,
                Slots {
                    start,
                    capacity: chunk.capacity,
                    len: 0,
                    position_tick: 0,
                    rotation_tick: 0,
                    scale_tick: 0,
                    mesh_tick: 0,
                    tint_tick: 0,
                    lod_tick: 0,
                    wind_tick: 0,
                    frame,
                    shadow: None,
                    bounds: None,
                },
            );
        }
        let slots = self.slots.get_mut(&chunk.key).expect("made above");
        slots.frame = frame;
        let resized = slots.len != chunk.len;
        let position = fresh || resized || chunk.position_tick > slots.position_tick;
        let rotation = fresh || resized || chunk.rotation_tick > slots.rotation_tick;
        let scale = fresh || resized || chunk.scale_tick > slots.scale_tick;
        let mesh = fresh || resized || chunk.mesh_tick > slots.mesh_tick;
        let tint = fresh || resized || chunk.tint_tick > slots.tint_tick;
        let lod = fresh || resized || chunk.lod_tick > slots.lod_tick;
        let wind = fresh || resized || chunk.wind_tick > slots.wind_tick;
        slots.len = chunk.len;
        slots.position_tick = chunk.position_tick;
        slots.rotation_tick = chunk.rotation_tick;
        slots.scale_tick = chunk.scale_tick;
        slots.mesh_tick = chunk.mesh_tick;
        slots.tint_tick = chunk.tint_tick;
        slots.lod_tick = chunk.lod_tick;
        slots.wind_tick = chunk.wind_tick;
        if let Some(bounds) = recomputed_bounds {
            slots.bounds = bounds;
        }
        if let Some(shadow) = recomputed_shadow {
            slots.shadow = shadow;
        }
        self.ranges.push([slots.start, chunk.len]);
        self.chunk_bounds.push(slots.bounds);
        if position || rotation || scale || mesh || tint || lod || wind {
            self.uploads.push(Upload {
                start: slots.start,
                capacity: slots.capacity,
                rows: chunk.len,
                position_changed: position,
                rotation_changed: rotation,
                scale_changed: scale,
                mesh,
                tint,
                lod,
                wind,
                fresh,
                position: chunk.position,
                rotation: chunk.rotation,
                scale: chunk.scale,
                asset: chunk.asset,
                color: chunk.color,
                cull: chunk.cull,
                stiffness: chunk.stiffness,
                phase: chunk.phase,
            });
        }
    }

    fn ensure_gpu(&mut self, device: &wgpu::Device, entities: &Entities) -> bool {
        let slots = self.top.max(1);
        let ranges = (self.ranges.len() + self.handles.len()).max(1) as u32;
        let assets = self.draws.len().max(1) as u32;
        let limit = u64::from(MAX_VISIBLE)
            .min(device.limits().max_storage_buffer_binding_size / INSTANCE_BYTES);
        let wanted = entities.len() as u64 * u64::from(self.parts_most);
        self.blend_levels = wanted <= limit;
        let visible = buffers::with_room(wanted).clamp(4096, limit) as u32;
        if let Some(gpu) = &self.gpu
            && gpu.capacity >= slots
        {
            if gpu.visible >= visible
                && gpu.ranges_capacity >= ranges
                && gpu.draws_capacity >= assets
            {
                return true;
            }
            self.draws_dirty = true;
            let keep = (gpu.data.clone(), gpu.previous_data.clone());
            let (capacity, visible) = (gpu.capacity, visible.max(gpu.visible));
            self.gpu = Some(self.make_gpu(device, capacity, visible, ranges, assets, Some(keep)));
            return true;
        }
        let capacity = slots.next_power_of_two().max(1 << 14);
        self.gpu = Some(self.make_gpu(device, capacity, visible, ranges, assets, None));
        self.draws_dirty = true;
        self.uploads.iter().filter(|u| u.fresh).count() == self.ranges.len()
    }

    fn make_gpu(
        &self,
        device: &wgpu::Device,
        capacity: u32,
        visible: u32,
        ranges: u32,
        assets: u32,
        keep: Option<(wgpu::Buffer, wgpu::Buffer)>,
    ) -> Gpu {
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(16),
                usage,
                mapped_at_creation: false,
            })
        };
        let n = u64::from(capacity);
        let (data, previous_data) = keep.unwrap_or_else(|| {
            (
                buffer(
                    "entity_data",
                    n * WORDS_PER_SLOT * 4,
                    storage | wgpu::BufferUsages::COPY_SRC,
                ),
                buffer(
                    "entity_previous_data",
                    n * PREVIOUS_WORDS_PER_SLOT * 4,
                    storage,
                ),
            )
        });
        let ranges_capacity = ranges.next_power_of_two().max(256);
        let draws_capacity = assets.next_power_of_two().max(16);
        let ranges_buffer = buffer("entity_ranges", u64::from(ranges_capacity) * 8, storage);
        let assets_buffer = buffer(
            "entity_draws",
            u64::from(draws_capacity) * std::mem::size_of::<DrawRow>() as u64,
            storage,
        );
        let counters = buffer(
            "entity_counters",
            u64::from(draws_capacity) * LISTS * 8,
            storage,
        );
        let vertex = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX;
        let instances = buffer(
            "entity_instances",
            u64::from(visible) * INSTANCE_BYTES,
            vertex,
        );
        let previous = buffer("entity_previous", u64::from(visible) * MATRIX_BYTES, vertex);
        let casters = (u64::from(visible) * SHADOW_CASCADES as u64)
            .min(LEAST_CASTERS.max(u64::from(visible) * 3 / 2))
            .min(device.limits().max_storage_buffer_binding_size / INSTANCE_BYTES);
        let shadow_instances = buffer("entity_shadow_instances", casters * INSTANCE_BYTES, vertex);
        let indirect = buffer(
            "entity_indirect",
            u64::from(draws_capacity) * LISTS * 20,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
        );
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("entity_cull"),
            layout: &self.pipelines.layout,
            entries: &[
                bind::buffer(0, &self.uniform),
                bind::buffer(1, &ranges_buffer),
                bind::buffer(2, &data),
                bind::buffer(3, &previous_data),
                bind::buffer(4, &assets_buffer),
                bind::buffer(5, &counters),
                bind::buffer(6, &instances),
                bind::buffer(7, &previous),
                bind::buffer(8, &shadow_instances),
                bind::buffer(9, &indirect),
            ],
        });
        Gpu {
            capacity,
            visible,
            casters: casters as u32,
            ranges_capacity,
            draws_capacity,
            data,
            previous_data,
            ranges: ranges_buffer,
            assets: assets_buffer,
            counters,
            instances,
            previous,
            shadow_instances,
            indirect,
            bind_group,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        self.copies.clear();
        self.jobs.clear();
        self.job_uploads.clear();
        let n = u64::from(gpu.capacity);
        self.uploads.sort_unstable_by_key(|u| u.start);
        type Pick = fn(&Upload) -> bool;
        let columns: [(u64, u64, Pick, Source, Option<f32>, Encode); 8] = [
            (
                12,
                0,
                |u| u.position_changed,
                |u| u.position,
                None,
                Encode::Copy,
            ),
            (
                8,
                12 * n,
                |u| u.rotation_changed,
                |u| u.rotation,
                None,
                Encode::QuatSnorm16,
            ),
            (
                4,
                20 * n,
                |u| u.scale_changed,
                |u| u.scale,
                None,
                Encode::Copy,
            ),
            (4, 24 * n, |u| u.mesh, |u| u.asset, None, Encode::Copy),
            (12, 28 * n, |u| u.tint, |u| u.color, Some(1.0), Encode::Copy),
            (4, 40 * n, |u| u.lod, |u| u.cull, None, Encode::Copy),
            (4, 44 * n, |u| u.wind, |u| u.stiffness, None, Encode::Copy),
            (4, 48 * n, |u| u.wind, |u| u.phase, None, Encode::Copy),
        ];
        let mut total = 0u64;
        let Self {
            uploads,
            picked,
            jobs,
            job_uploads,
            copies,
            ..
        } = self;
        for (index, (size, base, wants, source, missing, encode)) in columns.into_iter().enumerate()
        {
            for previous in [false, true] {
                if previous && index >= 2 {
                    break;
                }
                picked.clear();
                picked.extend(
                    uploads
                        .iter()
                        .copied()
                        .filter(|u| wants(u) && (!previous || u.fresh)),
                );
                for run in runs(picked) {
                    let first = run[0].start;
                    let last = run[run.len() - 1];
                    let span = u64::from(last.start + last.rows - first) * size;
                    if span == 0 {
                        continue;
                    }
                    let dst = base + u64::from(first) * size;
                    let from = job_uploads.len();
                    job_uploads.extend_from_slice(run);
                    jobs.push(Job {
                        previous,
                        dst,
                        staging: total,
                        span,
                        size,
                        source,
                        missing,
                        encode,
                        run: from..job_uploads.len(),
                    });
                    total += span;
                    if index < 2 && !previous {
                        copies.push((dst, span));
                    }
                }
            }
        }
        let jobs = &self.jobs;
        let job_uploads = &self.job_uploads;
        let target = |job: &Job| {
            if job.previous {
                &gpu.previous_data
            } else {
                &gpu.data
            }
        };
        if total > 0 {
            let _ = device.poll(wgpu::PollType::Poll);
            let mapped = acquire_staging(&mut self.staging, device, total).and_then(|staging| {
                let view = staging.buffer.slice(..total).get_mapped_range_mut().ok()?;
                Some((staging, view))
            });
            match mapped {
                Some((staging, mut view)) => {
                    {
                        let mut whole = view.slice(..);
                        let base = SendPtr(whole.as_raw_ptr().as_ptr().cast::<u8>());
                        asterune_runtime::entities::pool().install(|| {
                            jobs.par_iter().for_each(|job| {
                                // SAFETY: jobs own disjoint ranges of the view.
                                let out = unsafe { base.at(job.staging as usize) };
                                fill_run(out, job, &job_uploads[job.run.clone()]);
                            });
                        });
                    }
                    drop(view);
                    staging.buffer.unmap();
                    staging.ready.store(false, Ordering::Release);
                    let mut encoder =
                        device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("entity_upload"),
                        });
                    for job in jobs {
                        encoder.copy_buffer_to_buffer(
                            &staging.buffer,
                            job.staging,
                            target(job),
                            job.dst,
                            job.span,
                        );
                    }
                    queue.submit([encoder.finish()]);
                    let ready = Arc::clone(&staging.ready);
                    staging
                        .buffer
                        .slice(..)
                        .map_async(wgpu::MapMode::Write, move |result| {
                            if result.is_ok() {
                                ready.store(true, Ordering::Release);
                            }
                        });
                }
                None => {
                    for job in jobs {
                        let Some(span) = NonZeroU64::new(job.span) else {
                            continue;
                        };
                        let Some(mut view) = queue.write_buffer_with(target(job), job.dst, span)
                        else {
                            continue;
                        };
                        let mut whole = view.slice(..);
                        fill_run(
                            whole.as_raw_ptr().as_ptr().cast::<u8>(),
                            job,
                            &job_uploads[job.run.clone()],
                        );
                    }
                }
            }
        }
        if !self.handles.is_empty() {
            queue.write_buffer(&gpu.ranges, 0, bytemuck::cast_slice(&self.handles));
        }
        self.stats = EntityDrawStats {
            chunks: self.ranges.len(),
            chunks_uploaded: self.uploads.len(),
            bytes_uploaded: total,
            meshes: self.draws.len(),
        };
    }

    fn write_draws(&mut self, queue: &wgpu::Queue) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        if !self.draws_dirty || self.draws.is_empty() {
            return;
        }
        self.draws_dirty = false;
        let mut rows = std::mem::take(&mut self.draw_rows);
        rows.clear();
        rows.extend(self.draws.iter().map(|d| d.row));
        queue.write_buffer(&gpu.assets, 0, bytemuck::cast_slice(&rows));
        self.draw_rows = rows;
    }

    pub(crate) fn cull(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view_proj: glam::Mat4,
        eye: glam::Vec3,
        draw_distance: f32,
        height: f32,
        maps: &CasterMaps,
        keep_previous: bool,
    ) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let frustum = Frustum::from_view_projection(view_proj);
        let pixel = 2.0 / (view_proj.row(1).truncate().length() * height).max(1e-6);
        let (mut last, mut now) = self.wind_time.get();
        if !keep_previous {
            last = now;
            now = self
                .game_time
                .unwrap_or_else(|| self.clock.elapsed().as_secs_f32());
            self.wind_time.set((last, now));
        }
        let fits = maps.fits();
        let mut active_mask = 0u32;
        let mut cascade_mats = [glam::Mat4::IDENTITY; SHADOW_CASCADES];
        for (c, fit) in fits.iter().enumerate() {
            if fit[3] > 0.0 {
                active_mask |= 1u32 << c;
                cascade_mats[c] = glam::Mat4::from_cols_array_2d(&maps.cascades[c]);
            }
        }
        let draw_limit = draw_distance.min(1.0e9);
        let shadow_dist = maps.distance.max(0.0);
        let mut vis = self.visible_ranges.borrow_mut();
        vis.clear();
        for (&range, bounds) in self.ranges.iter().zip(&self.chunk_bounds) {
            if range[1] == 0 {
                continue;
            }
            let keep = match bounds {
                None => true,
                Some(b) => {
                    let dist = (b.bounds.center - eye).length() - b.bounds.radius;
                    if dist <= draw_limit && frustum.intersects(b.bounds) {
                        true
                    } else if b.casts_shadow
                        && active_mask != 0
                        && shadow_dist > 0.0
                        && dist <= shadow_dist
                    {
                        let mut hits_cascade = false;
                        let mut left = active_mask;
                        while left != 0 {
                            let c = left.trailing_zeros() as usize;
                            left &= left - 1;
                            let at = cascade_mats[c].transform_point3(b.bounds.center);
                            let reach = b.bounds.radius * 1.25 * fits[c][3];
                            if at.x.abs() <= 1.0 + reach && at.y.abs() <= 1.0 + reach {
                                hits_cascade = true;
                                break;
                            }
                        }
                        hits_cascade
                    } else {
                        false
                    }
                }
            };
            if keep {
                vis.push(range);
            }
        }
        let visible_chunks = vis.len() as u32;
        if !vis.is_empty() {
            queue.write_buffer(
                &gpu.ranges,
                self.handles.len() as u64 * 8,
                bytemuck::cast_slice(&vis),
            );
        }
        drop(vis);
        let uniform = FrameUniform {
            planes: frustum.planes().map(|plane| plane.to_array()),
            eye: eye.extend(draw_limit).to_array(),
            shadow: eye.extend(shadow_dist).to_array(),
            counts: [
                visible_chunks,
                self.draws.len() as u32,
                gpu.capacity,
                self.handles.len() as u32,
            ],
            wind: [WIND[0], WIND[1], now, last],
            limits: [
                gpu.visible as f32,
                f32::from(self.blend_levels),
                maps.resolution,
                pixel,
            ],
            cascades: maps.cascades,
            fits,
            casters: [gpu.casters as f32, active_mask as f32, 0.0, 0.0],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        encoder.clear_buffer(&gpu.counters, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("entity_cull"),
                timestamp_writes: crate::render::gpu_scopes::compute("entity_cull"),
            });
            pass.set_bind_group(0, &gpu.bind_group, &[]);
            if visible_chunks > 0 {
                pass.set_pipeline(&self.pipelines.count);
                pass.dispatch_workgroups(
                    visible_chunks.min(65_535),
                    visible_chunks.div_ceil(65_535),
                    1,
                );
            }
            pass.set_pipeline(&self.pipelines.prefix);
            pass.dispatch_workgroups(1, 1, 1);
            if visible_chunks > 0 {
                pass.set_pipeline(&self.pipelines.write);
                pass.dispatch_workgroups(
                    visible_chunks.min(65_535),
                    visible_chunks.div_ceil(65_535),
                    1,
                );
            }
        }
        for &(offset, bytes) in self.copies.iter().filter(|_| !keep_previous) {
            encoder.copy_buffer_to_buffer(&gpu.data, offset, &gpu.previous_data, offset, bytes);
        }
    }

    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        cascade: Option<usize>,
        previous_stream: bool,
        bare: &wgpu::BindGroup,
        mut pipeline_for: impl FnMut(&DrawNeeds) -> Option<wgpu::RenderPipeline>,
    ) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        let shadow = cascade.is_some();
        let depth_only = !previous_stream;
        let shadow_can_fade = cascade.is_some_and(|c| c + 2 >= SHADOW_CASCADES);
        let list = cascade.map_or(0, |cascade| 1 + cascade as u64);
        let instances = if shadow {
            &gpu.shadow_instances
        } else {
            &gpu.instances
        };
        pass.set_vertex_buffer(1, Some(instances.slice(..)));
        if previous_stream {
            pass.set_vertex_buffer(2, Some(gpu.previous.slice(..)));
        }
        pass.set_bind_group(1, bare, &[]);
        let mut dressed = false;
        let mut current: Option<wgpu::RenderPipeline> = None;
        for (index, draw) in self.draws.iter().enumerate() {
            if draw.impostor || (shadow && !draw.casts_shadow) {
                continue;
            }
            let needs = if draw.fades
                || self.has_lod_range
                || (shadow && (shadow_can_fade || draw.row.extra[0] > 0.0))
            {
                &draw.needs_masked
            } else {
                &draw.needs_solid
            };
            if let Some(pipeline) = pipeline_for(needs)
                && current.as_ref().is_none_or(|known| *known != pipeline)
            {
                pass.set_pipeline(&pipeline);
                current = Some(pipeline);
            }
            match &draw.worn {
                Some(worn) => pass.set_bind_group(1, &worn.group, &[]),
                None if dressed => pass.set_bind_group(1, bare, &[]),
                None => {}
            }
            dressed = draw.worn.is_some();
            let geom = if depth_only && !needs.alpha_mask {
                draw.depth_geometry.as_ref().unwrap_or(&draw.geometry)
            } else {
                &draw.geometry
            };
            pass.set_vertex_buffer(0, Some(geom.vbuf.slice(..)));
            pass.set_index_buffer(geom.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            let args = (list * self.draws.len() as u64 + index as u64) * 20;
            pass.draw_indexed_indirect(&gpu.indirect, args);
        }
    }
}

impl EntityMeshes {
    pub(crate) fn has_impostors(&self) -> bool {
        self.impostors
    }

    pub(crate) fn draw_impostors(&self, pass: &mut wgpu::RenderPass<'_>) {
        let Some(gpu) = &self.gpu else {
            return;
        };
        pass.set_vertex_buffer(0, Some(gpu.instances.slice(..)));
        for (index, _) in self.draws.iter().enumerate().filter(|(_, d)| d.impostor) {
            pass.draw_indirect(&gpu.indirect, index as u64 * 20);
        }
    }
}

fn world_id(entities: &Entities) -> u64 {
    entities.world().id()
}

struct ChunkSnapshot {
    key: (u32, u32),
    capacity: u32,
    len: u32,
    position_tick: u64,
    rotation_tick: u64,
    scale_tick: u64,
    mesh_tick: u64,
    tint_tick: u64,
    lod_tick: u64,
    wind_tick: u64,
    position: usize,
    rotation: usize,
    scale: usize,
    asset: usize,
    color: usize,
    cull: usize,
    stiffness: usize,
    phase: usize,
}

fn snapshot(
    chunk: &ChunkView<'_>,
    fields: &asterune_runtime::entities::BuiltinFields,
    ids: &asterune_runtime::entities::BuiltinIds,
) -> ChunkSnapshot {
    let (table, index) = chunk.key();
    let assets = chunk.read(fields.mesh_asset);
    let tint = chunk.try_read(fields.tint);
    let cull = chunk.try_read(fields.cull_distance);
    let stiffness = chunk.try_read(fields.wind_stiffness);
    let phase = chunk.try_read(fields.wind_phase);
    ChunkSnapshot {
        key: (table.0, index),
        capacity: chunk.capacity() as u32,
        len: chunk.len() as u32,
        position_tick: chunk.field_changed_tick(fields.position).unwrap_or(0),
        rotation_tick: chunk.field_changed_tick(fields.rotation).unwrap_or(0),
        scale_tick: chunk.field_changed_tick(fields.scale).unwrap_or(0),
        mesh_tick: chunk.changed_tick(ids.mesh).unwrap_or(0),
        tint_tick: chunk.changed_tick(ids.renderable).unwrap_or(0),
        lod_tick: chunk.changed_tick(ids.lod_range).unwrap_or(0),
        wind_tick: chunk.changed_tick(ids.wind).unwrap_or(0),
        position: chunk.read(fields.position).as_ptr() as usize,
        rotation: chunk.read(fields.rotation).as_ptr() as usize,
        scale: chunk.read(fields.scale).as_ptr() as usize,
        asset: assets.as_ptr() as usize,
        color: tint.map_or(0, |t| t.as_ptr() as usize),
        cull: cull.map_or(0, |c| c.as_ptr() as usize),
        stiffness: stiffness.map_or(0, |c| c.as_ptr() as usize),
        phase: phase.map_or(0, |c| c.as_ptr() as usize),
    }
}

fn chunk_bounds_and_shadow(
    chunk: &ChunkSnapshot,
    handle_radius: &[f32],
    shadow_reach: &[[f32; 2]],
    want_shadow: bool,
) -> (Option<ChunkBounds>, Option<ChunkShadow>) {
    let rows = chunk.len as usize;
    if rows == 0 {
        return (None, None);
    }
    // SAFETY: the columns of a chunk read this frame, `rows` long; the world
    // stays borrowed through `prepare`, as for the uploads.
    let (positions, scales, assets, stiffness) = unsafe {
        (
            std::slice::from_raw_parts(chunk.position as *const [f32; 3], rows),
            std::slice::from_raw_parts(chunk.scale as *const f32, rows),
            std::slice::from_raw_parts(chunk.asset as *const u32, rows),
            (chunk.stiffness != 0)
                .then(|| std::slice::from_raw_parts(chunk.stiffness as *const f32, rows)),
        )
    };
    let mut low = glam::Vec3::splat(f32::INFINITY);
    let mut high = glam::Vec3::splat(f32::NEG_INFINITY);
    let mut s_low = glam::Vec3::splat(f32::INFINITY);
    let mut s_high = glam::Vec3::splat(f32::NEG_INFINITY);
    let (mut seen_to, mut furthest) = (0.0f32, 0.0f32);
    let mut casts_shadow = false;
    for i in 0..rows {
        let Some(handle) = assets[i].checked_sub(1).map(|h| h as usize) else {
            continue;
        };
        let radius = handle_radius.get(handle).copied().unwrap_or(0.0);
        let sway = stiffness.map_or(0.0, |s| 1.35 * s[i].abs());
        let scale = scales[i].abs();
        let reach = radius * scale * (1.0 + sway);
        let at = glam::Vec3::from_array(positions[i]);
        low = low.min(at - reach);
        high = high.max(at + reach);
        if let Some(&[s_radius, distance]) = shadow_reach.get(handle)
            && s_radius > 0.0
        {
            casts_shadow = true;
            if want_shadow {
                let s_reach = s_radius * scale * (1.0 + sway);
                s_low = s_low.min(at - s_reach);
                s_high = s_high.max(at + s_reach);
                seen_to = seen_to.max(distance);
                furthest = furthest.max(s_reach);
            }
        }
    }
    let bounds = (low.x <= high.x).then(|| ChunkBounds {
        bounds: BoundingSphere {
            center: (low + high) * 0.5,
            radius: (high - low).length() * 0.5,
        },
        casts_shadow,
    });
    let shadow = (want_shadow && s_low.x <= s_high.x).then(|| ChunkShadow {
        bounds: BoundingSphere {
            center: (s_low + s_high) * 0.5,
            radius: (s_high - s_low).length() * 0.5,
        },
        seen_to,
        reach: furthest,
    });
    (bounds, shadow)
}

fn runs(uploads: &[Upload]) -> impl Iterator<Item = &[Upload]> {
    uploads.chunk_by(|a, b| a.start + a.capacity == b.start)
}

type Source = fn(&Upload) -> usize;

struct Job {
    previous: bool,
    dst: u64,
    staging: u64,
    span: u64,
    size: u64,
    source: Source,
    missing: Option<f32>,
    encode: Encode,
    run: std::ops::Range<usize>,
}

#[derive(Clone, Copy)]
enum Encode {
    Copy,
    QuatSnorm16,
}

#[cfg(any(not(any(target_arch = "aarch64", target_arch = "x86_64")), test))]
fn snorm16(value: f32) -> u16 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i16 as u16
}

/// Encodes `[f32; 4]` quaternions as packed `4 x snorm16` (`i16`) into `out`.
///
/// # Safety
/// `out` must be valid for `quats.len() * 8` writable bytes.
#[inline]
unsafe fn encode_quats_snorm16(quats: &[[f32; 4]], out: *mut u8) {
    #[cfg(target_arch = "aarch64")]
    {
        use std::arch::aarch64::*;
        // SAFETY: NEON is mandatory on aarch64; `out` holds `quats.len() * 8` bytes.
        unsafe {
            let neg_one = vdupq_n_f32(-1.0);
            let pos_one = vdupq_n_f32(1.0);
            let scale = vdupq_n_f32(32767.0);
            let mut i = 0usize;
            let n = quats.len();
            let dst = out.cast::<i16>();
            while i + 2 <= n {
                let q0 = vld1q_f32(quats.as_ptr().add(i).cast::<f32>());
                let q1 = vld1q_f32(quats.as_ptr().add(i + 1).cast::<f32>());
                let c0 = vminq_f32(vmaxq_f32(q0, neg_one), pos_one);
                let c1 = vminq_f32(vmaxq_f32(q1, neg_one), pos_one);
                let s0 = vcvtq_s32_f32(vrndaq_f32(vmulq_f32(c0, scale)));
                let s1 = vcvtq_s32_f32(vrndaq_f32(vmulq_f32(c1, scale)));
                let packed = vcombine_s16(vqmovn_s32(s0), vqmovn_s32(s1));
                vst1q_s16(dst.add(i * 4), packed);
                i += 2;
            }
            if i < n {
                let q0 = vld1q_f32(quats.as_ptr().add(i).cast::<f32>());
                let c0 = vminq_f32(vmaxq_f32(q0, neg_one), pos_one);
                let s0 = vcvtq_s32_f32(vrndaq_f32(vmulq_f32(c0, scale)));
                vst1_s16(dst.add(i * 4), vqmovn_s32(s0));
            }
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") {
            // SAFETY: AVX2 checked above; `out` holds `quats.len() * 8` bytes.
            unsafe {
                encode_quats_snorm16_avx2(quats, out);
            }
            return;
        }
        // SAFETY: SSE2 is mandatory on x86_64; `out` holds `quats.len() * 8` bytes.
        unsafe {
            encode_quats_snorm16_sse2(quats, out);
        }
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    unsafe {
        let out = out.cast::<u64>();
        for (i, q) in quats.iter().enumerate() {
            let [x, y, z, w] = q.map(snorm16);
            let packed =
                u64::from(x) | u64::from(y) << 16 | u64::from(z) << 32 | u64::from(w) << 48;
            out.add(i).write_unaligned(packed.to_le());
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn encode_quats_snorm16_avx2(quats: &[[f32; 4]], out: *mut u8) {
    use std::arch::x86_64::*;
    let neg_one = _mm256_set1_ps(-1.0);
    let pos_one = _mm256_set1_ps(1.0);
    let scale = _mm256_set1_ps(32767.0);
    let n = quats.len();
    let src = quats.as_ptr().cast::<f32>();
    let dst = out.cast::<__m256i>();
    let mut i = 0usize;
    while i + 4 <= n {
        // SAFETY: `i + 4 <= n`, so 16 f32s readable and 32 bytes writable.
        unsafe {
            let q01 = _mm256_loadu_ps(src.add(i * 4));
            let q23 = _mm256_loadu_ps(src.add((i + 2) * 4));
            let c01 = _mm256_min_ps(_mm256_max_ps(q01, neg_one), pos_one);
            let c23 = _mm256_min_ps(_mm256_max_ps(q23, neg_one), pos_one);
            let s01 = _mm256_cvtps_epi32(_mm256_mul_ps(c01, scale));
            let s23 = _mm256_cvtps_epi32(_mm256_mul_ps(c23, scale));
            let packed = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(s01, s23));
            _mm256_storeu_si256(dst.add(i / 4), packed);
        }
        i += 4;
    }
    if i < n {
        // SAFETY: remaining `< 4` quats within bounds.
        unsafe {
            encode_quats_snorm16_sse2(&quats[i..], out.add(i * 8));
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse2")]
unsafe fn encode_quats_snorm16_sse2(quats: &[[f32; 4]], out: *mut u8) {
    use std::arch::x86_64::*;
    let neg_one = _mm_set1_ps(-1.0);
    let pos_one = _mm_set1_ps(1.0);
    let scale = _mm_set1_ps(32767.0);
    let n = quats.len();
    let src = quats.as_ptr().cast::<f32>();
    let mut i = 0usize;
    while i + 2 <= n {
        // SAFETY: `i + 2 <= n`, so 8 f32s readable and 16 bytes writable.
        unsafe {
            let q0 = _mm_loadu_ps(src.add(i * 4));
            let q1 = _mm_loadu_ps(src.add((i + 1) * 4));
            let c0 = _mm_min_ps(_mm_max_ps(q0, neg_one), pos_one);
            let c1 = _mm_min_ps(_mm_max_ps(q1, neg_one), pos_one);
            let s0 = _mm_cvtps_epi32(_mm_mul_ps(c0, scale));
            let s1 = _mm_cvtps_epi32(_mm_mul_ps(c1, scale));
            let packed = _mm_packs_epi32(s0, s1);
            _mm_storeu_si128(out.add(i * 8).cast::<__m128i>(), packed);
        }
        i += 2;
    }
    if i < n {
        // SAFETY: last quaternion within bounds.
        unsafe {
            let q0 = _mm_loadu_ps(src.add(i * 4));
            let c0 = _mm_min_ps(_mm_max_ps(q0, neg_one), pos_one);
            let s0 = _mm_cvtps_epi32(_mm_mul_ps(c0, scale));
            let packed = _mm_packs_epi32(s0, s0);
            _mm_storel_epi64(out.add(i * 8).cast::<__m128i>(), packed);
        }
    }
}

struct Staging {
    buffer: wgpu::Buffer,
    ready: Arc<AtomicBool>,
}

const STAGING_RING: usize = 6;

fn acquire_staging<'a>(
    ring: &'a mut Vec<Staging>,
    device: &wgpu::Device,
    bytes: u64,
) -> Option<&'a mut Staging> {
    let ready = |s: &Staging| s.ready.load(Ordering::Acquire);
    if let Some(index) = ring
        .iter()
        .position(|s| ready(s) && s.buffer.size() >= bytes)
    {
        return Some(&mut ring[index]);
    }
    let make = || Staging {
        buffer: device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("entity_staging"),
            size: (bytes + bytes / 8).next_multiple_of(1 << 20),
            usage: wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: true,
        }),
        ready: Arc::new(AtomicBool::new(true)),
    };
    if ring.len() < STAGING_RING {
        ring.push(make());
        return ring.last_mut();
    }
    let index = ring.iter().position(ready)?;
    ring[index] = make();
    Some(&mut ring[index])
}

fn fill_run(out: *mut u8, job: &Job, run: &[Upload]) {
    let first = run[0].start;
    let last = run[run.len() - 1];
    let size = job.size;
    let target = SendPtr(out);
    let fill = |upload: &Upload| {
        let at = u64::from(upload.start - first) * size;
        let rows = u64::from(upload.rows) * size;
        let target = &target;
        // SAFETY: each upload owns its own byte range of the job's: runs are
        // disjoint slot ranges, sorted.
        unsafe {
            let out = target.0.add(at as usize);
            match ((job.source)(upload), job.encode) {
                (0, _) => {
                    let fill = job.missing.unwrap_or(0.0).to_ne_bytes();
                    let words =
                        std::slice::from_raw_parts_mut(out.cast::<[u8; 4]>(), rows as usize / 4);
                    words.fill(fill);
                }
                (from, Encode::Copy) => {
                    std::ptr::copy_nonoverlapping(from as *const u8, out, rows as usize)
                }
                (from, Encode::QuatSnorm16) => {
                    let quats =
                        std::slice::from_raw_parts(from as *const [f32; 4], upload.rows as usize);
                    encode_quats_snorm16(quats, out);
                }
            }
            if upload.start + upload.capacity <= last.start {
                let unused = u64::from(upload.capacity - upload.rows) * size;
                std::ptr::write_bytes(out.add(rows as usize), 0, unused as usize);
            }
        }
    };
    if run.len() > 2 {
        run.par_iter().for_each(fill);
    } else {
        run.iter().for_each(fill);
    }
}

struct SendPtr(*mut u8);

impl SendPtr {
    /// # Safety
    /// `offset` is inside the allocation the pointer is to.
    unsafe fn at(&self, offset: usize) -> *mut u8 {
        // SAFETY: as the caller promises.
        unsafe { self.0.add(offset) }
    }
}
// SAFETY: used only to write disjoint ranges of one staging view.
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}

impl crate::render::Gfx {
    pub fn sync_entity_meshes(
        &mut self,
        entities: &Entities,
        game_time: Option<f32>,
        geometry: impl FnMut(&MeshAsset, usize) -> Vec<EntityLevel>,
    ) {
        if entities.is_empty() && self.entity_meshes.is_none() {
            return;
        }
        if self.gpu_cull.is_none() || !EntityMeshes::supported(&self.device, true) {
            return;
        }
        let device = &self.device;
        let meshes = self.entity_meshes.get_or_insert_with(|| {
            let pipelines = self
                .entity_cull
                .get_or_insert_with(|| EntityCullPipelines::new(device));
            EntityMeshes::new(device, pipelines.clone())
        });
        meshes.game_time = game_time;
        meshes.prepare(&self.device, &self.queue, entities, geometry);
    }

    pub(crate) fn picture_entity_meshes(&mut self) {
        let Some(mut meshes) = self.entity_meshes.take() else {
            return;
        };
        for picture in &mut meshes.pictured {
            let worn = picture.worn.iter();
            let keys: Vec<Option<u64>> = worn
                .map(|worn| worn.as_ref().map(|worn| worn.maps.key))
                .collect();
            if picture.taken.as_ref() == Some(&keys) {
                continue;
            }
            picture.taken = Some(keys);
            let parts: Vec<GpuMesh> = picture
                .parts
                .iter()
                .zip(&picture.worn)
                .map(|(part, worn)| self.pictured_mesh(part, worn.as_ref()))
                .collect();
            let parts: Vec<&GpuMesh> = parts.iter().collect();
            self.capture_impostor(picture.slot, &parts, picture.center, picture.extent);
        }
        self.entity_meshes = Some(meshes);
    }

    fn pictured_mesh(&self, part: &PicturedPart, worn: Option<&EntityWorn>) -> GpuMesh {
        let [r, g, b] = worn.map_or(part.color, |worn| worn.color);
        let geometry = Rc::clone(&part.geometry);
        let mut mesh = GpuMesh::new(self, geometry, None, [r, g, b, 1.0], [1.0; 2], false, 0);
        mesh.set_material(part.material, "");
        if let Some(worn) = worn {
            let maps = &worn.maps;
            mesh.set_surface_appearance_slot(worn.material_slot);
            mesh.set_surface_maps(
                self,
                maps.color.as_deref(),
                maps.normal.as_deref(),
                maps.surface.as_deref(),
                maps.emissive.as_deref(),
                maps.flags,
            );
        }
        mesh.write_model(self, part.model);
        mesh
    }

    pub fn dress_entity_meshes(&mut self, worn: &[EntityWorn]) {
        let Some(mut meshes) = self.entity_meshes.take() else {
            return;
        };
        let mut next = worn.iter().peekable();
        for draw in &mut meshes.draws {
            if draw.impostor {
                continue;
            }
            while next
                .next_if(|worn| (worn.handle, worn.part) < draw.of)
                .is_some()
            {}
            let Some(worn) = next
                .peek()
                .filter(|worn| (worn.handle, worn.part) == draw.of)
            else {
                if draw.worn.is_some() {
                    meshes.mesh_revision = u64::MAX;
                }
                continue;
            };
            if draw
                .worn
                .as_ref()
                .is_some_and(|drawn| drawn.key == worn.maps.key)
            {
                continue;
            }
            let row = &mut draw.row;
            row.color[..3].copy_from_slice(&worn.color);
            [row.params[0], row.params[1]] = [1.0; 2];
            row.part_meta[0] = u32::from(worn.maps.color.is_some()) | (worn.maps.flags << 1);
            row.part_meta[2] = with_variant(row.part_meta[2], worn.material_slot);
            draw.needs_solid = DrawNeeds::of_meta(row.part_meta);
            draw.needs_masked = draw.needs_solid.clone();
            draw.needs_masked.alpha_mask = true;
            draw.depth_geometry = None;
            draw.worn = Some(DrawnMaps {
                key: worn.maps.key,
                group: self.worn_static_group(&worn.maps),
                _maps: Rc::clone(&worn.maps),
            });
            meshes.draws_dirty = true;
        }
        meshes.write_draws(&self.queue);
        for picture in &mut meshes.pictured {
            for (part, wears) in picture.worn.iter_mut().enumerate() {
                let of = (picture.handle, part as u32);
                let at = worn.binary_search_by_key(&of, |worn| (worn.handle, worn.part));
                *wears = at.ok().map(|at| worn[at].clone());
            }
        }
        self.entity_meshes = Some(meshes);
    }

    fn worn_static_group(&self, maps: &SurfaceBinding) -> wgpu::BindGroup {
        let or = |map: &Option<Rc<wgpu::TextureView>>, plain: &wgpu::TextureView| {
            map.as_deref().unwrap_or(plain).clone()
        };
        let white = &self.white_texture_view;
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("entity_model_bg"),
            layout: &self.model_bgl,
            entries: &[
                bind::buffer(0, &self.static_model_buf),
                bind::view(1, &or(&maps.color, white)),
                bind::sampler(2, &self.sampler_repeat),
                bind::view(3, &or(&maps.normal, &self.flat_normal_view)),
                bind::view(4, &or(&maps.surface, white)),
                bind::view(5, &or(&maps.emissive, white)),
                bind::view(6, &self.no_previous_positions_view),
            ],
        })
    }

    pub fn entity_meshes_stale(&self, entities: &Entities) -> bool {
        self.entity_meshes.as_ref().is_none_or(|meshes| {
            meshes.world != world_id(entities)
                || meshes.mesh_revision != entities.meshes().revision()
        })
    }

    pub fn entity_draw_stats(&self) -> EntityDrawStats {
        self.entity_meshes
            .as_ref()
            .map_or_else(EntityDrawStats::default, EntityMeshes::stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_quats_snorm16_matches_scalar_reference() {
        let inputs: [[f32; 4]; 5] = [
            [0.0, 0.0, 0.0, 1.0],
            [-1.0, 1.0, -0.5, 0.5],
            [0.25, -0.75, 0.123456, -0.987654],
            [-1.5, 2.0, -0.0001, 0.0001],
            [0.5, 0.5, -0.5, -0.5],
        ];
        for count in [1usize, 2, 3, 4, 5] {
            let slice = &inputs[..count];
            let mut actual = vec![0u8; count * 8];
            // SAFETY: `actual` is sized to `count * 8` bytes.
            unsafe {
                encode_quats_snorm16(slice, actual.as_mut_ptr());
            }
            let mut expected = Vec::with_capacity(count * 8);
            for q in slice {
                for &component in q {
                    expected.extend_from_slice(&snorm16(component).to_le_bytes());
                }
            }
            assert_eq!(actual, expected, "mismatch for count={count}");
        }
    }
}
