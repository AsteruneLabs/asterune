use std::cell::{Cell, RefCell};

use super::PARTICLE_EMISSION_GRID;
use bytemuck::{Pod, Zeroable};

use crate::render::depth::{DEPTH_FORMAT, DEPTH_NEARER_OR_EQUAL};
use crate::render::geometry::bundle::StaticInstance;
use crate::render::gfx::Gfx;
use crate::render::multisample::{sample_count, scene_multisampled};
use crate::render::particles::particle_batch::ParticleBatcher;
use crate::render::post::temporal::{MOTION_FORMAT, TRANSLUCENT_DISTANCE_FORMAT};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::shaders::Wgsl;
use crate::render::translucency::oit::oit_targets;
use crate::render::{bind, buffers, effects, layout};

pub(crate) const GPU_PARTICLE_SIMULATE_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        crate::render::shaders::ATMOSPHERE,
        wgsl!("screen_trace"),
        crate::render::shaders::LIGHTING,
        wgsl!("light_probes"),
        wgsl!("gi_common"),
        wgsl!("gi_gather"),
        wgsl!("particles_gi"),
        wgsl!("particles_common"),
        wgsl!("particles_light"),
        wgsl!("particles_simulate"),
    )
});

const GPU_PARTICLE_MESH_SOURCE: Wgsl =
    Wgsl::new(|| wgsl_join!(wgsl!("particles_common"), wgsl!("particles_mesh")));

const GPU_PARTICLE_DRAW_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("camera_uniforms"),
        wgsl!("screen_trace"),
        wgsl!("particles_common"),
        wgsl!("particles_draw"),
    )
});

pub(crate) const MAX_GPU_EMITTERS: usize = 1024;
pub(crate) const MAX_PARTICLE_ATTRACTORS: usize = 32;
pub const MAX_PARTICLE_COLLIDERS: usize = 64;
const SURFACE_EMITTERS: usize = 64;
pub const SURFACE_POINTS: usize = 256;
const SURFACE_BASE: usize = MAX_GPU_EMITTERS * PARTICLE_CURVE_SAMPLES * 2;
const SUB_SPAWN_CAPACITY: u32 = 16_384;
const PARTICLE_CURVE_SAMPLES: usize = 32;
const MIN_RING: u32 = 16;
const FOG_EMISSION_SCALE: f32 = 0.4;

mod emitter_flags {
    pub(super) const ORIENTATION_SHIFT: u32 = 2;
    pub(super) const FLIPBOOK_LAYOUT_SHIFT: u32 = 4;
    pub(super) const FLIPBOOK_MODE_SHIFT: u32 = 6;
    pub(super) const FLIPBOOK_START_RANDOM: u32 = 256;
    pub(super) const LOCKED: u32 = 512;
    pub(super) const SUB_ON_COLLISION: u32 = 1024;
    pub(super) const LIT: u32 = 2048;
    pub(super) const CURVE_SIZE: u32 = 4096;
    pub(super) const CLEAR: u32 = 8192;
    pub(super) const ATTRACTED: u32 = 16384;
    pub(super) const BUOYANT: u32 = 32768;
    pub(super) const WORLD_COLLIDE: u32 = 65536;
}

const PARTICLE_FRAME_DEPTH: u32 = 1;
const PARTICLE_FRAME_REALISTIC: u32 = 2;
const PARTICLE_FRAME_FOG_EMISSION: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuParticleSlot {
    position_age: [f32; 4],
    velocity_life: [f32; 4],
    previous: [f32; 4],
    shape: [f32; 4],
    light: [f32; 4],
    fog: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuParticleSlot>() == 96);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GpuEmitterRecord {
    frame: [[f32; 4]; 4],
    previous_frame: [[f32; 4]; 4],
    spawn: [f32; 4],
    direction: [f32; 4],
    speed_life: [f32; 4],
    size: [f32; 4],
    color: [f32; 4],
    rotation: [f32; 4],
    force: [f32; 4],
    inherit: [f32; 4],
    parent_spin: [f32; 4],
    collision: [f32; 4],
    flipbook: [f32; 4],
    ring: [u32; 4],
    options: [u32; 4],
    misc: [f32; 4],
    extra: [u32; 4],
    operator_params: [[f32; 4]; 4],
}

const _: () = assert!(std::mem::size_of::<GpuEmitterRecord>() == 432);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuParticleCollider {
    world_to_local: [[f32; 4]; 4],
    half_shape: [f32; 4],
}

impl GpuParticleCollider {
    pub fn new(position: glam::Vec3, rotation: glam::Quat, size: glam::Vec3, ball: bool) -> Self {
        let world_to_local =
            glam::Mat4::from_rotation_translation(rotation.normalize(), position).inverse();
        let half = if ball {
            glam::Vec3::splat(size.min_element() * 0.5)
        } else {
            size * 0.5
        };
        Self {
            world_to_local: world_to_local.to_cols_array_2d(),
            half_shape: half.extend(if ball { 1.0 } else { 0.0 }).to_array(),
        }
    }

