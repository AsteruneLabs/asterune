use rustc_hash::FxHashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};

use crate::mesh::Vertex;
use crate::render::geometry::bundle::{StaticInstance, WorldRenderBundle};
use crate::render::terrain::surface::TerrainMaterials;
use crate::render::{Geometry, GpuMesh, TerrainScene, buffers};

/// Group 3 of a ray-traced pass. Must match `ray_tracing.wgsl`.
pub(crate) fn ray_tracing_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let compute = wgpu::ShaderStages::COMPUTE;
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: compute,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("ray_tracing_bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: compute,
                ty: wgpu::BindingType::AccelerationStructure {
                    vertex_return: false,
                },
                count: None,
            },
            storage(1),
            storage(2),
            storage(3),
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: compute,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: compute,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: compute,
                ty: wgpu::BindingType::AccelerationStructure {
                    vertex_return: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: compute,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

const TEXTURE_SIZE: u32 = 128;
const TEXTURE_LAYERS: u32 = 512;
const TEXTURE_IDLE_FRAMES: u64 = 600;
const TEXTURE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

struct Textures {
    array: wgpu::Texture,
    view: wgpu::TextureView,
    layers: u32,
    slots: FxHashMap<wgpu::TextureView, (u32, u64)>,
    free: Vec<u32>,
    next: u32,
    resample: wgpu::ComputePipeline,
    resample_layout: wgpu::BindGroupLayout,
    linear: wgpu::Sampler,
}

impl Textures {
    fn new(device: &wgpu::Device) -> Self {
        let (array, view) = Self::array(device, 16);
        let resample_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ray_tracing_resample_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: TEXTURE_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "ray_tracing_resample",
            wgsl!("ray_tracing_resample"),
        );
        let resample = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ray_tracing_resample"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("ray_tracing_resample_layout"),
                    bind_group_layouts: &[Some(&resample_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("resample"),
            compilation_options: Default::default(),
            cache: None,
        });
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ray_tracing_linear"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            array,
            view,
            layers: 16,
            slots: FxHashMap::default(),
            free: Vec::new(),
            next: 0,
            resample,
            resample_layout,
            linear,
        }
    }

    fn array(device: &wgpu::Device, layers: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let array = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ray_tracing_textures"),
            size: wgpu::Extent3d {
                width: TEXTURE_SIZE,
                height: TEXTURE_SIZE,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TEXTURE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = array.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        (array, view)
    }

    fn touch(&mut self, texture: &wgpu::TextureView, frame: u64) {
        if let Some((_, used)) = self.slots.get_mut(texture) {
            *used = frame;
        }
    }

    fn layer(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::TextureView,
        frame: u64,
        replaced: &mut bool,
    ) -> Option<u32> {
        if let Some((layer, used)) = self.slots.get_mut(texture) {
            *used = frame;
            return Some(*layer);
        }
        let layer = match self.free.pop() {
            Some(layer) => layer,
            None if self.next < TEXTURE_LAYERS.min(device.limits().max_texture_array_layers) => {
                self.next += 1;
                self.next - 1
            }
            None => return None,
        };
        if layer >= self.layers {
            let layers = (self.layers * 2)
                .min(TEXTURE_LAYERS)
                .min(device.limits().max_texture_array_layers);
            let (array, view) = Self::array(device, layers);
            encoder.copy_texture_to_texture(
                self.array.as_image_copy(),
                array.as_image_copy(),
                wgpu::Extent3d {
                    width: TEXTURE_SIZE,
                    height: TEXTURE_SIZE,
                    depth_or_array_layers: self.layers,
                },
            );
            self.array = array;
            self.view = view;
            self.layers = layers;
            *replaced = true;
        }
        let target = self.array.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_array_layer: layer,
            array_layer_count: Some(1),
            ..Default::default()
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ray_tracing_resample_bg"),
            layout: &self.resample_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.linear),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&target),
                },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ray_tracing_resample"),
            timestamp_writes: crate::render::gpu_scopes::compute("ray_tracing_resample"),
        });
        pass.set_pipeline(&self.resample);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(TEXTURE_SIZE / 8, TEXTURE_SIZE / 8, 1);
        drop(pass);
        self.slots.insert(texture.clone(), (layer, frame));
        Some(layer)
    }

    fn wear(
        &mut self,
        rt: &mut RtInstance,
        mesh: &GpuMesh,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frame: u64,
        replaced: &mut bool,
    ) {
        if let Some(texture) = mesh.colour_texture() {
            let layer = self.layer(device, encoder, texture, frame, replaced);
            rt.geometry[2] = layer.map_or(0, |layer| layer + 1);
        }
        if let Some(mask) = mesh.emission_mask() {
            let layer = self.layer(device, encoder, mask, frame, replaced);
            rt.geometry[3] = layer.map_or(0, |layer| (layer + 1) << 1);
        }
    }

    fn collect(&mut self, frame: u64) {
        let free = &mut self.free;
        self.slots.retain(|_, (layer, used)| {
            let keep = frame.saturating_sub(*used) <= TEXTURE_IDLE_FRAMES;
            if !keep {
                free.push(*layer);
            }
            keep
        });
    }
}

/// One TLAS instance's record. Must match `RtInstance` in
/// `ray_tracing.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Default)]
struct RtInstance {
    base_color: [f32; 4],
    part_params: [f32; 4],
    part_meta: [u32; 4],
    geometry: [u32; 4],
}

const GEOMETRY_TERRAIN: u32 = 1;

const MASK_WORLD: u8 = 1;
const MASK_CHARACTER: u8 = 2;