    pub(crate) fn contact(&self, position: glam::Vec3, radius: f32) -> Option<(glam::Vec3, f32)> {
        use glam::Vec3;
        let world_to_local = glam::Mat4::from_cols_array_2d(&self.world_to_local);
        let local = world_to_local.transform_point3(position);
        let half = Vec3::from_slice(&self.half_shape[..3]);
        let (distance, normal) = if self.half_shape[3] > 0.5 {
            let length = local.length();
            (
                length - half.x,
                if length > 1e-5 {
                    local / length
                } else {
                    Vec3::Y
                },
            )
        } else {
            let q = local.abs() - half;
            let outside = q.max(Vec3::ZERO);
            let distance = outside.length() + q.max_element().min(0.0);
            let normal = if outside.length_squared() > 1e-10 {
                (outside * local.signum()).normalize()
            } else if q.x >= q.y && q.x >= q.z {
                Vec3::new(local.x.signum(), 0.0, 0.0)
            } else if q.y >= q.z {
                Vec3::new(0.0, local.y.signum(), 0.0)
            } else {
                Vec3::new(0.0, 0.0, local.z.signum())
            };
            (distance, normal)
        };
        let depth = radius - distance;
        if depth <= 0.0 {
            return None;
        }
        let rotation = glam::Mat3::from_mat4(world_to_local).transpose();
        Some(((rotation * normal).normalize(), depth))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuAttractor {
    world_to_local: [[f32; 4]; 4],
    position_strength: [f32; 4],
    extent_shape: [f32; 4],
    falloff: [f32; 4],
    axis: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuAttractor>() == 128);

impl GpuAttractor {
    pub fn new(
        attractor: &asterune_runtime::instance::object::ParticleAttractor,
        region: &asterune_runtime::instance::Region,
    ) -> Self {
        let (position, rotation) = (region.position, region.rotation);
        let box_shape = attractor.shape == 1;
        let half = if box_shape {
            (region.size * 0.5).max(glam::Vec3::splat(0.05))
        } else {
            glam::Vec3::splat(attractor.radius.max(0.05))
        };
        let local_to_world = glam::Mat4::from_rotation_translation(rotation, position);
        Self {
            world_to_local: local_to_world.inverse().to_cols_array_2d(),
            position_strength: position.extend(attractor.strength).to_array(),
            extent_shape: half.extend(if box_shape { 1.0 } else { 0.0 }).to_array(),
            falloff: [
                attractor.attenuation.max(0.0),
                attractor.directionality.clamp(0.0, 1.0),
                0.0,
                0.0,
            ],
            axis: (rotation * glam::Vec3::Z).extend(0.0).to_array(),
        }
    }

    fn position(&self) -> glam::Vec3 {
        glam::Vec3::from_slice(&self.position_strength[..3])
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuParticleFrameUniform {
    view_proj: [[f32; 4]; 4],
    inverse_view_proj: [[f32; 4]; 4],
    fog_ray_to_clip: [[f32; 4]; 4],
    time: [f32; 4],
    counts: [u32; 4],
    fog: [f32; 4],
    grid: [u32; 4],
    eye: [f32; 4],
    world: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuParticleFrameUniform>() == 288);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct GpuMeshDrawRecord {
    ring: [u32; 4],
    mesh: [u32; 4],
}

const MESH_ARGS_BYTES: u64 = 20;
const MESH_INSTANCE_BYTES: u64 = std::mem::size_of::<StaticInstance>() as u64;

#[derive(Clone, Copy, Debug)]
struct GpuMeshDraw {
    key: GpuEmitterKey,
    mesh: u32,
    texture: u32,
    shadow: bool,
    first: u32,
    count: u32,
    reach: crate::render::scene::BoundingSphere,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuParticleMesh {
    pub key: u32,
    pub index_count: u32,
    pub radius: f32,
    pub shadow: bool,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct GpuEmitterKey {
    pub instance: u64,
    pub part: u8,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuEmitterStyle {
    pub collision_mode: u8,
    pub bounciness: f32,
    pub collision_friction: f32,
    pub orientation: u8,
    pub flipbook_layout: u8,
    pub flipbook_mode: u8,
    pub flipbook_framerate: [f32; 2],
    pub flipbook_start_random: bool,
    pub light_influence: f32,
    pub light_emission: f32,
    pub brightness: f32,
    pub volumetric_emission: f32,
    pub sub_emitter: Option<GpuEmitterKey>,
    pub sub_on_collision: bool,
    pub sub_count: u32,
    pub inherited_by_children: f32,
    pub world_collision: bool,
    pub operator: u32,
    pub operator_params: [[f32; 4]; 4],
}

impl Default for GpuEmitterStyle {
    fn default() -> Self {
        Self {
            collision_mode: 0,
            bounciness: 0.4,
            collision_friction: 0.2,
            orientation: 0,
            flipbook_layout: 0,
            flipbook_mode: 0,
            flipbook_framerate: [1.0, 1.0],
            flipbook_start_random: false,
            light_influence: 0.0,
            light_emission: 0.0,
            brightness: 1.0,
            volumetric_emission: 0.0,
            sub_emitter: None,
            sub_on_collision: false,
            sub_count: 0,
            inherited_by_children: 0.0,
            world_collision: false,
            operator: 0,
            operator_params: [[0.0; 4]; 4],
        }
    }
}

#[derive(Clone, Debug)]
pub struct GpuEmitterInput {
    pub key: GpuEmitterKey,
    pub emitter: effects::Emitter,
    pub births: u32,
    pub frame: glam::Mat4,
    pub style: GpuEmitterStyle,
    pub texture: u32,
    pub clear: bool,
    pub demand: u32,
    pub surface: Option<std::sync::Arc<Vec<[f32; 8]>>>,
    pub mesh: Option<GpuParticleMesh>,
}

#[derive(Clone, Copy, Debug)]
struct GpuEmitterDraw {
    texture: u32,
    ring: [u32; 2],
    emission: f32,
    distance: f32,
    mesh: bool,
}

#[derive(Clone, Debug, Default)]
struct RingLayout {
    capacity: u32,
    rings: std::collections::BTreeMap<GpuEmitterKey, [u32; 2]>,
}

impl RingLayout {
    fn new(capacity: u32) -> Self {
        Self {
            capacity,
            rings: Default::default(),
        }
    }

    fn find(&self, size: u32) -> Option<u32> {
        let mut taken: Vec<[u32; 2]> = self.rings.values().copied().collect();
        taken.sort_unstable();
        let mut start = 0;
        for [base, length] in taken {
            if base >= start + size {
                return Some(start);
            }
            start = start.max(base + length);
        }
        (start + size <= self.capacity).then_some(start)
    }

    fn place(&mut self, key: GpuEmitterKey, demand: u32) -> Option<([u32; 2], bool)> {
        let wanted = demand.max(MIN_RING).next_power_of_two();
        if let Some(ring) = self.rings.get(&key).copied() {
            if ring[1] >= wanted {
                return Some((ring, false));
            }
            self.rings.remove(&key);
        }
        let mut size = wanted;
        loop {
            if let Some(base) = self.find(size) {
                let ring = [base, size];
                self.rings.insert(key, ring);
                return Some((ring, true));
            }
            if size <= MIN_RING {
                return None;
            }
            size /= 2;
        }
    }

    fn retain(&mut self, live: &std::collections::HashSet<GpuEmitterKey>) {
        self.rings.retain(|key, _| live.contains(key));
    }

    fn used(&self) -> u32 {
        self.rings
            .values()
            .map(|[base, length]| base + length)
            .max()
            .unwrap_or(0)
    }
}

fn bake_curves(emitter: &effects::Emitter) -> [[f32; 4]; PARTICLE_CURVE_SAMPLES * 2] {
    let mut baked = [[0.0; 4]; PARTICLE_CURVE_SAMPLES * 2];
    for sample in 0..PARTICLE_CURVE_SAMPLES {
        let t = sample as f32 / (PARTICLE_CURVE_SAMPLES - 1) as f32;
        let (color, alpha, size) = if emitter.kind == effects::ParticleKind::Custom {
            let curves = &emitter.custom_curves;
            let color = curves.color.sample(t);
            let low = curves.transparency.sample(t, 0.0, 0.0, 1.0);
            let high = curves.transparency.sample(t, 1.0, 0.0, 1.0);
            let size_low = curves.size.sample(t, 0.0, 0.0, f32::MAX).max(0.0);
            let size_high = curves.size.sample(t, 1.0, 0.0, f32::MAX).max(0.0);
            (color, [1.0 - low, 1.0 - high], [size_low, size_high])
        } else {
            let (color, alpha) = effects::sample_lifetime(emitter.kind, t);
            (color, [alpha, alpha], [1.0, 1.0])
        };
        baked[sample * 2] = [color.x, color.y, color.z, alpha[0]];
        baked[sample * 2 + 1] = [alpha[1], size[0], size[1], 0.0];
    }
    baked
}

fn emitter_record(
    input: &GpuEmitterInput,
    previous_frame: glam::Mat4,
    ring: [u32; 2],
    head: u32,
    births: u32,
    clear: bool,
    sub_index: Option<u32>,
    surface: [u32; 2],
) -> GpuEmitterRecord {
    use emitter_flags::*;
    let emitter = &input.emitter;
    let style = &input.style;
    let custom = emitter.kind == effects::ParticleKind::Custom;
    let locked = emitter.local_space.is_some();
    let (speed, life) = if custom {
        (emitter.speed_range, emitter.life)
    } else {
        (
            glam::Vec2::splat(emitter.speed),
            glam::Vec2::splat(emitter.lifetime),
        )
    };
    let (size, growth) = if custom {
        (glam::Vec2::ONE, glam::Vec2::ZERO)
    } else {
        (emitter.aspect * emitter.size, emitter.growth)
    };
    let inherits = custom && !locked && emitter.velocity_inheritance != 0.0;
    let inherited = if inherits {
        emitter.parent_velocity * emitter.velocity_inheritance
    } else {
        glam::Vec3::ZERO
    };
    let inherited_spin = if inherits {
        emitter.parent_rot_velocity * emitter.velocity_inheritance
    } else {
        glam::Vec3::ZERO
    };
    let emission = style.light_emission.clamp(0.0, 1.0);
    let mut flags = u32::from(style.collision_mode.min(3))
        | u32::from(style.orientation.min(3)) << ORIENTATION_SHIFT
        | u32::from(style.flipbook_layout.min(3)) << FLIPBOOK_LAYOUT_SHIFT
        | u32::from(style.flipbook_mode.min(3)) << FLIPBOOK_MODE_SHIFT
        | ATTRACTED;
    if style.flipbook_start_random {
        flags |= FLIPBOOK_START_RANDOM;
    }
    if locked {
        flags |= LOCKED;
    }
    if style.sub_on_collision {
        flags |= SUB_ON_COLLISION;
    }
    if style.light_influence * (1.0 - emission) > 0.0 && input.mesh.is_none() {
        flags |= LIT;
    }
    if custom {
        flags |= CURVE_SIZE;
    }
    if clear {
        flags |= CLEAR;
    }
    if style.world_collision {
        flags |= WORLD_COLLIDE;
    }
    if matches!(
        emitter.kind,
        effects::ParticleKind::Smoke | effects::ParticleKind::ExplosionSmoke
    ) {
        flags |= BUOYANT;
    }
    let spread = emitter.spread.clamp(0.0, std::f32::consts::PI);
    GpuEmitterRecord {
        frame: input.frame.to_cols_array_2d(),
        previous_frame: previous_frame.to_cols_array_2d(),
        spawn: emitter
            .spawn_box
            .max(glam::Vec3::ZERO)
            .extend(emitter.spawn_radius.max(0.0))
            .to_array(),
        direction: emitter
            .direction
            .normalize_or(glam::Vec3::Y)
            .extend(spread)
            .to_array(),
        speed_life: [speed.x, speed.y, life.x.max(0.01), life.y.max(0.01)],
        size: [size.x, size.y, growth.x, growth.y],
        color: emitter.color.extend(emitter.alpha).to_array(),
        rotation: [
            emitter.rotation.x,
            emitter.rotation.y,
            emitter.spin.x,
            emitter.spin.y,
        ],
        force: (emitter.local_force + emitter.global_force)
            .extend(emitter.dampening.max(0.0))
            .to_array(),
        inherit: inherited.extend(emitter.rise).to_array(),
        parent_spin: inherited_spin.extend(emitter.z_offset).to_array(),
        collision: [
            style.bounciness.clamp(0.0, 1.0),
            style.collision_friction.clamp(0.0, 1.0),
            style.light_influence.clamp(0.0, 1.0),
            emission,
        ],
        flipbook: [
            style.flipbook_framerate[0].max(0.0),
            style.flipbook_framerate[1].max(0.0),
            style.brightness.max(0.0),
            style.volumetric_emission.max(0.0),
        ],
        ring: [ring[0], ring[1], head % ring[1].max(1), births.min(ring[1])],
        options: [
            flags,
            emitter.seed(),
            sub_index.map_or(0, |index| index + 1),
            style.sub_count.min(64),
        ],
        misc: [style.inherited_by_children, 0.0, 0.0, 0.0],
        extra: [style.operator, surface[0], surface[1], 0],
        operator_params: style.operator_params,
    }
}

#[derive(Clone, Copy, Debug)]
struct EmitterHistory {
    head: u32,
    frame: glam::Mat4,
}

#[derive(Clone)]
pub(crate) struct GpuParticlePipelines {
    simulate_bgl: wgpu::BindGroupLayout,
    simulate_layout: wgpu::PipelineLayout,
    operators: u64,
    simulate: wgpu::ComputePipeline,
    sub_spawn: wgpu::ComputePipeline,
    draw_bgl: wgpu::BindGroupLayout,
    blend: wgpu::RenderPipeline,
    additive: wgpu::RenderPipeline,
    oit: Option<wgpu::RenderPipeline>,
    motion: Option<wgpu::RenderPipeline>,
    distance: wgpu::RenderPipeline,
    meshes: Option<MeshPipelines>,
}

#[derive(Clone)]
struct MeshPipelines {
    layout: wgpu::BindGroupLayout,
    reset: wgpu::ComputePipeline,
    write: wgpu::ComputePipeline,
}

pub(crate) struct GpuParticles {
    pool_capacity: u32,
    _pool: wgpu::Buffer,
    emitters: wgpu::Buffer,
    curves: wgpu::Buffer,
    attractors: wgpu::Buffer,
    colliders: wgpu::Buffer,
    collider_count: Cell<u32>,
    surface_written: Vec<Option<std::sync::Arc<Vec<[f32; 8]>>>>,
    pipelines: GpuParticlePipelines,
    frame_buf: wgpu::Buffer,
    sub_queue: wgpu::Buffer,
    simulate_bg: wgpu::BindGroup,
    draw_bg: wgpu::BindGroup,
    layout: RingLayout,
    history: std::collections::HashMap<GpuEmitterKey, EmitterHistory>,
    written_curves: Vec<[[f32; 4]; PARTICLE_CURVE_SAMPLES * 2]>,
    baked_from: Vec<
        Option<(
            effects::ParticleKind,
            std::sync::Arc<effects::ParticleCurves>,
        )>,
    >,
    emitter_count: Cell<u32>,
    attractor_count: Cell<u32>,
    slots_used: Cell<u32>,
    draws: RefCell<Vec<GpuEmitterDraw>>,
    clock: Cell<f32>,
    frame_seconds: Cell<f32>,
    frame_index: Cell<u32>,
    fog_emission: Cell<bool>,
    grid_dirty: Cell<bool>,
    ring_slots: Cell<u32>,
    meshes: GpuMeshParticles,
}

struct GpuMeshParticles {
    compute: Option<MeshCompute>,
    records: wgpu::Buffer,
    args: wgpu::Buffer,
    instances: wgpu::Buffer,
    shadow_instances: wgpu::Buffer,
    bounds: wgpu::Buffer,
    readbacks: RefCell<[MeshBoundsReadback; MESH_BOUNDS_READBACKS]>,
    measured: std::collections::HashMap<GpuEmitterKey, MeasuredMeshes>,
    capacity: u32,
    draws: Vec<GpuMeshDraw>,
    written: Vec<GpuMeshDrawRecord>,
    widest: u32,
    current: Cell<bool>,
}

struct MeshCompute {
    pipelines: MeshPipelines,
    bind_group: wgpu::BindGroup,
}

const MESH_STORAGE_BUFFERS: u32 = 8;

fn mesh_particles_supported(device: &wgpu::Device, adapter: &wgpu::Adapter) -> bool {
    device.limits().max_storage_buffers_per_shader_stage >= MESH_STORAGE_BUFFERS
        && adapter
            .get_downlevel_capabilities()
            .flags
            .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
}

impl MeshPipelines {
    fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu_particle_mesh_bgl"),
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
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "gpu_particle_mesh",
            GPU_PARTICLE_MESH_SOURCE,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu_particle_mesh"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: crate::render::gfx::pipeline_cache::current().as_ref(),
            })
        };
        Self {
            reset: pipeline("reset_mesh_draws"),
            write: pipeline("write_mesh_instances"),
            layout,
        }
    }
}

impl GpuMeshParticles {
    fn new(
        device: &wgpu::Device,
        pipelines: Option<MeshPipelines>,
        frame: &wgpu::Buffer,
        pool: &wgpu::Buffer,
        emitters: &wgpu::Buffer,
        curves: &wgpu::Buffer,
    ) -> Self {
        let records = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_particle_mesh_draws"),
            size: (MAX_GPU_EMITTERS * std::mem::size_of::<GpuMeshDrawRecord>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let args = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_particle_mesh_args"),
            size: MAX_GPU_EMITTERS as u64 * MESH_ARGS_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            mapped_at_creation: false,
        });
        let bounds = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_particle_mesh_bounds"),
            size: MAX_GPU_EMITTERS as u64 * MESH_BOUNDS_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readbacks = std::array::from_fn(|_| MeshBoundsReadback {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gpu_particle_mesh_bounds_readback"),
                size: MAX_GPU_EMITTERS as u64 * MESH_BOUNDS_BYTES,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: std::sync::Arc::new(std::sync::atomic::AtomicU8::new(READBACK_IDLE)),
            keys: Vec::new(),
            frame: 0,
            clock: 0.0,
        });
        let capacity = MIN_RING;
        let instances = Self::instance_buffer(device, capacity);
        let shadow_instances = Self::instance_buffer(device, capacity);
        let compute = pipelines.map(|pipelines| {
            let bind_group = Self::bind_group(
                device,
                &pipelines.layout,
                [
                    frame,
                    pool,
                    emitters,
                    curves,
                    &records,
                    &instances,
                    &args,
                    &shadow_instances,
                    &bounds,
                ],
            );
            MeshCompute {
                pipelines,
                bind_group,
            }
        });
        Self {
            compute,
            records,
            args,
            instances,
            shadow_instances,
            bounds,
            readbacks: RefCell::new(readbacks),
            measured: std::collections::HashMap::new(),
            capacity,
            draws: Vec::new(),
            written: Vec::new(),
            widest: 0,
            current: Cell::new(false),
        }
    }

    fn instance_buffer(device: &wgpu::Device, capacity: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_particle_mesh_instances"),
            size: u64::from(capacity) * MESH_INSTANCE_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffers: [&wgpu::Buffer; 9],
    ) -> wgpu::BindGroup {
        let entries: Vec<wgpu::BindGroupEntry<'_>> = buffers
            .iter()
            .enumerate()
            .map(|(binding, buffer)| bind::buffer(binding as u32, buffer))
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gpu_particle_mesh_bg"),
            layout,
            entries: &entries,
        })
    }

    fn copy_bounds(&self, encoder: &mut wgpu::CommandEncoder, frame: u32, clock: f32) {
        if !self.active() {
            return;
        }
        let mut readbacks = self.readbacks.borrow_mut();
        let idle = std::sync::atomic::Ordering::Acquire;
        let Some(slot) = readbacks
            .iter_mut()
            .find(|slot| slot.state.load(idle) == READBACK_IDLE)
        else {
            return;
        };
        let bytes = self.draws.len() as u64 * MESH_BOUNDS_BYTES;
        encoder.copy_buffer_to_buffer(&self.bounds, 0, &slot.buffer, 0, bytes);
        slot.keys = self.draws.iter().map(|draw| draw.key).collect();
        slot.frame = frame;
        slot.clock = clock;
        slot.state
            .store(READBACK_RECORDED, std::sync::atomic::Ordering::Release);
    }

    fn after_submit(&self) {
        use std::sync::atomic::Ordering;
        for slot in self.readbacks.borrow_mut().iter_mut() {
            let (recorded, mapping) = (READBACK_RECORDED, READBACK_MAPPING);
            let swapped =
                slot.state
                    .compare_exchange(recorded, mapping, Ordering::AcqRel, Ordering::Relaxed);
            if swapped.is_err() {
                continue;
            }
            let state = std::sync::Arc::clone(&slot.state);
            slot.buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let done = if result.is_ok() {
                        READBACK_READY
                    } else {
                        READBACK_FAILED
                    };
                    state.store(done, std::sync::atomic::Ordering::Release);
                });
        }
    }

    fn collect_bounds(&mut self) {
        let acquire = std::sync::atomic::Ordering::Acquire;
        for slot in self.readbacks.get_mut().iter_mut() {
            match slot.state.load(acquire) {
                READBACK_READY => {
                    if let Ok(mapped) = slot.buffer.slice(..).get_mapped_range() {
                        let words: &[i32] = bytemuck::cast_slice(&mapped);
                        for (index, key) in slot.keys.iter().enumerate() {
                            let base = index * MESH_BOUNDS_WORDS;
                            let Some(measure) = words.get(base..base + MESH_BOUNDS_WORDS) else {
                                break;
                            };
                            let fresh = self
                                .measured
                                .get(key)
                                .is_none_or(|held| frames_after(slot.frame, held.frame));
                            if fresh {
                                self.measured.insert(
                                    *key,
                                    MeasuredMeshes::read(measure, slot.frame, slot.clock),
                                );
                            }
                        }
                    }
                    slot.buffer.unmap();
                }
                READBACK_FAILED => {}
                _ => continue,
            }
            slot.keys.clear();
            slot.state
                .store(READBACK_IDLE, std::sync::atomic::Ordering::Release);
        }
    }

    fn active(&self) -> bool {
        !self.draws.is_empty()
    }

    fn write(&self, pass: &mut wgpu::ComputePass<'_>) {
        let Some(compute) = self.compute.as_ref().filter(|_| self.active()) else {
            return;
        };
        pass.set_bind_group(0, &compute.bind_group, &[]);
        pass.set_pipeline(&compute.pipelines.reset);
        pass.dispatch_workgroups((self.draws.len() as u32).div_ceil(64), 1, 1);
        pass.set_pipeline(&compute.pipelines.write);
        pass.dispatch_workgroups(self.widest.div_ceil(64).max(1), self.draws.len() as u32, 1);
        self.current.set(true);
    }

    fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
        pipeline: &'a wgpu::RenderPipeline,
        textured: bool,
        keep: impl Fn(&GpuMeshDraw) -> bool,
    ) {
        let instances = if textured {
            &self.instances
        } else {
            &self.shadow_instances
        };
        let mut bound = false;
        for (index, draw) in self.draws.iter().enumerate() {
            if !keep(draw) {
                continue;
            }
            let Some(mesh) = batcher.mesh(draw.mesh) else {
                continue;
            };
            if textured {
                let Some(texture) = batcher.texture(draw.texture) else {
                    continue;
                };
                pass.set_bind_group(1, texture, &[]);
            }
            if !bound {
                pass.set_pipeline(pipeline);
                bound = true;
            }
            let first = u64::from(draw.first) * MESH_INSTANCE_BYTES;
            let last = first + u64::from(draw.count) * MESH_INSTANCE_BYTES;
            pass.set_vertex_buffer(0, Some(mesh.vbuf.slice(..)));
            pass.set_vertex_buffer(1, Some(instances.slice(first..last)));
            pass.set_index_buffer(mesh.ibuf.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed_indirect(&self.args, index as u64 * MESH_ARGS_BYTES);
        }
    }
}