struct Region {
    source: Weak<Geometry>,
    vertex: u32,
    index: u32,
    blas: wgpu::Blas,
    packing: Packing,
    pose: u64,
    pose_elapsed: f32,
}

const SKINNED_BLAS_INTERVAL: f32 = 1.0 / 60.0;

enum Packing {
    Loose(u64),
    Measured,
    Copied(wgpu::Blas),
    Done,
}

const RT_PACK_FRAMES: u64 = 16;

struct PendingBlas {
    key: usize,
    size: wgpu::BlasTriangleGeometrySizeDescriptor,
}

#[derive(Default)]
struct Pool {
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    vertex_bytes: u64,
    index_bytes: u64,
    regions: FxHashMap<usize, Region>,
    copies: Option<Copies>,
    generation: u64,
}

struct Copies {
    frame: u64,
    landed: Option<Arc<AtomicBool>>,
}

impl Pool {
    fn pack(&mut self, queue: &wgpu::Queue, frame: u64) -> bool {
        if let Some(copies) = &mut self.copies {
            match &copies.landed {
                None if frame > copies.frame => {
                    let landed = Arc::new(AtomicBool::new(false));
                    copies.landed = Some(landed.clone());
                    queue.on_submitted_work_done(move || landed.store(true, Ordering::Release));
                }
                Some(landed) if landed.load(Ordering::Acquire) => {
                    self.copies = None;
                    for region in self.regions.values_mut() {
                        if let Packing::Copied(packed) = &region.packing {
                            region.blas = packed.clone();
                            region.packing = Packing::Done;
                        }
                    }
                    return true;
                }
                _ => {}
            }
            return false;
        }
        if !frame.is_multiple_of(RT_PACK_FRAMES) {
            return false;
        }
        let mut copied = false;
        for region in self.regions.values_mut() {
            match region.packing {
                Packing::Loose(built) if frame - built >= RT_PACK_FRAMES => {
                    region.blas.prepare_compaction_async(|_| {});
                    region.packing = Packing::Measured;
                }
                Packing::Measured if region.blas.ready_for_compaction() => {
                    region.packing = Packing::Copied(queue.compact_blas(&region.blas));
                    copied = true;
                }
                _ => {}
            }
        }
        self.copies = copied.then_some(Copies {
            frame,
            landed: None,
        });
        false
    }
}

struct Tlas {
    tlas: wgpu::Tlas,
    capacity: u32,
}

#[derive(Default)]
struct RtState {
    pool: Pool,
    static_tlas: Option<wgpu::Tlas>,
    /// The static TLAS was made but no build of it has been recorded yet: a
    /// frame that makes it may end before building (nothing to trace yet, no
    /// pool), and it must not be bound until a later frame builds it.
    static_unbuilt: bool,
    tlas: Option<Tlas>,
    records: Option<wgpu::Buffer>,
    static_key: Option<(u64, u64, u32, u64, u64)>,
    static_uploaded: Option<(u64, u64, u32, u64, u64)>,
    terrain_look: Option<Box<TerrainMaterials>>,
    static_records: Vec<RtInstance>,
    used: u32,
    moving_built_empty: bool,
    moving_signature: Vec<(usize, u64, u64, usize)>,
    moving_key: Option<(usize, u64, u64)>,
    moving_records: Vec<RtInstance>,
    moving_slots: Vec<u32>,
    tlas_serial: u64,
    ensured: Option<(u64, u64, u64)>,
    bind_group: Option<wgpu::BindGroup>,
    frame: u64,
    stationary: StationaryMembers,
    split: Option<MeshSplit>,
}

struct MeshSplit {
    fingerprint: u64,
    stationary: Vec<u32>,
    dynamic: Vec<u32>,
    stationary_hash: u64,
    textures: Vec<wgpu::TextureView>,
}

fn split_fingerprint(meshes: &[&GpuMesh]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = rustc_hash::FxHasher::default();
    meshes.len().hash(&mut hasher);
    for mesh in meshes {
        (std::ptr::from_ref::<GpuMesh>(mesh) as usize).hash(&mut hasher);
        mesh.id.hash(&mut hasher);
        (Rc::as_ptr(&mesh.geometry) as usize).hash(&mut hasher);
        let stationary_candidate = mesh.static_shadow && mesh.geometry.previous.is_none();
        (stationary_candidate, mesh.written.borrow().is_some()).hash(&mut hasher);
        if stationary_candidate {
            mesh.shadow_revision.get().hash(&mut hasher);
            mesh.colour_texture().hash(&mut hasher);
            mesh.emission_mask().hash(&mut hasher);
        }
    }
    hasher.finish()
}

const RT_SETTLE_FRAMES: u32 = 30;
const RT_PROMOTE_FRAMES: u64 = 30;

#[derive(Default)]
struct StationaryMembers {
    held: rustc_hash::FxHashMap<u64, (u64, u32, u64)>,
    members: rustc_hash::FxHashSet<u64>,
    promoted_at: u64,
}

impl StationaryMembers {
    fn update(&mut self, frame: u64, candidates: impl Iterator<Item = (u64, u64)>) {
        let mut left = false;
        let mut settled = false;
        let mut seen = 0usize;
        for (id, revision) in candidates {
            seen += 1;
            let held = self.held.entry(id).or_insert((revision, 0, frame));
            if held.0 == revision {
                held.1 = held.1.saturating_add(1);
            } else {
                *held = (revision, 0, frame);
            }
            held.2 = frame;
            let member = self.members.contains(&id);
            if member && held.1 == 0 {
                self.members.remove(&id);
                left = true;
            } else if !member && held.1 >= RT_SETTLE_FRAMES {
                settled = true;
            }
        }
        if self.held.len() != seen {
            self.held.retain(|_, held| held.2 == frame);
            let held = &self.held;
            let before = self.members.len();
            self.members.retain(|id| held.contains_key(id));
            left |= self.members.len() != before;
        }
        if settled && (left || frame >= self.promoted_at + RT_PROMOTE_FRAMES) {
            for (id, held) in &self.held {
                if held.1 >= RT_SETTLE_FRAMES {
                    self.members.insert(*id);
                }
            }
            self.promoted_at = frame;
        }
    }