struct MeshReach {
    life: f32,
    spawn: f32,
    speed: f32,
    force: f32,
}

fn mesh_reach(
    record: &GpuEmitterRecord,
    input: &GpuEmitterInput,
    mesh: &GpuParticleMesh,
    curves: &[[f32; 4]],
) -> MeshReach {
    let emitter = &input.emitter;
    let [_, high_speed, _, life] = record.speed_life;
    let speed = high_speed.max(0.0)
        + (emitter.parent_velocity * emitter.velocity_inheritance).length()
        + record.inherit[3].abs();
    let force = (emitter.local_force + emitter.global_force).length()
        + if record.options[0] & emitter_flags::BUOYANT != 0 {
            0.8
        } else {
            0.0
        };
    let [spawn_x, spawn_y, spawn_z, spawn_radius] = record.spawn;
    let born = glam::Vec3::new(spawn_x, spawn_y, spawn_z).length() + spawn_radius;
    let [base, _, growth, _] = record.size;
    let grown = base.max(base + growth * life).max(0.0);
    let size = grown
        * curves
            .iter()
            .skip(1)
            .step_by(2)
            .map(|sample| sample[1].max(sample[2]))
            .fold(0.0f32, f32::max);
    let reach = born + speed * life + 0.5 * force * life * life + mesh.radius * size;
    let frame = input.frame;
    let scale = frame
        .x_axis
        .length()
        .max(frame.y_axis.length())
        .max(frame.z_axis.length());
    let scale = if emitter.local_space.is_some() {
        scale.max(1.0)
    } else {
        1.0
    };
    let limit = |reach: f32| {
        if reach.is_finite() {
            reach.min(MESH_REACH_LIMIT)
        } else {
            MESH_REACH_LIMIT
        }
    };
    let unbounded = record.options[0] & emitter_flags::ATTRACTED != 0 || record.extra[0] != 0;
    MeshReach {
        life: if unbounded {
            MESH_REACH_LIMIT
        } else {
            limit(reach * scale)
        },
        spawn: limit((born + mesh.radius * size) * scale),
        speed: limit(speed),
        force: limit(force),
    }
}

const MESH_REACH_LIMIT: f32 = 4096.0;

const MESH_BOUNDS_WORDS: usize = 8;
const MESH_BOUNDS_BYTES: u64 = (MESH_BOUNDS_WORDS * 4) as u64;
const MESH_BOUNDS_SCALE: f32 = 16.0;
const MESH_BOUNDS_READBACKS: usize = 4;
const MESH_BOUNDS_STALE: u32 = 8;
const READBACK_IDLE: u8 = 0;
const READBACK_RECORDED: u8 = 1;
const READBACK_MAPPING: u8 = 2;
const READBACK_READY: u8 = 3;
const READBACK_FAILED: u8 = 4;

struct MeshBoundsReadback {
    buffer: wgpu::Buffer,
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
    keys: Vec<GpuEmitterKey>,
    frame: u32,
    clock: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct MeasuredMeshes {
    bounds: Option<(glam::Vec3, glam::Vec3)>,
    speed: f32,
    frame: u32,
    clock: f32,
}

impl MeasuredMeshes {
    fn read(words: &[i32], frame: u32, clock: f32) -> Self {
        let corner = |at: usize| {
            glam::Vec3::new(words[at] as f32, words[at + 1] as f32, words[at + 2] as f32)
                / MESH_BOUNDS_SCALE
        };
        Self {
            bounds: (words[7] > 0).then(|| (corner(0), corner(3))),
            speed: words[6].max(0) as f32 / MESH_BOUNDS_SCALE,
            frame,
            clock,
        }
    }

    fn reach(
        &self,
        seconds: f32,
        birth_speed: f32,
        force: f32,
        spawn: crate::render::scene::BoundingSphere,
    ) -> crate::render::scene::BoundingSphere {
        let margin = |speed: f32| speed * seconds + 0.5 * force * seconds * seconds;
        let born = spawn.radius + margin(birth_speed);
        let Some((low, high)) = self.bounds else {
            return crate::render::scene::BoundingSphere {
                center: spawn.center,
                radius: born,
            };
        };
        let moved = margin(self.speed);
        let low = (low - glam::Vec3::splat(moved)).min(spawn.center - born);
        let high = (high + glam::Vec3::splat(moved)).max(spawn.center + born);
        crate::render::scene::BoundingSphere {
            center: (low + high) * 0.5,
            radius: (high - low).length() * 0.5,
        }
    }
}

fn frames_after(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < u32::MAX / 2
}

fn mesh_reaches(
    draw: &GpuMeshDraw,
    (position, range, frustum): (glam::Vec3, f32, Option<crate::render::scene::Frustum>),
) -> bool {
    draw.reach.center.distance_squared(position) <= (range + draw.reach.radius).powi(2)
        && frustum.is_none_or(|frustum| frustum.intersects(draw.reach))
}

fn simulate_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    operators: u64,
) -> (wgpu::ComputePipeline, wgpu::ComputePipeline) {
    let source = super::operators::with_operators(GPU_PARTICLE_SIMULATE_SOURCE.get(), operators);
    let simulate_shader = crate::render::builtin_shaders::create_module(
        device,
        wgpu::ShaderModuleDescriptor {
            label: Some("gpu_particle_simulate"),
            source: crate::render::builtin_shaders::wgsl(source.into()),
        },
        operators == 0,
    );
    let compute_pipeline = |entry| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some(entry),
            layout: Some(layout),
            module: &simulate_shader,
            entry_point: Some(entry),
            compilation_options: Default::default(),
            cache: crate::render::gfx::pipeline_cache::current().as_ref(),
        })
    };
    (compute_pipeline("simulate"), compute_pipeline("sub_spawn"))
}

pub(crate) fn gpu_particle_pool(profile: &crate::settings::QualityProfile) -> u32 {
    if profile.gpu_particles {
        profile.particle_pool
    } else {
        0
    }
}

impl GpuParticlePipelines {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        model_bgl: &wgpu::BindGroupLayout,
        meshes: bool,
    ) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let simulate_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu_particle_simulate_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage_mut(1, wgpu::ShaderStages::COMPUTE),
                layout::storage(2, wgpu::ShaderStages::COMPUTE),
                layout::storage(3, wgpu::ShaderStages::COMPUTE),
                layout::uniform(4, compute),
                layout::storage_mut(5, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(6, wgpu::ShaderStages::COMPUTE),
                layout::uniform(7, compute),
            ],
        });
        let draw_stages = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu_particle_draw_bgl"),
            entries: &[
                layout::uniform(0, draw_stages),
                layout::storage(1, wgpu::ShaderStages::VERTEX),
                layout::storage(2, wgpu::ShaderStages::VERTEX),
                layout::storage(3, wgpu::ShaderStages::VERTEX),
            ],
        });
        let simulate_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu_particle_simulate"),
            bind_group_layouts: &[Some(camera_bgl), Some(&simulate_bgl)],
            immediate_size: 0,
        });
        let operators = super::operators::current();
        let (simulate, sub_spawn) = simulate_pipelines(device, &simulate_layout, operators);

        let draw_shader = crate::render::builtin_shaders::module(
            device,
            "gpu_particle_draw",
            GPU_PARTICLE_DRAW_SOURCE,
        );
        let draw_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu_particle_draw"),
            bind_group_layouts: &[Some(camera_bgl), Some(model_bgl), Some(&draw_bgl)],
            immediate_size: 0,
        });
        let premultiplied = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let draw_pipeline = |label, entry, targets: &[Option<wgpu::ColorTargetState>], samples| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&draw_layout),
                vertex: wgpu::VertexState {
                    module: &draw_shader,
                    entry_point: Some("vs_particle"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &draw_shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: (entry != "fs_distance").then_some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(DEPTH_NEARER_OR_EQUAL),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                multiview_mask: None,
                cache: crate::render::gfx::pipeline_cache::current().as_ref(),
            })
        };
        let scene_target = |blend| {
            [
                Some(wgpu::ColorTargetState {
                    format: HDR_FORMAT,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                None,
            ]
        };
        let blend = draw_pipeline(
            "gpu_particle_blend",
            "fs_blend",
            &scene_target(premultiplied),
            sample_count(),
        );
        let additive = draw_pipeline(
            "gpu_particle_additive",
            "fs_additive",
            &scene_target(premultiplied),
            sample_count(),
        );
        let single_sample = !scene_multisampled();
        let oit =
            single_sample.then(|| draw_pipeline("gpu_particle_oit", "fs_oit", &oit_targets(), 1));
        let motion = single_sample.then(|| {
            draw_pipeline(
                "gpu_particle_motion",
                "fs_motion",
                &[Some(wgpu::ColorTargetState {
                    format: MOTION_FORMAT,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::SrcAlpha,
                            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::REPLACE,
                    }),
                    write_mask: wgpu::ColorWrites::RED | wgpu::ColorWrites::GREEN,
                })],
                1,
            )
        });
        let distance = draw_pipeline(
            "gpu_particle_distance",
            "fs_distance",
            &[Some(wgpu::ColorTargetState {
                format: TRANSLUCENT_DISTANCE_FORMAT,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Min,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                }),
                write_mask: wgpu::ColorWrites::RED,
            })],
            1,
        );
        Self {
            simulate_bgl,
            simulate_layout,
            operators,
            simulate,
            sub_spawn,
            draw_bgl,
            blend,
            additive,
            oit,
            motion,
            distance,
            meshes: meshes.then(|| MeshPipelines::new(device)),
        }
    }

    pub(crate) fn for_profile(
        device: &wgpu::Device,
        adapter: &wgpu::Adapter,
        profile: &crate::settings::QualityProfile,
        camera_bgl: &wgpu::BindGroupLayout,
        model_bgl: &wgpu::BindGroupLayout,
    ) -> Option<Self> {
        let wanted = gpu_particle_pool(profile) > 0 && GpuParticles::supported(device);
        wanted.then(|| {
            let meshes = mesh_particles_supported(device, adapter);
            Self::new(device, camera_bgl, model_bgl, meshes)
        })
    }
}

impl GpuParticles {
    pub(crate) fn take_over_clock(&self, old: &GpuParticles) {
        self.clock.set(old.clock.get());
        self.frame_seconds.set(old.frame_seconds.get());
    }