    fn contains(&self, id: u64) -> bool {
        self.members.contains(&id)
    }
}

pub(crate) struct RayTracing {
    layout: wgpu::BindGroupLayout,
    terrain: wgpu::Buffer,
    state: std::cell::RefCell<RtState>,
    textures: std::cell::RefCell<Textures>,
}

const POOL_BUDGET: u64 = 1 << 30;

fn traceable(geometry: &Geometry) -> bool {
    geometry.index_count >= 3
        && geometry.vbuf.usage().contains(wgpu::BufferUsages::COPY_SRC)
        && geometry.ibuf.usage().contains(wgpu::BufferUsages::COPY_SRC)
}

fn blas_size(geometry: &Geometry) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    triangles_size(geometry.vertex_count, geometry.index_count / 3 * 3)
}

fn triangles_size(vertices: u32, indices: u32) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: vertices,
        index_format: Some(wgpu::IndexFormat::Uint32),
        index_count: Some(indices),
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    }
}

const PACKS_BLASES: bool = cfg!(target_vendor = "apple");

fn blas_flags(rebuilt: bool) -> wgpu::AccelerationStructureFlags {
    if rebuilt {
        wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD
    } else if PACKS_BLASES {
        wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
            | wgpu::AccelerationStructureFlags::ALLOW_COMPACTION
    } else {
        wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
    }
}

fn create_blas(
    device: &wgpu::Device,
    size: &wgpu::BlasTriangleGeometrySizeDescriptor,
    rebuilt: bool,
) -> wgpu::Blas {
    device.create_blas(
        &wgpu::CreateBlasDescriptor {
            label: Some("ray_tracing_blas"),
            flags: blas_flags(rebuilt),
            update_mode: wgpu::AccelerationStructureUpdateMode::Build,
        },
        wgpu::BlasGeometrySizeDescriptors::Triangles {
            descriptors: vec![size.clone()],
        },
    )
}

fn create_static_tlas(device: &wgpu::Device, capacity: u32) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("ray_tracing_static_tlas"),
        max_instances: capacity,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

fn create_moving_tlas(device: &wgpu::Device, capacity: u32) -> wgpu::Tlas {
    device.create_tlas(&wgpu::CreateTlasDescriptor {
        label: Some("ray_tracing_moving_tlas"),
        max_instances: capacity,
        flags: wgpu::AccelerationStructureFlags::PREFER_FAST_BUILD,
        update_mode: wgpu::AccelerationStructureUpdateMode::Build,
    })
}

pub(crate) fn warm_up_builds(device: &wgpu::Device) {
    if !device
        .features()
        .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
    {
        return;
    }
    let stride = std::mem::size_of::<Vertex>() as u64;
    let input = |label, size| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::BLAS_INPUT,
            mapped_at_creation: false,
        })
    };
    let vertices = input("ray_tracing_warm_up_vertices", stride * 3);
    let indices = input("ray_tracing_warm_up_indices", 12);
    let size = triangles_size(3, 3);
    let blas = create_blas(device, &size, false);
    let mut static_tlas = create_static_tlas(device, 1);
    static_tlas[0] = Some(wgpu::TlasInstance::new(
        &blas,
        transform(&glam::Mat4::IDENTITY.to_cols_array_2d()),
        0,
        MASK_WORLD,
        0,
        wgpu::AccelerationStructureInstanceFlags::empty(),
    ));
    let moving_tlas = create_moving_tlas(device, 1);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("ray_tracing_warm_up"),
    });
    let build = wgpu::BlasBuildEntry {
        blas: &blas,
        geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
            size: &size,
            vertex_buffer: &vertices,
            first_vertex: 0,
            vertex_stride: stride,
            index_buffer: Some(&indices),
            first_index: Some(0),
            transform_buffer: None,
            transform_buffer_offset: None,
        }]),
    };
    encoder.build_acceleration_structures([&build], [&static_tlas, &moving_tlas]);
    drop(encoder.finish());
}

fn transform(model: &[[f32; 4]; 4]) -> [f32; 12] {
    let mut out = [0.0; 12];
    for row in 0..3 {
        for column in 0..4 {
            out[row * 4 + column] = model[column][row];
        }
    }
    out
}