    pub(crate) fn supported(device: &wgpu::Device) -> bool {
        device.limits().max_storage_buffers_per_shader_stage >= 7
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        pipelines: GpuParticlePipelines,
        emission_grid: &wgpu::Buffer,
        pool_capacity: u32,
    ) -> Self {
        let pool_capacity = pool_capacity.max(MIN_RING);
        let storage_buffer = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size.max(16),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | usage,
                mapped_at_creation: false,
            })
        };
        let pool = storage_buffer(
            "gpu_particle_pool",
            u64::from(pool_capacity) * std::mem::size_of::<GpuParticleSlot>() as u64,
            wgpu::BufferUsages::COPY_SRC,
        );
        let emitters = storage_buffer(
            "gpu_particle_emitters",
            (MAX_GPU_EMITTERS * std::mem::size_of::<GpuEmitterRecord>()) as u64,
            wgpu::BufferUsages::empty(),
        );
        let curves = storage_buffer(
            "gpu_particle_curves",
            ((SURFACE_BASE + SURFACE_EMITTERS * SURFACE_POINTS * 2) * 16) as u64,
            wgpu::BufferUsages::empty(),
        );
        let colliders = buffers::uniform(
            device,
            "gpu_particle_colliders",
            (MAX_PARTICLE_COLLIDERS * std::mem::size_of::<GpuParticleCollider>()) as u64,
        );
        let sub_queue = storage_buffer(
            "gpu_particle_sub_queue",
            16 + (MAX_GPU_EMITTERS * 4) as u64 + u64::from(SUB_SPAWN_CAPACITY) * 32,
            wgpu::BufferUsages::empty(),
        );
        let attractors = buffers::uniform(
            device,
            "gpu_particle_attractors",
            (MAX_PARTICLE_ATTRACTORS * std::mem::size_of::<GpuAttractor>()) as u64,
        );
        let frame_buf = buffers::uniform(
            device,
            "gpu_particle_frame",
            std::mem::size_of::<GpuParticleFrameUniform>() as u64,
        );

        fn buffer(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            bind::buffer(binding, buffer)
        }
        let simulate_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gpu_particle_simulate_bg"),
            layout: &pipelines.simulate_bgl,
            entries: &[
                buffer(0, &frame_buf),
                buffer(1, &pool),
                buffer(2, &emitters),
                buffer(3, &curves),
                buffer(4, &attractors),
                buffer(5, &sub_queue),
                buffer(6, emission_grid),
                buffer(7, &colliders),
            ],
        });
        let draw_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gpu_particle_draw_bg"),
            layout: &pipelines.draw_bgl,
            entries: &[
                buffer(0, &frame_buf),
                buffer(1, &pool),
                buffer(2, &emitters),
                buffer(3, &curves),
            ],
        });
        let meshes = GpuMeshParticles::new(
            device,
            pipelines.meshes.clone(),
            &frame_buf,
            &pool,
            &emitters,
            &curves,
        );
        Self {
            pool_capacity,
            _pool: pool,
            emitters,
            curves,
            attractors,
            colliders,
            collider_count: Cell::new(0),
            surface_written: vec![None; SURFACE_EMITTERS],
            pipelines,
            frame_buf,
            sub_queue,
            simulate_bg,
            draw_bg,
            layout: RingLayout::new(pool_capacity),
            history: Default::default(),
            written_curves: Vec::new(),
            baked_from: Vec::new(),
            emitter_count: Cell::new(0),
            attractor_count: Cell::new(0),
            slots_used: Cell::new(0),
            draws: RefCell::new(Vec::new()),
            clock: Cell::new(0.0),
            frame_seconds: Cell::new(0.0),
            frame_index: Cell::new(0),
            fog_emission: Cell::new(false),
            grid_dirty: Cell::new(false),
            ring_slots: Cell::new(0),
            meshes,
        }
    }

    pub(crate) fn pool_capacity(&self) -> u32 {
        self.pool_capacity
    }

    pub(crate) fn ring_slots(&self) -> u32 {
        self.ring_slots.get()
    }

    pub(crate) fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &[GpuEmitterInput],
        attractors: &[GpuAttractor],
        colliders: &[GpuParticleCollider],
        camera: glam::Vec3,
        seconds: f32,
    ) {
        let operators = super::operators::current();
        let pipelines = &mut self.pipelines;
        if operators != pipelines.operators {
            (pipelines.simulate, pipelines.sub_spawn) =
                simulate_pipelines(device, &pipelines.simulate_layout, operators);
            pipelines.operators = operators;
        }
        let colliders = &colliders[..colliders.len().min(MAX_PARTICLE_COLLIDERS)];
        if !colliders.is_empty() {
            queue.write_buffer(&self.colliders, 0, bytemuck::cast_slice(colliders));
        }
        self.collider_count.set(colliders.len() as u32);
        let mut surface_slots = 0;
        let live: std::collections::HashSet<GpuEmitterKey> = inputs
            .iter()
            .take(MAX_GPU_EMITTERS)
            .map(|input| input.key)
            .collect();
        self.layout.retain(&live);
        self.history.retain(|key, _| live.contains(key));
        self.meshes.collect_bounds();
        self.meshes.measured.retain(|key, _| live.contains(key));
        let mut placed: Vec<(usize, [u32; 2], bool)> = Vec::new();
        for (index, input) in inputs.iter().enumerate().take(MAX_GPU_EMITTERS) {
            if let Some((ring, fresh)) = self.layout.place(input.key, input.demand) {
                placed.push((index, ring, fresh));
            }
        }
        placed.sort_by_key(|(_, ring, _)| ring[0]);
        let index_of: std::collections::HashMap<GpuEmitterKey, u32> = placed
            .iter()
            .enumerate()
            .map(|(record, (input, _, _))| (inputs[*input].key, record as u32))
            .collect();
        let mut records = Vec::with_capacity(placed.len());
        let mut draws = Vec::with_capacity(placed.len());
        let mut mesh_draws = Vec::new();
        let mut mesh_records = Vec::new();
        let mut mesh_instances = 0u32;
        let mut fog_emission = false;
        let mut ring_slots = 0;
        if self.written_curves.len() < placed.len() {
            self.written_curves
                .resize(placed.len(), [[f32::NAN; 4]; PARTICLE_CURVE_SAMPLES * 2]);
            self.baked_from.resize(placed.len(), None);
        }
        for (record_index, (input_index, ring, fresh)) in placed.iter().enumerate() {
            let input = &inputs[*input_index];
            if *fresh || input.clear {
                self.meshes.measured.remove(&input.key);
            }
            let history = self.history.get(&input.key).copied();
            let head = if *fresh {
                0
            } else {
                history.map_or(0, |history| history.head)
            };
            let previous_frame = history.map_or(input.frame, |history| history.frame);
            let births = input.births.min(ring[1]);
            let sub_index = input
                .style
                .sub_emitter
                .and_then(|key| index_of.get(&key).copied());
            let mut surface = [0, 0];
            if let Some(points) = input.surface.as_ref().filter(|points| !points.is_empty())
                && surface_slots < SURFACE_EMITTERS
            {
                let slot = surface_slots;
                surface_slots += 1;
                let count = points.len().min(SURFACE_POINTS);
                let first = SURFACE_BASE + slot * SURFACE_POINTS * 2;
                let written = self.surface_written[slot]
                    .as_ref()
                    .is_some_and(|written| std::sync::Arc::ptr_eq(written, points));
                if !written {
                    queue.write_buffer(
                        &self.curves,
                        (first * 16) as u64,
                        bytemuck::cast_slice(&points[..count]),
                    );
                    self.surface_written[slot] = Some(std::sync::Arc::clone(points));
                }
                surface = [first as u32, count as u32];
            }
            records.push(emitter_record(
                input,
                previous_frame,
                *ring,
                head,
                births,
                input.clear || *fresh,
                sub_index,
                surface,
            ));
            self.history.insert(
                input.key,
                EmitterHistory {
                    head: (head + births) % ring[1].max(1),
                    frame: input.frame,
                },
            );
            let kind = input.emitter.kind;
            let custom = kind == effects::ParticleKind::Custom;
            let baked = self.baked_from[record_index]
                .as_ref()
                .is_some_and(|(was, curves)| {
                    *was == kind
                        && (!custom
                            || std::sync::Arc::ptr_eq(curves, &input.emitter.custom_curves)
                            || **curves == *input.emitter.custom_curves)
                });
            if !baked {
                let curves = bake_curves(&input.emitter);
                if self.written_curves[record_index] != curves {
                    queue.write_buffer(
                        &self.curves,
                        (record_index * PARTICLE_CURVE_SAMPLES * 2 * 16) as u64,
                        bytemuck::cast_slice(&curves),
                    );
                    self.written_curves[record_index] = curves;
                }
                self.baked_from[record_index] = Some((kind, input.emitter.custom_curves.clone()));
            }
            fog_emission |= input.style.volumetric_emission > 0.0;
            ring_slots += ring[1];
            let position = input.frame.w_axis.truncate();
            let mesh = input.mesh.filter(|_| self.meshes.compute.is_some());
            if let Some(mesh) = mesh {
                mesh_records.push(GpuMeshDrawRecord {
                    ring: [ring[0], ring[1], record_index as u32, mesh_instances],
                    mesh: [mesh.index_count, mesh.radius.to_bits(), 0, 0],
                });
                let reach = mesh_reach(
                    &records[record_index],
                    input,
                    &mesh,
                    &self.written_curves[record_index],
                );
                let lifelong = crate::render::scene::BoundingSphere {
                    center: position,
                    radius: reach.life,
                };
                let measured = self
                    .meshes
                    .measured
                    .get(&input.key)
                    .filter(|_| input.emitter.local_space.is_none())
                    .filter(|_| records[record_index].extra[0] == 0)
                    .filter(|_| {
                        attractors.is_empty()
                            || records[record_index].options[0] & emitter_flags::ATTRACTED == 0
                    })
                    .filter(|measured| {
                        self.frame_index.get().wrapping_sub(measured.frame) <= MESH_BOUNDS_STALE
                    })
                    .map(|measured| {
                        let elapsed = (self.clock.get() - measured.clock).max(0.0)
                            + 2.0 * seconds.max(1.0 / 30.0);
                        let spawn = crate::render::scene::BoundingSphere {
                            center: position,
                            radius: reach.spawn,
                        };
                        measured.reach(elapsed, reach.speed, reach.force, spawn)
                    });
                mesh_draws.push(GpuMeshDraw {
                    key: input.key,
                    mesh: mesh.key,
                    texture: input.texture,
                    shadow: mesh.shadow,
                    first: mesh_instances,
                    count: ring[1],
                    reach: measured
                        .filter(|measured| measured.radius < lifelong.radius)
                        .unwrap_or(lifelong),
                });
                mesh_instances += ring[1];
            }
            draws.push(GpuEmitterDraw {
                texture: input.texture,
                ring: *ring,
                emission: input.style.light_emission.clamp(0.0, 1.0),
                distance: position.distance_squared(camera),
                mesh: mesh.is_some(),
            });
        }
        if !records.is_empty() {
            queue.write_buffer(&self.emitters, 0, bytemuck::cast_slice(&records));
        }
        draws.sort_by(|a, b| b.distance.total_cmp(&a.distance));
        *self.draws.borrow_mut() = draws;
        self.place_meshes(device, queue, mesh_records, mesh_draws, mesh_instances);
        self.emitter_count.set(records.len() as u32);
        self.slots_used.set(self.layout.used());
        self.ring_slots.set(ring_slots);
        self.fog_emission.set(fog_emission);

        let mut attractors = attractors.to_vec();
        if attractors.len() > MAX_PARTICLE_ATTRACTORS {
            attractors.sort_by(|a, b| {
                a.position()
                    .distance_squared(camera)
                    .total_cmp(&b.position().distance_squared(camera))
            });
            attractors.truncate(MAX_PARTICLE_ATTRACTORS);
        }
        if !attractors.is_empty() {
            queue.write_buffer(&self.attractors, 0, bytemuck::cast_slice(&attractors));
        }
        self.attractor_count.set(attractors.len() as u32);
        self.frame_seconds.set(seconds.max(0.0));
        self.clock.set(self.clock.get() + seconds.max(0.0));
        queue.write_buffer(&self.sub_queue, 0, bytemuck::bytes_of(&[0u32; 4]));
    }

    fn place_meshes(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        records: Vec<GpuMeshDrawRecord>,
        draws: Vec<GpuMeshDraw>,
        instances: u32,
    ) {
        let meshes = &mut self.meshes;
        if let Some(compute) = meshes.compute.as_mut()
            && instances > meshes.capacity
        {
            meshes.capacity = instances.next_power_of_two();
            meshes.instances = GpuMeshParticles::instance_buffer(device, meshes.capacity);
            meshes.shadow_instances = GpuMeshParticles::instance_buffer(device, meshes.capacity);
            compute.bind_group = GpuMeshParticles::bind_group(
                device,
                &compute.pipelines.layout,
                [
                    &self.frame_buf,
                    &self._pool,
                    &self.emitters,
                    &self.curves,
                    &meshes.records,
                    &meshes.instances,
                    &meshes.args,
                    &meshes.shadow_instances,
                    &meshes.bounds,
                ],
            );
            meshes.current.set(false);
        }
        if records != meshes.written {
            if !records.is_empty() {
                queue.write_buffer(&meshes.records, 0, bytemuck::cast_slice(&records));
            }
            meshes.written = records;
            meshes.current.set(false);
        }
        meshes.widest = draws.iter().map(|draw| draw.count).max().unwrap_or(0);
        meshes.draws = draws;
    }

    pub(crate) fn active(&self) -> bool {
        self.emitter_count.get() > 0
    }

    #[cfg(feature = "render-atmosphere")]
    pub(crate) fn fog_emission(&self) -> bool {
        self.active() && self.fog_emission.get()
    }

    pub(crate) fn simulate(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        camera_bg: &wgpu::BindGroup,
        emission_grid: &wgpu::Buffer,
        view_proj: glam::Mat4,
        eye: glam::Vec3,
        depth: bool,
        realistic: bool,
        fog: Option<([[f32; 4]; 4], f32)>,
        pixels_high: f32,
    ) {
        if !self.active() {
            return;
        }
        let frame = self.frame_index.get().wrapping_add(1);
        self.frame_index.set(frame);
        let mut flags = 0;
        if depth {
            flags |= PARTICLE_FRAME_DEPTH;
        }
        if realistic {
            flags |= PARTICLE_FRAME_REALISTIC;
        }
        let glow = fog.filter(|_| self.fog_emission.get());
        if glow.is_some() {
            flags |= PARTICLE_FRAME_FOG_EMISSION;
        }
        let (fog_ray_to_clip, reach) = glow.unwrap_or(([[0.0; 4]; 4], 0.0));
        let [gx, gy, gz] = PARTICLE_EMISSION_GRID;
        let uniform = GpuParticleFrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            inverse_view_proj: view_proj.inverse().to_cols_array_2d(),
            fog_ray_to_clip,
            time: [
                self.frame_seconds.get(),
                self.clock.get(),
                self.emitter_count.get() as f32,
                self.attractor_count.get() as f32,
            ],
            counts: [self.slots_used.get(), flags, SUB_SPAWN_CAPACITY, frame],
            fog: [reach, FOG_EMISSION_SCALE, pixels_high, 0.0],
            grid: [gx, gy, gz, gx * gy * gz],
            eye: eye.extend(1.0).to_array(),
            world: [
                self.collider_count.get(),
                self.meshes.draws.len() as u32,
                0,
                0,
            ],
        };
        queue.write_buffer(&self.frame_buf, 0, bytemuck::bytes_of(&uniform));
        if glow.is_some() || self.grid_dirty.get() {
            encoder.clear_buffer(emission_grid, 0, None);
        }
        self.grid_dirty.set(glow.is_some());
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu_particles"),
            timestamp_writes: crate::render::gpu_scopes::compute("gpu_particles"),
        });
        pass.set_bind_group(0, camera_bg, &[]);
        pass.set_bind_group(1, &self.simulate_bg, &[]);
        pass.set_pipeline(&self.pipelines.simulate);
        let groups = self.slots_used.get().div_ceil(64);
        let wide = groups.min(65_535);
        pass.dispatch_workgroups(wide, groups.div_ceil(65_535), 1);
        pass.set_pipeline(&self.pipelines.sub_spawn);
        pass.dispatch_workgroups(SUB_SPAWN_CAPACITY.div_ceil(64), 1, 1);
        self.meshes.write(&mut pass);
        drop(pass);
        self.meshes.copy_bounds(encoder, frame, self.clock.get());
    }

    pub(crate) fn after_submit(&self) {
        self.meshes.after_submit();
    }

    pub(crate) fn draw_meshes<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
        pipeline: &'a wgpu::RenderPipeline,
    ) {
        if self.active() && self.meshes.current.get() {
            self.meshes.draw(pass, batcher, pipeline, true, |_| true);
        }
    }

    pub(crate) fn draw_mesh_shadows<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        batcher: &'a ParticleBatcher,
        pipeline: &'a wgpu::RenderPipeline,
        light: Option<(glam::Vec3, f32, Option<crate::render::scene::Frustum>)>,
    ) {
        if !self.active() || !self.meshes.current.get() {
            return;
        }
        self.meshes.draw(pass, batcher, pipeline, false, |draw| {
            draw.shadow && light.is_none_or(|light| mesh_reaches(draw, light))
        });
    }

    pub(crate) fn has_mesh_shadows(&self) -> bool {
        self.active()
            && self.meshes.current.get()
            && self.meshes.draws.iter().any(|draw| draw.shadow)
    }

    pub(crate) fn mesh_shadow_reach(
        &self,
    ) -> impl Iterator<Item = crate::render::scene::BoundingSphere> + '_ {
        let active = self.has_mesh_shadows();
        self.meshes
            .draws
            .iter()
            .filter(move |draw| active && draw.shadow)
            .map(|draw| draw.reach)
    }

    pub(crate) fn mesh_shadows_near(
        &self,
        light: (glam::Vec3, f32, Option<crate::render::scene::Frustum>),
    ) -> bool {
        self.active()
            && self.meshes.current.get()
            && self
                .meshes
                .draws
                .iter()
                .any(|draw| draw.shadow && mesh_reaches(draw, light))
    }

    fn texture(textures: &ParticleBatcher, key: u32) -> Option<&wgpu::BindGroup> {
        textures
            .textures
            .get(&key)
            .or_else(|| textures.textures.get(&1))
    }

    pub(crate) fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
        oit: bool,
    ) {
        if !self.active() {
            return;
        }
        pass.set_bind_group(2, &self.draw_bg, &[]);
        pass.set_pipeline(if oit {
            &self.pipelines.additive
        } else {
            &self.pipelines.blend
        });
        for draw in self.draws.borrow().iter() {
            if draw.mesh || (oit && draw.emission <= 0.0) {
                continue;
            }
            let Some(bind_group) = Self::texture(textures, draw.texture) else {
                continue;
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..4, draw.ring[0]..draw.ring[0] + draw.ring[1]);
        }
    }

    pub(crate) fn has_oit_draws(&self) -> bool {
        self.pipelines.oit.is_some()
            && self.active()
            && self
                .draws
                .borrow()
                .iter()
                .any(|draw| !draw.mesh && draw.emission < 1.0)
    }

    pub(crate) fn draw_oit<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
    ) {
        let Some(pipeline) = &self.pipelines.oit else {
            return;
        };
        if !self.active() {
            return;
        }
        pass.set_bind_group(2, &self.draw_bg, &[]);
        pass.set_pipeline(pipeline);
        for draw in self.draws.borrow().iter() {
            if draw.mesh || draw.emission >= 1.0 {
                continue;
            }
            let Some(bind_group) = Self::texture(textures, draw.texture) else {
                continue;
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..4, draw.ring[0]..draw.ring[0] + draw.ring[1]);
        }
    }

    pub(crate) fn draw_motion<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
    ) {
        let Some(pipeline) = &self.pipelines.motion else {
            return;
        };
        pass.set_bind_group(2, &self.draw_bg, &[]);
        pass.set_pipeline(pipeline);
        for draw in self.draws.borrow().iter().filter(|draw| !draw.mesh) {
            let Some(bind_group) = Self::texture(textures, draw.texture) else {
                continue;
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..4, draw.ring[0]..draw.ring[0] + draw.ring[1]);
        }
    }

    pub(crate) fn has_motion_pipeline(&self) -> bool {
        self.pipelines.motion.is_some()
    }

    pub(crate) fn draw_distance<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        textures: &'a ParticleBatcher,
    ) {
        pass.set_bind_group(2, &self.draw_bg, &[]);
        pass.set_pipeline(&self.pipelines.distance);
        for draw in self.draws.borrow().iter().filter(|draw| !draw.mesh) {
            let Some(bind_group) = Self::texture(textures, draw.texture) else {
                continue;
            };
            pass.set_bind_group(1, bind_group, &[]);
            pass.draw(0..4, draw.ring[0]..draw.ring[0] + draw.ring[1]);
        }
    }
}

pub fn builtin_particle_texture(kind: effects::ParticleKind) -> u32 {
    1 + kind.texture().index() as u32
}

pub fn preset_style(kind: effects::ParticleKind) -> GpuEmitterStyle {
    let additive = kind.blend() == effects::BlendMode::Additive;
    GpuEmitterStyle {
        light_emission: if additive { 1.0 } else { 0.0 },
        light_influence: if additive { 0.0 } else { 1.0 },
        ..GpuEmitterStyle::default()
    }
}

const EXPLOSION_KEYS: u64 = 1 << 62;
const EXPLOSION_SECONDS: f32 = 3.5;
const MAX_RING_DEMAND: u32 = 65_536;

#[derive(Clone, Debug)]
struct GpuExplosion {
    key: u64,
    emitters: [effects::Emitter; 4],
    age: f32,
}

#[derive(Default)]
pub struct GpuEmitterBook {
    last: Vec<GpuEmitterInput>,
    retired: Vec<(GpuEmitterInput, f32)>,
    explosions: Vec<GpuExplosion>,
    next_explosion: u64,
}

impl GpuEmitterBook {
    pub fn explode(&mut self, position: glam::Vec3) {
        self.next_explosion = self.next_explosion.wrapping_add(1);
        self.explosions.push(GpuExplosion {
            key: EXPLOSION_KEYS | self.next_explosion,
            emitters: effects::explosion_emitters(position),
            age: 0.0,
        });
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn finish(
        &mut self,
        mut inputs: Vec<GpuEmitterInput>,
        seconds: f32,
    ) -> Vec<GpuEmitterInput> {
        let live: std::collections::HashSet<GpuEmitterKey> =
            inputs.iter().map(|input| input.key).collect();
        for input in self.last.drain(..) {
            if live.contains(&input.key) || input.emitter.local_space.is_some() {
                continue;
            }
            let life = input.emitter.life.y.max(input.emitter.lifetime);
            self.retired.push((input, life));
        }
        self.last = inputs.clone();
        self.retired.retain_mut(|(input, left)| {
            *left -= seconds;
            *left > 0.0 && !live.contains(&input.key)
        });
        for (input, _) in &self.retired {
            let mut kept = input.clone();
            kept.births = 0;
            kept.clear = false;
            inputs.push(kept);
        }
        self.explosions
            .retain(|explosion| explosion.age < EXPLOSION_SECONDS);
        for explosion in &mut self.explosions {
            let first = explosion.age == 0.0;
            explosion.age += seconds.max(1e-4);
            for (part, emitter) in explosion.emitters.iter_mut().enumerate() {
                let births = if first { emitter.births(1.0) } else { 0 };
                let demand = (emitter.rate.ceil() as u32).max(MIN_RING);
                inputs.push(GpuEmitterInput {
                    key: GpuEmitterKey {
                        instance: explosion.key,
                        part: part as u8,
                    },
                    frame: glam::Mat4::from_translation(emitter.position),
                    births,
                    style: preset_style(emitter.kind),
                    texture: builtin_particle_texture(emitter.kind),
                    clear: false,
                    demand,
                    emitter: emitter.clone(),
                    surface: None,
                    mesh: None,
                });
            }
        }
        let asks: Vec<(GpuEmitterKey, u32)> = inputs
            .iter()
            .filter_map(|input| {
                let child = input.style.sub_emitter?;
                Some((
                    child,
                    input.demand.saturating_mul(input.style.sub_count.max(1)),
                ))
            })
            .collect();
        for (child, demand) in asks {
            for input in inputs.iter_mut().filter(|input| input.key == child) {
                input.demand = input.demand.max(demand);
            }
        }
        for input in &mut inputs {
            input.demand = input.demand.min(MAX_RING_DEMAND);
        }
        inputs
    }
}

impl Gfx {
    pub fn gpu_particles_available(&self) -> bool {
        let profile = crate::settings::current().profile();
        gpu_particle_pool(&profile) > 0 && GpuParticles::supported(&self.device)
    }