impl RayTracing {
    pub(crate) fn new(device: &wgpu::Device) -> Option<Self> {
        if !device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY)
        {
            return None;
        }
        Some(Self {
            layout: ray_tracing_layout(device),
            terrain: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ray_tracing_terrain"),
                size: std::mem::size_of::<TerrainMaterials>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            state: Default::default(),
            textures: std::cell::RefCell::new(Textures::new(device)),
        })
    }

    pub(crate) fn reserved_bytes(&self) -> u64 {
        let state = self.state.borrow();
        let textures = self.textures.borrow();
        state.pool.vertices.as_ref().map_or(0, wgpu::Buffer::size)
            + state.pool.indices.as_ref().map_or(0, wgpu::Buffer::size)
            + state.records.as_ref().map_or(0, wgpu::Buffer::size)
            + u64::from(textures.layers) * u64::from(TEXTURE_SIZE * TEXTURE_SIZE) * 8
    }

    pub(crate) fn forget_textures(&self) {
        let mut state = self.state.borrow_mut();
        state.split = None;
        state.static_key = None;
        state.static_uploaded = None;
        state.moving_signature.clear();
        state.moving_key = None;
        let mut textures = self.textures.borrow_mut();
        textures.slots.clear();
        textures.free.clear();
        textures.next = 0;
    }

    pub(crate) fn collect(&self) {
        let mut state = self.state.borrow_mut();
        self.textures.borrow_mut().collect(state.frame);
        let pool = &mut state.pool;
        let before = pool.regions.len();
        pool.regions
            .retain(|_, region| region.source.strong_count() > 0);
        let live: u64 = pool
            .regions
            .values()
            .filter_map(|region| region.source.upgrade())
            .map(|geometry| geometry.vbuf.size())
            .sum();
        if before > 0 && (pool.regions.is_empty() || live < pool.vertex_bytes / 2) {
            let generation = pool.generation.wrapping_add(1);
            *pool = Pool {
                generation,
                ..Default::default()
            };
            state.bind_group = None;
        }
    }

    pub(crate) fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        meshes: &[&GpuMesh],
        static_world: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
        frame_seconds: f32,
    ) -> Option<wgpu::BindGroup> {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        state.frame += 1;
        if state.pool.pack(queue, state.frame) {
            state.static_key = None;
            state.moving_key = None;
        }
        let mut textures = self.textures.borrow_mut();

        let chunks: Vec<&Rc<Geometry>> = terrain
            .map(|scene| {
                scene
                    .traced_chunks()
                    .filter(|geometry| traceable(geometry))
                    .collect()
            })
            .unwrap_or_default();
        let terrain_revision = terrain.map_or(0, TerrainScene::revision);
        if let Some(scene) = terrain {
            let look = scene.materials();
            if state.terrain_look.as_deref() != Some(look) {
                queue.write_buffer(&self.terrain, 0, bytemuck::bytes_of(look));
                state.terrain_look = Some(Box::new(*look));
            }
        }

        let mut pending: Vec<PendingBlas> = Vec::new();
        let groups: Vec<(&Rc<Geometry>, &[StaticInstance])> = static_world
            .map(|world| world.instance_groups().collect())
            .unwrap_or_default();
        let fingerprint = split_fingerprint(meshes);
        let (stationary, dynamic, stationary_hash) = match state
            .split
            .as_ref()
            .filter(|split| split.fingerprint == fingerprint)
        {
            Some(split) => {
                for view in &split.textures {
                    textures.touch(view, state.frame);
                }
                let pick = |indices: &[u32]| -> Vec<&GpuMesh> {
                    indices
                        .iter()
                        .map(|index| meshes[*index as usize])
                        .collect()
                };
                (
                    pick(&split.stationary),
                    pick(&split.dynamic),
                    split.stationary_hash,
                )
            }
            None => {
                let traced: Vec<(u32, &GpuMesh)> = meshes
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, mesh)| {
                        traceable(&mesh.geometry) && mesh.written.borrow().is_some()
                    })
                    .map(|(index, mesh)| (index as u32, mesh))
                    .collect();
                let stationary_candidate =
                    |mesh: &GpuMesh| mesh.static_shadow && mesh.geometry.previous.is_none();
                state.stationary.update(
                    state.frame,
                    traced
                        .iter()
                        .filter(|(_, mesh)| stationary_candidate(mesh))
                        .map(|(_, mesh)| (mesh.id, mesh.shadow_revision.get())),
                );
                let mut split = MeshSplit {
                    fingerprint,
                    stationary: Vec::new(),
                    dynamic: Vec::new(),
                    stationary_hash: 0xcbf2_9ce4_8422_2325_u64,
                    textures: Vec::new(),
                };
                let mut stationary: Vec<&GpuMesh> = Vec::new();
                let mut dynamic: Vec<&GpuMesh> = Vec::new();
                #[allow(clippy::mutable_key_type)]
                let mut worn = std::collections::HashSet::new();
                let mut settled = true;
                for (index, mesh) in traced {
                    if stationary_candidate(mesh) && state.stationary.contains(mesh.id) {
                        stationary.push(mesh);
                        split.stationary.push(index);
                        let [tex_id, mask_id] =
                            [mesh.colour_texture(), mesh.emission_mask()].map(|view| {
                                view.map_or(0u64, |view| {
                                    textures.touch(view, state.frame);
                                    if worn.insert(view) {
                                        split.textures.push(view.clone());
                                    }
                                    let mut h = rustc_hash::FxHasher::default();
                                    std::hash::Hash::hash(view, &mut h);
                                    std::hash::Hasher::finish(&h)
                                })
                            });
                        for value in [
                            mesh.id,
                            mesh.shadow_revision.get(),
                            Rc::as_ptr(&mesh.geometry) as u64,
                            tex_id,
                            mask_id,
                        ] {
                            split.stationary_hash =
                                (split.stationary_hash ^ value).wrapping_mul(0x100_0000_01b3);
                        }
                    } else {
                        settled &= !stationary_candidate(mesh);
                        dynamic.push(mesh);
                        split.dynamic.push(index);
                    }
                }
                let stationary_hash = split.stationary_hash;
                state.split = settled.then_some(split);
                (stationary, dynamic, stationary_hash)
            }
        };
        let signature: Vec<(usize, u64, u64, usize)> = dynamic
            .iter()
            .map(|mesh| {
                (
                    std::ptr::from_ref::<GpuMesh>(mesh) as usize,
                    mesh.id,
                    mesh.shadow_revision.get(),
                    Rc::as_ptr(&mesh.geometry) as usize,
                )
            })
            .collect();
        let world_id = static_world.map_or(0, WorldRenderBundle::id);
        let same_meshes = state.moving_signature.len() == signature.len()
            && state
                .moving_signature
                .iter()
                .zip(&signature)
                .all(|(was, now)| was.0 == now.0 && was.1 == now.1 && was.3 == now.3);
        let ensured = (world_id, terrain_revision, state.pool.generation);
        let stationary_same = state.static_key.is_some_and(|key| key.4 == stationary_hash);
        let grew = if same_meshes && stationary_same && state.ensured == Some(ensured) {
            false
        } else {
            let wanted = groups
                .iter()
                .map(|(geometry, _)| *geometry)
                .chain(stationary.iter().map(|mesh| &mesh.geometry))
                .chain(dynamic.iter().map(|mesh| &mesh.geometry))
                .chain(chunks.iter().copied())
                .filter(|geometry| traceable(geometry));
            let grew = Self::ensure_regions(
                device,
                encoder,
                &mut state.pool,
                wanted,
                &mut pending,
                state.frame,
            );
            state.ensured = Some((world_id, terrain_revision, state.pool.generation));
            grew
        };
        if grew {
            state.bind_group = None;
        }
        let mut reposed = rustc_hash::FxHashSet::default();
        for mesh in dynamic
            .iter()
            .filter(|mesh| mesh.geometry.previous.is_some())
        {
            let geometry = &mesh.geometry;
            let key = Rc::as_ptr(geometry) as usize;
            if pending.iter().any(|blas| blas.key == key) || !reposed.insert(key) {
                continue;
            }
            let current_pose = geometry.poses.get();
            let Some(region) = state.pool.regions.get_mut(&key) else {
                continue;
            };
            if region.pose == current_pose {
                region.pose_elapsed =
                    (region.pose_elapsed + frame_seconds).min(SKINNED_BLAS_INTERVAL);
                continue;
            }
            if frame_seconds > 0.0 {
                region.pose_elapsed += frame_seconds;
                if region.pose_elapsed < SKINNED_BLAS_INTERVAL {
                    continue;
                }
            }
            let Some(vertices) = state.pool.vertices.as_ref() else {
                continue;
            };
            encoder.copy_buffer_to_buffer(
                &geometry.vbuf,
                0,
                vertices,
                u64::from(region.vertex) * std::mem::size_of::<Vertex>() as u64,
                geometry.vbuf.size(),
            );
            region.pose = current_pose;
            region.pose_elapsed = 0.0;
            pending.push(PendingBlas {
                key,
                size: blas_size(geometry),
            });
        }

        let pool = &state.pool;
        let record = |geometry: &Rc<Geometry>, instance: &StaticInstance| {
            let region = pool.regions.get(&(Rc::as_ptr(geometry) as usize))?;
            Some((
                RtInstance {
                    base_color: instance.base_color(),
                    part_params: instance.part_params(),
                    part_meta: instance.part_meta,
                    geometry: [region.vertex, region.index, 0, 0],
                },
                region,
                instance.model_array(),
            ))
        };
        let limit = device.limits().max_tlas_instance_count;

        let static_estimate: u32 = groups
            .iter()
            .map(|(_, list)| list.len() as u32)
            .sum::<u32>()
            + stationary.len() as u32
            + chunks.len() as u32;
        let key = (
            world_id,
            state.pool.generation,
            static_estimate,
            terrain_revision,
            stationary_hash,
        );
        let mut textures_replaced = false;
        if state.static_key != Some(key) || state.static_tlas.is_none() {
            let capacity = static_estimate.clamp(1, limit);
            let mut tlas = create_static_tlas(device, capacity);
            state.static_records.clear();
            let mut index = 0usize;
            'groups: for (geometry, instances) in &groups {
                for instance in *instances {
                    if index >= capacity as usize {
                        break 'groups;
                    }
                    let style = instance.part_meta[1];
                    if matches!(style, 4..=6) || instance.base_color()[3] < 0.5 {
                        continue;
                    }
                    let Some((rt, region, model)) = record(geometry, instance) else {
                        continue;
                    };
                    tlas[index] = Some(wgpu::TlasInstance::new(
                        &region.blas,
                        transform(&model),
                        index as u32,
                        MASK_WORLD,
                        0,
                        wgpu::AccelerationStructureInstanceFlags::empty(),
                    ));
                    state.static_records.push(rt);
                    index += 1;
                }
            }
            for mesh in &stationary {
                if index >= capacity as usize {
                    break;
                }
                let Some(model) = *mesh.written.borrow() else {
                    continue;
                };
                let instance = StaticInstance::from_model(model);
                let Some((mut rt, region, matrix)) = record(&mesh.geometry, &instance) else {
                    continue;
                };
                textures.wear(
                    &mut rt,
                    mesh,
                    device,
                    encoder,
                    state.frame,
                    &mut textures_replaced,
                );
                let mask = if mesh.outside_gi() {
                    MASK_CHARACTER
                } else {
                    MASK_WORLD
                };
                tlas[index] = Some(wgpu::TlasInstance::new(
                    &region.blas,
                    transform(&matrix),
                    index as u32,
                    mask,
                    0,
                    wgpu::AccelerationStructureInstanceFlags::empty(),
                ));
                state.static_records.push(rt);
                index += 1;
            }
            for geometry in &chunks {
                if index >= capacity as usize {
                    break;
                }
                let Some(region) = state.pool.regions.get(&(Rc::as_ptr(geometry) as usize)) else {
                    continue;
                };
                tlas[index] = Some(wgpu::TlasInstance::new(
                    &region.blas,
                    transform(&glam::Mat4::IDENTITY.to_cols_array_2d()),
                    index as u32,
                    MASK_WORLD,
                    0,
                    wgpu::AccelerationStructureInstanceFlags::empty(),
                ));
                state.static_records.push(RtInstance {
                    base_color: [1.0; 4],
                    part_params: [1.0, 1.0, 0.0, 0.0],
                    part_meta: [0; 4],
                    geometry: [region.vertex, region.index, 0, GEOMETRY_TERRAIN],
                });
                index += 1;
            }
            state.static_tlas = Some(tlas);
            state.static_key = Some(key);
            state.bind_group = None;
            state.static_unbuilt = true;
        }
        let static_count = state.static_records.len();

        let moving_needed = (dynamic.len() as u32).clamp(1, limit);
        if state.tlas.as_ref().is_none_or(|tlas| {
            tlas.capacity < moving_needed
                || (tlas.capacity > 256 && tlas.capacity > moving_needed * 4)
        }) {
            let capacity = moving_needed.next_power_of_two().max(256).min(limit);
            state.tlas = Some(Tlas {
                tlas: create_moving_tlas(device, capacity),
                capacity,
            });
            state.used = 0;
            state.moving_built_empty = false;
            state.tlas_serial = state.tlas_serial.wrapping_add(1);
            state.bind_group = None;
        }
        let moving_key = (static_count, state.pool.generation, state.tlas_serial);
        let same_set =
            !grew && pending.is_empty() && state.moving_key == Some(moving_key) && same_meshes;
        let changed: Vec<usize> = if same_set {
            state
                .moving_signature
                .iter()
                .zip(&signature)
                .enumerate()
                .filter(|(_, (was, now))| was.2 != now.2)
                .map(|(index, _)| index)
                .collect()
        } else {
            Vec::new()
        };
        let unchanged = same_set && changed.is_empty();
        let patch = same_set && !changed.is_empty() && changed.len() * 4 <= signature.len();
        let full = !same_set || (!unchanged && !patch);
        let tlas = state.tlas.as_mut().unwrap();
        let mut make = |mesh: &GpuMesh, slot: usize| -> Option<(RtInstance, wgpu::TlasInstance)> {
            let model = (*mesh.written.borrow())?;
            let instance = StaticInstance::from_model(model);
            let (mut rt, region, matrix) = record(&mesh.geometry, &instance)?;
            textures.wear(
                &mut rt,
                mesh,
                device,
                encoder,
                state.frame,
                &mut textures_replaced,
            );
            let mask = if mesh.outside_gi() {
                MASK_CHARACTER
            } else {
                MASK_WORLD
            };
            Some((
                rt,
                wgpu::TlasInstance::new(
                    &region.blas,
                    transform(&matrix),
                    (static_count + slot) as u32,
                    mask,
                    0,
                    wgpu::AccelerationStructureInstanceFlags::empty(),
                ),
            ))
        };
        let mut patched: Vec<usize> = Vec::new();
        if full {
            let mut records: Vec<RtInstance> = Vec::with_capacity(dynamic.len());
            let mut slots: Vec<u32> = Vec::with_capacity(dynamic.len());
            for mesh in &dynamic {
                if records.len() >= tlas.capacity as usize {
                    slots.push(u32::MAX);
                    continue;
                }
                let slot = records.len();
                let Some((rt, instance)) = make(mesh, slot) else {
                    slots.push(u32::MAX);
                    continue;
                };
                tlas.tlas[slot] = Some(instance);
                records.push(rt);
                slots.push(slot as u32);
            }
            let moving = records.len() as u32;
            for stale in moving..state.used {
                tlas.tlas[stale as usize] = None;
            }
            state.used = moving;
            state.moving_records = records;
            state.moving_slots = slots;
        } else if patch {
            for &index in &changed {
                let slot = state.moving_slots[index];
                if slot == u32::MAX {
                    continue;
                }
                let mesh = dynamic[index];
                let Some((rt, instance)) = make(mesh, slot as usize) else {
                    continue;
                };
                tlas.tlas[slot as usize] = Some(instance);
                state.moving_records[slot as usize] = rt;
                patched.push(slot as usize);
            }
        }
        state.moving_signature = signature;
        state.moving_key = Some(moving_key);
        if textures_replaced {
            state.bind_group = None;
        }
        let moving = state.used;
        let count = static_count as u32 + moving;
        if count == 0 {
            return None;
        }

        let record_size = std::mem::size_of::<RtInstance>() as u64;
        let bytes = u64::from(count) * record_size;
        let mut upload_static = state.static_uploaded != state.static_key;
        if state
            .records
            .as_ref()
            .is_none_or(|buffer| buffer.size() < bytes)
        {
            state.records = Some(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ray_tracing_records"),
                size: bytes.next_power_of_two().max(4096),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            state.bind_group = None;
            upload_static = true;
        }
        let buffer = state.records.as_ref().unwrap();
        if upload_static && static_count > 0 {
            queue.write_buffer(buffer, 0, bytemuck::cast_slice(&state.static_records));
        }
        state.static_uploaded = state.static_key;
        if (full || upload_static) && !state.moving_records.is_empty() {
            queue.write_buffer(
                buffer,
                static_count as u64 * record_size,
                bytemuck::cast_slice(&state.moving_records),
            );
        } else {
            for &slot in &patched {
                queue.write_buffer(
                    buffer,
                    (static_count + slot) as u64 * record_size,
                    bytemuck::bytes_of(&state.moving_records[slot]),
                );
            }
        }

        let pool = &state.pool;
        let vertices = pool.vertices.as_ref()?;
        let indices = pool.indices.as_ref()?;
        let entries: Vec<(&Region, &PendingBlas)> = pending
            .iter()
            .filter_map(|blas| pool.regions.get(&blas.key).map(|region| (region, blas)))
            .collect();
        let builds: Vec<wgpu::BlasBuildEntry<'_>> = entries
            .iter()
            .map(|(region, blas)| wgpu::BlasBuildEntry {
                blas: &region.blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![
                    wgpu::BlasTriangleGeometry {
                        size: &blas.size,
                        vertex_buffer: vertices,
                        first_vertex: region.vertex,
                        vertex_stride: std::mem::size_of::<Vertex>() as u64,
                        index_buffer: Some(indices),
                        first_index: Some(region.index),
                        transform_buffer: None,
                        transform_buffer_offset: None,
                    },
                ]),
            })
            .collect();
        let static_tlas = state.static_tlas.as_ref().unwrap();
        let moving_tlas = &state.tlas.as_ref().unwrap().tlas;
        let build_static = state.static_unbuilt;
        let built: Vec<&wgpu::Tlas> = if build_static {
            vec![static_tlas, moving_tlas]
        } else {
            vec![moving_tlas]
        };
        let idle = !build_static
            && builds.is_empty()
            && (unchanged || (moving == 0 && state.moving_built_empty));
        if !idle {
            encoder.build_acceleration_structures(builds.iter(), built);
        }
        state.static_unbuilt = false;
        state.moving_built_empty = moving == 0;

        if state.bind_group.is_none() {
            state.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ray_tracing_bg"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: static_tlas.as_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: vertices.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: indices.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: state.records.as_ref().unwrap().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&textures.view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::Sampler(&textures.linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: moving_tlas.as_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: self.terrain.as_entire_binding(),
                    },
                ],
            }));
        }
        state.bind_group.clone()
    }

    fn ensure_regions<'a>(
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pool: &mut Pool,
        wanted: impl Iterator<Item = &'a Rc<Geometry>>,
        pending: &mut Vec<PendingBlas>,
        frame: u64,
    ) -> bool {
        let mut missing: Vec<&Rc<Geometry>> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for geometry in wanted {
            let key = Rc::as_ptr(geometry) as usize;
            if !pool.regions.contains_key(&key) && seen.insert(key) {
                missing.push(geometry);
            }
        }
        if missing.is_empty() {
            return false;
        }
        let vertex_bytes = pool.vertex_bytes + missing.iter().map(|g| g.vbuf.size()).sum::<u64>();
        let index_bytes = pool.index_bytes + missing.iter().map(|g| g.ibuf.size()).sum::<u64>();
        let limit = device
            .limits()
            .max_storage_buffer_binding_size
            .min(device.limits().max_buffer_size)
            .min(POOL_BUDGET);
        if buffers::with_room(vertex_bytes) > limit || buffers::with_room(index_bytes) > limit {
            return false;
        }
        let usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::BLAS_INPUT
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST;
        let mut replaced = false;
        let mut grow = |buffer: &mut Option<wgpu::Buffer>, bytes: u64, used: u64, label| {
            if buffer.as_ref().is_some_and(|buffer| buffer.size() >= bytes) {
                return;
            }
            let next = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: buffers::with_room(bytes.max(4096)),
                usage,
                mapped_at_creation: false,
            });
            if let Some(old) = buffer.take()
                && used > 0
            {
                encoder.copy_buffer_to_buffer(&old, 0, &next, 0, used);
            }
            *buffer = Some(next);
            replaced = true;
        };
        grow(
            &mut pool.vertices,
            vertex_bytes,
            pool.vertex_bytes,
            "ray_tracing_vertices",
        );
        grow(
            &mut pool.indices,
            index_bytes,
            pool.index_bytes,
            "ray_tracing_indices",
        );
        let vertex_size = std::mem::size_of::<Vertex>() as u64;
        for geometry in missing {
            let vertex = (pool.vertex_bytes / vertex_size) as u32;
            let index = (pool.index_bytes / 4) as u32;
            encoder.copy_buffer_to_buffer(
                &geometry.vbuf,
                0,
                pool.vertices.as_ref().unwrap(),
                pool.vertex_bytes,
                geometry.vbuf.size(),
            );
            encoder.copy_buffer_to_buffer(
                &geometry.ibuf,
                0,
                pool.indices.as_ref().unwrap(),
                pool.index_bytes,
                geometry.ibuf.size(),
            );
            pool.vertex_bytes += geometry.vbuf.size();
            pool.index_bytes += geometry.ibuf.size();
            let size = blas_size(geometry);
            let blas = create_blas(device, &size, geometry.previous.is_some());
            let key = Rc::as_ptr(geometry) as usize;
            pool.regions.insert(
                key,
                Region {
                    source: Rc::downgrade(geometry),
                    vertex,
                    index,
                    blas,
                    packing: if PACKS_BLASES && geometry.previous.is_none() {
                        Packing::Loose(frame)
                    } else {
                        Packing::Done
                    },
                    pose: geometry.poses.get(),
                    pose_elapsed: 0.0,
                },
            );
            pending.push(PendingBlas { key, size });
        }
        replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_up_builds_validate() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(32, 32) else {
            eprintln!("skipping ray tracing warm-up: no compatible GPU adapter");
            return;
        };
        let features = gfx.device.features();
        if !features.contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY) {
            eprintln!("skipping ray tracing warm-up: no ray queries");
            return;
        }
        let scope = gfx.device.push_error_scope(wgpu::ErrorFilter::Validation);
        warm_up_builds(&gfx.device);
        assert_eq!(pollster::block_on(scope.pop()).map(|e| e.to_string()), None);
    }

    fn drop_onto(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        blas: &wgpu::Blas,
        build: Option<&wgpu::BlasBuildEntry>,
    ) -> f32 {
        const SHADER: &str = "
            enable wgpu_ray_query;
            @group(0) @binding(0) var world: acceleration_structure;
            @group(0) @binding(1) var<storage, read_write> distance: f32;
            @compute @workgroup_size(1)
            fn main() {
                var query: ray_query;
                let down = vec3<f32>(0.0, -1.0, 0.0);
                rayQueryInitialize(&query, world,
                    RayDesc(0u, 0xffu, 0.0, 100.0, vec3<f32>(0.2, 5.0, 0.3), down));
                while rayQueryProceed(&query) {}
                let hit = rayQueryGetCommittedIntersection(&query);
                distance = select(hit.t, -1.0, hit.kind == RAY_QUERY_INTERSECTION_NONE);
            }";
        let mut tlas = create_static_tlas(device, 1);
        tlas[0] = Some(wgpu::TlasInstance::new(
            blas,
            transform(&glam::Mat4::IDENTITY.to_cols_array_2d()),
            0,
            MASK_WORLD,
            0,
            wgpu::AccelerationStructureInstanceFlags::empty(),
        ));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: None,
            compilation_options: Default::default(),
            cache: None,
        });
        let distance = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = buffers::readback(device, "distance", 4);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: tlas.as_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: distance.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.build_acceleration_structures(build, [&tlas]);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&distance, 0, &readback, 0, 4);
        queue.submit([encoder.finish()]);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, |result| result.unwrap());
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = readback.slice(..).get_mapped_range().unwrap();
        f32::from_le_bytes(bytes[..4].try_into().unwrap())
    }

    #[test]
    fn packed_blas_hits_match_original() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(32, 32) else {
            eprintln!("skipping BLAS packing: no compatible GPU adapter");
            return;
        };
        let (device, queue): (_, &wgpu::Queue) = (&gfx.device, &gfx.queue);
        let traces = device
            .features()
            .contains(wgpu::Features::EXPERIMENTAL_RAY_QUERY);
        if !traces || !PACKS_BLASES {
            eprintln!("skipping BLAS packing: not done here");
            return;
        }
        let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[x, z]| Vertex {
            position: [x, 1.5, z],
            ..Zeroable::zeroed()
        });
        let geometry = Geometry::new(&gfx, &corners, &[0, 1, 2, 0, 2, 3]);
        let mut pool = Pool::default();
        let mut pending = Vec::new();
        let mut encoder = device.create_command_encoder(&Default::default());
        let missing = [&geometry].into_iter();
        RayTracing::ensure_regions(device, &mut encoder, &mut pool, missing, &mut pending, 1);
        let build = wgpu::BlasBuildEntry {
            blas: &pool.regions[&pending[0].key].blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &pending[0].size,
                vertex_buffer: pool.vertices.as_ref().unwrap(),
                first_vertex: 0,
                vertex_stride: std::mem::size_of::<Vertex>() as u64,
                index_buffer: pool.indices.as_ref(),
                first_index: Some(0),
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        };
        queue.submit([encoder.finish()]);
        let blas = |pool: &Pool| pool.regions[&pending[0].key].blas.clone();
        let built = blas(&pool);
        assert_eq!(drop_onto(device, queue, &built, Some(&build)), 3.5);

        let mut moved = 0;
        for frame in 2..5 * RT_PACK_FRAMES {
            if pool.pack(queue, frame) {
                moved += 1;
                assert_eq!(drop_onto(device, queue, &blas(&pool), None), 3.5);
            }
            queue.submit([]);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        }
        assert_eq!(moved, 1, "packed once");
        assert!(blas(&pool) != built, "still in the memory it was built in");
    }

    #[test]
    fn mesh_rewritten_every_frame_never_joins_static_tlas() {
        let mut members = StationaryMembers::default();
        for frame in 1..200u64 {
            members.update(frame, [(7, frame)].into_iter());
            assert!(!members.contains(7));
        }
    }

    #[test]
    fn mesh_edits_immediately_invalidate_static_tlas() {
        let mut members = StationaryMembers::default();
        let mut frame = 1;
        while !members.contains(7) {
            members.update(frame, [(7, 1)].into_iter());
            frame += 1;
            assert!(frame <= u64::from(RT_SETTLE_FRAMES) + RT_PROMOTE_FRAMES + 1);
        }
        members.update(frame, [(7, 2)].into_iter());
        assert!(!members.contains(7));
        members.update(frame + 1, std::iter::empty());
        assert!(!members.contains(7));
    }

    #[test]
    fn meshes_streaming_in_join_in_batches() {
        let mut members = StationaryMembers::default();
        let mut joins = 0;
        let mut count = 0;
        for frame in 1..=300u64 {
            let before = (0..frame).filter(|id| members.contains(*id)).count();
            members.update(frame, (0..frame).map(|id| (id, 0)));
            let after = (0..frame).filter(|id| members.contains(*id)).count();
            if after != before {
                joins += 1;
                count = after;
            }
        }
        assert!(count > 200);
        assert!(
            joins <= 300 / RT_PROMOTE_FRAMES as usize + 1,
            "{joins} rebuilds"
        );
    }

    #[test]
    fn stationary_set_prunes_missing_members() {
        let mut members = StationaryMembers::default();
        for frame in 1..=100 {
            members.update(frame, [(1, 0), (2, 0)].into_iter());
        }
        assert!(members.contains(1) && members.contains(2));
        members.update(101, [(1, 0)].into_iter());
        assert!(members.contains(1) && !members.contains(2));
    }
}