    pub fn gpu_mesh_particles_available(&self) -> bool {
        self.gpu_particles_available() && self.gpu_mesh_particles_supported()
    }

    fn gpu_mesh_particles_supported(&self) -> bool {
        self.adapter
            .as_ref()
            .is_some_and(|adapter| mesh_particles_supported(&self.device, adapter))
    }

    pub fn ready_gpu_particles(&mut self) -> bool {
        let pool = gpu_particle_pool(&crate::settings::current().profile());
        if pool == 0 || !GpuParticles::supported(&self.device) {
            self.gpu_particles = None;
            return false;
        }
        if self
            .gpu_particles
            .as_ref()
            .is_none_or(|particles| particles.pool_capacity() != pool.max(MIN_RING))
        {
            let meshes = self.gpu_mesh_particles_supported();
            let pipelines = self.gpu_particle_pipelines.get_or_insert_with(|| {
                GpuParticlePipelines::new(&self.device, &self.camera_bgl, &self.model_bgl, meshes)
            });
            let pipelines = pipelines.clone();
            self.gpu_particles = Some(GpuParticles::new(
                &self.device,
                pipelines,
                self.fog_particle_emission(),
                pool,
            ));
        }
        true
    }

    pub fn set_gpu_particles(
        &mut self,
        inputs: &[GpuEmitterInput],
        attractors: &[GpuAttractor],
        colliders: &[GpuParticleCollider],
        camera: glam::Vec3,
        seconds: f32,
    ) {
        let on = gpu_particle_pool(&crate::settings::current().profile()) > 0;
        let idle = on
            && inputs.is_empty()
            && self
                .gpu_particles
                .as_ref()
                .is_none_or(|particles| !particles.active());
        if idle || !self.ready_gpu_particles() {
            #[cfg(feature = "render-atmosphere")]
            self.volumetric_fog.set_particle_glow(false);
            return;
        }
        let particles = self.gpu_particles.as_mut().expect("made above");
        particles.update(
            &self.device,
            &self.queue,
            inputs,
            attractors,
            colliders,
            camera,
            seconds,
        );
        #[cfg(feature = "render-atmosphere")]
        self.volumetric_fog
            .set_particle_glow(particles.fog_emission());
    }

    pub fn gpu_particle_slots(&self) -> u32 {
        self.gpu_particles
            .as_ref()
            .filter(|particles| particles.active())
            .map_or(0, GpuParticles::ring_slots)
    }
}

#[cfg(test)]
mod tests;
