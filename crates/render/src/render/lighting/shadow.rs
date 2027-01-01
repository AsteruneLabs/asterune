mod footprint;

use crate::render::uniforms::far_cascade_off;
use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use asterune_core_types::enums::RENDER_LAYER_VIEWMODEL;
use glam::{Mat4, Vec3};

use crate::render::constants::{CAMERA_NEAR, FAR_CASCADE, SHADOW_CASCADES};
use crate::render::effects::{LightLayers, ProjectedShadowLight};
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::drawn_as::DrawnAs;
use crate::render::geometry::dynamic_instances::DynamicInstances;
use crate::render::geometry::mesh::GpuMesh;
use crate::render::geometry::still_meshes::{Command, StillMeshes};
use crate::render::gfx::Gfx;
use crate::render::scene::{BoundingSphere, CascadeCasters, Frustum};
use crate::render::uniforms::ModelUniforms;
use crate::render::{TerrainScene, bind, buffers, effects, scene};
use crate::settings;

pub(crate) const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ShadowQuality {
    Low,
    Medium,
    High,
    Ultra,
}

impl ShadowQuality {
    pub(crate) fn from_environment() -> Self {
        if let Some(quality) = asterune_env::SHADOW_QUALITY
            .string()
            .as_deref()
            .and_then(Self::parse)
        {
            return quality;
        }
        Self::for_resolution(settings::current().profile().shadow_resolution)
    }

    pub(crate) fn for_resolution(resolution: u32) -> Self {
        match resolution {
            0..=512 => Self::Low,
            513..=1024 => Self::Medium,
            1025..=2048 => Self::High,
            _ => Self::Ultra,
        }
    }

    pub(crate) fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => normalized.parse().ok().map(Self::for_resolution),
        }
    }

    pub(crate) fn resolution(self) -> u32 {
        match self {
            Self::Low => 512,
            Self::Medium => 1024,
            Self::High => 2048,
            Self::Ultra => 4096,
        }
    }

    pub(crate) fn distance(self) -> f32 {
        use std::sync::OnceLock;
        static OVERRIDE: OnceLock<Option<f32>> = OnceLock::new();
        let overridden = *OVERRIDE.get_or_init(|| {
            asterune_env::SHADOW_DISTANCE
                .parse::<f32>()
                .filter(|value| *value > 2.24)
        });
        overridden.unwrap_or_else(|| settings::current().profile().shadow_distance)
    }
}

pub(crate) struct ShadowTargets {
    pub(crate) texture: wgpu::Texture,
    pub(crate) array_view: wgpu::TextureView,
    pub(crate) cascade_target_views: Vec<wgpu::TextureView>,
}

pub(crate) const POINT_SHADOW_RESOLUTION: u32 = 512;

pub(crate) struct SunShadows {
    pub(crate) quality: ShadowQuality,
    pub(crate) texture: wgpu::Texture,
    pub(crate) target_views: Vec<wgpu::TextureView>,
    pub(crate) cameras: Vec<wgpu::Buffer>,
    pub(crate) camera_bgs: Vec<wgpu::BindGroup>,
    pub(crate) matrices: Cell<[Mat4; SHADOW_CASCADES]>,
    pub(crate) cache: RefCell<SunShadowCache>,
    pub(crate) cells: RefCell<SunShadowCells>,
    pub(crate) bundles: RefCell<Vec<Vec<(u64, wgpu::RenderBundle)>>>,
    pub(crate) instances: RefCell<Vec<DynamicInstances>>,
    pub(crate) multi: RefCell<Vec<crate::render::geometry::multi_draw::MultiDrawMeshes>>,
    pub(crate) clusters: RefCell<crate::render::scene::CasterClusters>,
    pub(crate) casters: RefCell<[CascadeCasters; SHADOW_CASCADES]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum LocalShadowKind {
    Point,
    Projected,
}

impl LocalShadowKind {
    const fn views_per_caster(self) -> usize {
        match self {
            Self::Point => 6,
            Self::Projected => 1,
        }
    }

    const fn max_casters(self) -> usize {
        match self {
            Self::Point => effects::MAX_LOCAL_SHADOW_CASTERS,
            Self::Projected => effects::MAX_PROJECTED_SHADOW_LAYERS,
        }
    }

    const fn labels(self) -> [&'static str; 6] {
        match self {
            Self::Point => [
                "point_shadow_cube_array",
                "point_shadow_face",
                "point_shadow_cube_array_view",
                "point_shadow_uniform",
                "point_shadow_camera_bg",
                "point_shadow_cube_face_pass",
            ],
            Self::Projected => [
                "projected_local_shadow_array",
                "projected_local_shadow_layer",
                "projected_local_shadow_array_view",
                "projected_shadow_uniform",
                "projected_shadow_camera_bg",
                "projected_local_shadow_pass",
            ],
        }
    }
}

pub(crate) type ShadowLight = (Vec3, f32, Option<Frustum>);

pub(crate) trait MovingShadowCasters {
    fn near(&self, light: ShadowLight) -> bool;
    fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        pipeline: &'a wgpu::RenderPipeline,
        light: ShadowLight,
    );
}

pub(crate) struct Casters<'a> {
    pub(crate) still: Vec<&'a GpuMesh>,
    pub(crate) spheres: Vec<BoundingSphere>,
    pub(crate) moving: Vec<(&'a GpuMesh, BoundingSphere)>,
    pub(crate) order: u64,
    pub(crate) places: u64,
    alike: u64,
    pub(crate) still_indices: u64,
}

impl<'a> Casters<'a> {
    pub(crate) fn new(casters: &[&'a GpuMesh]) -> Self {
        let mut scan = Self {
            still: Vec::with_capacity(casters.len()),
            spheres: Vec::with_capacity(casters.len()),
            moving: Vec::new(),
            order: 0xcbf2_9ce4_8422_2325,
            places: 0xcbf2_9ce4_8422_2325,
            alike: 0,
            still_indices: 0,
        };
        for &mesh in casters {
            if !mesh.static_shadow {
                scan.moving.push((mesh, mesh.bounds()));
                continue;
            }
            if mesh.levels.is_none() {
                scan.alike ^= cast_key(mesh, DrawnAs::Cast(0.0));
            }
            scan.still.push(mesh);
            scan.spheres.push(mesh.bounds());
            let identity = mesh.draw_identity().wrapping_add(
                mesh.shadow_revision
                    .get()
                    .wrapping_mul(0x94d0_49bb_1331_11eb),
            );
            scan.order = (scan.order ^ identity).wrapping_mul(0x100_0000_01b3);
            let place = mesh.id
                ^ mesh.caster_revision.get().rotate_left(40)
                ^ mesh
                    .levels
                    .as_ref()
                    .map_or(0, |levels| Rc::as_ptr(levels) as u64);
            scan.places = (scan.places ^ place).wrapping_mul(0x100_0000_01b3);
            scan.still_indices += u64::from(mesh.geometry.index_count);
        }
        scan.alike ^= (scan.still.len() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        scan
    }

    pub(crate) fn sun_key(
        &self,
        inside: &mut CascadeCasters,
        along: (Mat4, u64),
        drawn: DrawnAs,
    ) -> u64 {
        let levels = inside.levelled.iter().fold(0, |key, index| {
            key ^ cast_key(self.still[*index as usize], drawn)
        });
        let casters = self.alike ^ inside.revision;
        casters ^ inside.settle(casters, along, levels)
    }
}

fn cast_key(mesh: &GpuMesh, drawn: DrawnAs) -> u64 {
    mesh.identity(drawn.geometry(mesh)).wrapping_add(
        mesh.caster_revision
            .get()
            .wrapping_mul(0x94d0_49bb_1331_11eb),
    )
}

#[derive(Default)]
struct Near {
    made: Option<(u64, u64)>,
    members: Vec<u32>,
    keys: Vec<u64>,
    looked: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct ShadowTolerance {
    pub(crate) eye: Vec3,
    pub(crate) pixel: f32,
    pub(crate) seconds: f32,
    pub(crate) unseen: bool,
}

const MOVING_SECONDS: f64 = 1.0 / 60.0;
const UNSEEN_SECONDS: f64 = 0.1;
const SEEN_SECONDS: f64 = 0.35;

#[derive(Clone, Copy)]
struct Held {
    matrix: Mat4,
    position: Vec3,
    range: f32,
    at: f64,
    whole: bool,
}

const APART: f32 = 0.03;

impl Held {
    fn stands_for(&self, matrix: &Mat4, position: Vec3, range: f32, unseen: bool) -> bool {
        let (travel, turn) = if unseen {
            (1.0, 0.3)
        } else {
            ((range * 0.01).max(APART), 0.02)
        };
        if self.range != range || self.position.distance_squared(position) > travel * travel {
            return false;
        }
        [0, 1, 3].into_iter().all(|row| {
            let was = self.matrix.row(row).truncate();
            let now = matrix.row(row).truncate();
            let length = was.length();
            (length - now.length()).abs() <= 1.0e-3 * length
                && was.distance_squared(now) <= (turn * length).powi(2)
        })
    }
}

#[derive(Default)]
struct Sightings {
    at: Vec<f64>,
    answered: Option<f64>,
}

impl Sightings {
    fn unseen(&self, lamp: usize, now: f64) -> bool {
        self.answered.is_some_and(|at| now - at < SEEN_SECONDS)
            && self.at.get(lamp).is_some_and(|at| now - at > SEEN_SECONDS)
    }
}

impl ShadowTolerance {
    const PIXELS: f32 = 0.25;
    const TEXELS: f32 = 0.25;
    const SECONDS: f32 = 1.0 / 60.0;

    fn allows(&self, angle: f32, (position, range): (Vec3, f32), texel: f32, age: f32) -> bool {
        let nearest = (self.eye.distance(position) - range).max(0.0);
        angle * range <= Self::PIXELS * self.pixel * nearest
            || (self.seconds > 0.0
                && age + self.seconds * 0.5 < Self::SECONDS
                && angle <= Self::TEXELS * texel)
    }
}

struct DrawnCaster {
    identity: u64,
    revision: u64,
    uniforms: ModelUniforms,
}

#[derive(Default)]
struct DrawnLayer {
    key: Option<u64>,
    still: u64,
    transform: u64,
    moving: Vec<DrawnCaster>,
    at: f64,
}

impl DrawnLayer {
    fn turned<'m>(
        &self,
        position: Vec3,
        moving: impl Iterator<Item = (&'m GpuMesh, BoundingSphere)>,
    ) -> Option<f32> {
        let mut drawn = self.moving.iter();
        let mut angle = 0.0_f32;
        for (mesh, bounds) in moving {
            let was = drawn.next()?;
            if was.identity != mesh.draw_identity() {
                return None;
            }
            if was.revision == mesh.posed_revision() {
                continue;
            }
            let moved = mesh.moved_since(&was.uniforms)?;
            let distance = bounds.center.distance(position) - bounds.radius;
            if distance <= moved {
                return None;
            }
            angle = angle.max(moved / distance);
        }
        drawn.next().is_none().then_some(angle)
    }
}

pub(crate) struct LocalShadowPipelines<'a> {
    pub(crate) masked: &'a wgpu::RenderPipeline,
    pub(crate) solid: &'a wgpu::RenderPipeline,
    pub(crate) batched: &'a wgpu::RenderPipeline,
    pub(crate) batched_masked: &'a wgpu::RenderPipeline,
    pub(crate) instanced: &'a wgpu::RenderPipeline,
    pub(crate) static_model: &'a wgpu::BindGroup,
}

struct StillDepth {
    texture: wgpu::Texture,
    layers: Vec<wgpu::TextureView>,
    drawn: Vec<Option<u64>>,
}

impl StillDepth {
    fn new(device: &wgpu::Device, layers: u32) -> Self {
        let texture = local_shadow_texture(
            device,
            "local_shadow_still_depth",
            layers,
            wgpu::TextureUsages::COPY_SRC,
        );
        Self {
            layers: local_shadow_layers(&texture, "local_shadow_still_layer"),
            texture,
            drawn: vec![None; layers as usize],
        }
    }

    fn copy_layer(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        sampled: &wgpu::Texture,
        layer: usize,
    ) {
        let place = |texture| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: layer as u32,
            },
            aspect: wgpu::TextureAspect::DepthOnly,
        };
        encoder.copy_texture_to_texture(
            place(&self.texture),
            place(sampled),
            wgpu::Extent3d {
                width: POINT_SHADOW_RESOLUTION,
                height: POINT_SHADOW_RESOLUTION,
                depth_or_array_layers: 1,
            },
        );
    }
}

fn local_shadow_texture(
    device: &wgpu::Device,
    label: &str,
    layers: u32,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: POINT_SHADOW_RESOLUTION,
            height: POINT_SHADOW_RESOLUTION,
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn local_shadow_layers(texture: &wgpu::Texture, label: &str) -> Vec<wgpu::TextureView> {
    (0..texture.depth_or_array_layers())
        .map(|layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some(label),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect()
}

pub(crate) struct LocalShadows {
    kind: LocalShadowKind,
    texture: wgpu::Texture,
    layer_views: Vec<wgpu::TextureView>,
    still: RefCell<Option<StillDepth>>,
    pub(crate) sampled_view: wgpu::TextureView,
    cameras: Vec<wgpu::Buffer>,
    camera_bgs: Vec<wgpu::BindGroup>,
    count: Cell<usize>,
    spheres: RefCell<Vec<(Vec3, f32)>>,
    layers: RefCell<Vec<LightLayers>>,
    matrices: RefCell<Vec<Mat4>>,
    frusta: RefCell<Vec<Frustum>>,
    texels: RefCell<Vec<f32>>,
    drawn: RefCell<Vec<DrawnLayer>>,
    clock: Cell<f64>,
    held: RefCell<Vec<Held>>,
    sightings: RefCell<Sightings>,
    transform_keys: RefCell<Vec<u64>>,
    signature: Cell<u64>,
    moving_frame: Cell<u64>,
    near: RefCell<Vec<Near>>,
    commands: RefCell<CommandList>,
}

#[derive(Default)]
struct CommandList {
    buffer: Option<wgpu::Buffer>,
    used: u64,
}

impl CommandList {
    fn write(&mut self, gfx: &Gfx, commands: &[Command]) -> (wgpu::Buffer, u64) {
        let bytes: &[u8] = bytemuck::cast_slice(commands);
        let end = self.used + bytes.len() as u64;
        let buffer = match &self.buffer {
            Some(buffer) if buffer.size() >= end => buffer.clone(),
            _ => {
                let buffer = gfx.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("local_shadow_commands"),
                    size: (end * 2).next_multiple_of(4096),
                    usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                self.buffer = Some(buffer.clone());
                self.used = 0;
                buffer
            }
        };
        let first = self.used;
        gfx.queue.write_buffer(&buffer, first, bytes);
        self.used += bytes.len() as u64;
        (buffer, first)
    }
}

impl LocalShadows {
    pub(crate) fn new(
        device: &wgpu::Device,
        kind: LocalShadowKind,
        camera_layout: &wgpu::BindGroupLayout,
    ) -> Self {
        let [
            array_label,
            layer_label,
            sampled_label,
            camera_label,
            bg_label,
            _,
        ] = kind.labels();
        let layers = (kind.max_casters() * kind.views_per_caster()) as u32;
        let depth = local_shadow_texture(
            device,
            array_label,
            layers,
            wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | if cfg!(test) {
                    wgpu::TextureUsages::COPY_SRC
                } else {
                    wgpu::TextureUsages::empty()
                },
        );
        let layer_views = local_shadow_layers(&depth, layer_label);
        let sampled_view = depth.create_view(&wgpu::TextureViewDescriptor {
            label: Some(sampled_label),
            dimension: Some(match kind {
                LocalShadowKind::Point => wgpu::TextureViewDimension::CubeArray,
                LocalShadowKind::Projected => wgpu::TextureViewDimension::D2Array,
            }),
            base_array_layer: 0,
            array_layer_count: Some(layers),
            ..Default::default()
        });
        let cameras: Vec<_> = (0..layers)
            .map(|layer| {
                buffers::uniform(
                    device,
                    &format!("{camera_label}_{layer}"),
                    std::mem::size_of::<[[f32; 4]; 4]>() as u64,
                )
            })
            .collect();
        let camera_bgs = cameras
            .iter()
            .map(|camera| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(bg_label),
                    layout: camera_layout,
                    entries: &[bind::buffer(0, camera)],
                })
            })
            .collect();
        Self {
            kind,
            texture: depth,
            layer_views,
            still: RefCell::new(None),
            sampled_view,
            cameras,
            camera_bgs,
            count: Cell::new(0),
            spheres: RefCell::new(Vec::new()),
            layers: RefCell::new(Vec::new()),
            matrices: RefCell::new(Vec::new()),
            frusta: RefCell::new(Vec::new()),
            texels: RefCell::new(Vec::new()),
            drawn: RefCell::new((0..layers).map(|_| DrawnLayer::default()).collect()),
            clock: Cell::new(0.0),
            held: RefCell::new(Vec::new()),
            sightings: RefCell::default(),
            transform_keys: RefCell::new(Vec::new()),
            signature: Cell::new(0),
            moving_frame: Cell::new(0),
            near: Default::default(),
            commands: Default::default(),
        }
    }

    pub(crate) const fn max_casters(&self) -> usize {
        self.kind.max_casters()
    }

    #[cfg(test)]
    pub(crate) fn read_layers(&self, gfx: &Gfx, casters: usize) -> Vec<f32> {
        let layers = (casters * self.kind.views_per_caster()) as u32;
        let row = POINT_SHADOW_RESOLUTION * 4;
        let size = u64::from(row * POINT_SHADOW_RESOLUTION * layers);
        let staging = buffers::readback(&gfx.device, "local_shadow_readback", size);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::DepthOnly,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(POINT_SHADOW_RESOLUTION),
                },
            },
            wgpu::Extent3d {
                width: POINT_SHADOW_RESOLUTION,
                height: POINT_SHADOW_RESOLUTION,
                depth_or_array_layers: layers,
            },
        );
        gfx.queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let mapped = staging.slice(..).get_mapped_range().expect("mapped");
        bytemuck::cast_slice(&mapped).to_vec()
    }

    #[cfg(test)]
    pub(crate) fn unseen(&self, lamp: usize) -> bool {
        self.sightings.borrow().unseen(lamp, self.clock.get())
    }

    pub(crate) fn invalidate(&self) {
        for drawn in self.drawn.borrow_mut().iter_mut() {
            drawn.key = None;
        }
        if let Some(still) = self.still.borrow_mut().as_mut() {
            still.drawn.fill(None);
        }
    }

    pub(crate) fn lamps(&self) -> Ref<'_, Vec<(Vec3, f32)>> {
        self.spheres.borrow()
    }

    pub(crate) fn matrices(&self) -> Ref<'_, Vec<Mat4>> {
        self.matrices.borrow()
    }

    pub(crate) fn sighted(&self, lamps: &[(Vec3, f32)], seen: impl Fn(usize) -> bool) {
        let now = self.clock.get();
        let mut sightings = self.sightings.borrow_mut();
        sightings.answered = Some(now);
        sightings.at.resize(self.kind.max_casters(), now);
        for (index, at) in sightings.at.iter_mut().enumerate() {
            let same = lamps
                .get(index)
                .zip(self.spheres.borrow().get(index))
                .is_some_and(|(asked, is)| asked.1 == is.1 && asked.0.distance(is.0) <= is.1 * 0.1);
            if !same || seen(index) {
                *at = now;
            }
        }
    }

    pub(crate) fn hold(&self, seconds: f32, layers: &mut [ProjectedShadowLight]) {
        let seconds = f64::from(seconds);
        let now = self.clock.get() + seconds;
        let sightings = self.sightings.borrow();
        let mut held = self.held.borrow_mut();
        held.truncate(layers.len());
        let mut renewed = false;
        for (index, layer) in layers.iter_mut().enumerate() {
            let ProjectedShadowLight {
                view: matrix,
                position,
                range,
                ..
            } = *layer;
            if let Some(held) = held.get_mut(index) {
                held.whole = false;
            }
            let unseen = sightings.unseen(index, now);
            let interval = if unseen {
                UNSEEN_SECONDS
            } else {
                MOVING_SECONDS
            };
            if let Some(held) = held.get_mut(index)
                && held.matrix != matrix
                && seconds > 0.0
                && held.stands_for(&matrix, position, range, unseen)
            {
                let late = now - held.at + seconds * 0.5 - interval;
                if late < 0.0 || (renewed && late < interval * 0.5) {
                    held.whole = held.position.distance(position) > APART;
                    layer.view = held.matrix;
                    layer.position = held.position;
                    continue;
                }
                renewed = true;
            }
            let fresh = Held {
                matrix,
                position,
                range,
                at: now,
                whole: false,
            };
            match held.get_mut(index) {
                Some(held) => *held = fresh,
                None => held.push(fresh),
            }
        }
    }

    pub(crate) fn set_casters<Views: AsRef<[Mat4]>>(
        &self,
        queue: &wgpu::Queue,
        lamps: impl Iterator<Item = (Vec3, f32, LightLayers)>,
        signature: u64,
        placements: impl Iterator<Item = (u64, Views)>,
    ) {
        let mut stored = self.spheres.borrow_mut();
        let mut layers = self.layers.borrow_mut();
        stored.clear();
        layers.clear();
        for (position, range, lit) in lamps {
            stored.push((position, range));
            layers.push(lit);
        }
        self.count.set(stored.len());
        drop((stored, layers));
        if self.signature.replace(signature) == signature {
            return;
        }
        let mut transform_keys = self.transform_keys.borrow_mut();
        let mut frusta = self.frusta.borrow_mut();
        transform_keys.clear();
        frusta.clear();
        let mut texels = self.texels.borrow_mut();
        texels.clear();
        let mut matrices = self.matrices.borrow_mut();
        matrices.clear();
        for (caster, (transform_key, views)) in placements.enumerate() {
            transform_keys.push(transform_key);
            for (face, matrix) in views.as_ref().iter().enumerate() {
                matrices.push(*matrix);
                frusta.push(Frustum::from_view_projection(*matrix));
                let focal = matrix.row(1).truncate().length().max(1.0e-3);
                texels.push(2.0 / (focal * POINT_SHADOW_RESOLUTION as f32));
                queue.write_buffer(
                    &self.cameras[caster * self.kind.views_per_caster() + face],
                    0,
                    bytemuck::cast_slice(&matrix.to_cols_array_2d()),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render<'a>(
        &'a self,
        gfx: &Gfx,
        rows: &StillMeshes,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &LocalShadowPipelines<'a>,
        casters: &Casters<'a>,
        static_bundle: Option<&'a WorldRenderBundle>,
        moving: Option<&'a dyn MovingShadowCasters>,
        refresh_all: bool,
        tolerance: Option<ShadowTolerance>,
    ) {
        let count = self.count.get();
        if count == 0 {
            return;
        }
        let moving_frame = self.moving_frame.get().wrapping_add(1);
        self.moving_frame.set(moving_frame);
        self.commands.borrow_mut().used = 0;
        let views = self.kind.views_per_caster();
        let spheres = self.spheres.borrow();
        let lit = self.layers.borrow();
        let frusta = self.frusta.borrow();
        let transform_keys = self.transform_keys.borrow();
        let texels = self.texels.borrow();
        let clock = self.clock.get() + f64::from(tolerance.map_or(0.0, |view| view.seconds));
        self.clock.set(clock);
        let mut drawn = self.drawn.borrow_mut();
        let mut still = self.still.borrow_mut();
        let mut near = self.near.borrow_mut();
        if near.len() < count {
            near.resize_with(count, Near::default);
        }
        let mut moving_near = Vec::new();
        let held = self.held.borrow();
        let sightings = self.sightings.borrow();
        let unseen_seconds = tolerance
            .filter(|view| view.unseen && view.seconds > 0.0)
            .map(|view| f64::from(view.seconds));
        let mut renewed = false;
        for caster in 0..count {
            let (position, range) = spheres[caster];
            let drawn_from_here = drawn[caster * views..(caster + 1) * views]
                .iter()
                .all(|layer| layer.key.is_some() && layer.transform == transform_keys[caster]);
            let whole = self.kind == LocalShadowKind::Projected
                && held.get(caster).is_some_and(|held| held.whole);
            if !refresh_all && drawn_from_here && whole {
                continue;
            }
            if !refresh_all
                && let Some(seconds) = unseen_seconds
                && sightings.unseen(caster, clock)
            {
                let late = clock - near[caster].looked + seconds * 0.5 - UNSEEN_SECONDS;
                if drawn_from_here && (late < 0.0 || (renewed && late < UNSEEN_SECONDS * 0.5)) {
                    continue;
                }
                renewed = true;
            }
            near[caster].looked = clock;
            let keyed_frustum = match self.kind {
                LocalShadowKind::Point => None,
                LocalShadowKind::Projected => frusta.get(caster).copied(),
            };
            let viewmodel = lit[caster].blocked_by_viewmodel();
            let reaches = |mesh: &GpuMesh, bounds: BoundingSphere| {
                (viewmodel || mesh.render_layer() != RENDER_LAYER_VIEWMODEL)
                    && bounds.center.distance_squared(position) <= (range + bounds.radius).powi(2)
                    && keyed_frustum.is_none_or(|frustum| frustum.intersects(bounds))
            };
            moving_near.clear();
            moving_near.extend(
                casters
                    .moving
                    .iter()
                    .copied()
                    .filter(|(mesh, bounds)| reaches(mesh, *bounds)),
            );
            let near = &mut near[caster];
            let made = Some((transform_keys[caster], casters.order));
            if near.made != made {
                near.made = made;
                near.members.clear();
                near.members
                    .extend((0..casters.still.len() as u32).filter(|index| {
                        let index = *index as usize;
                        reaches(casters.still[index], casters.spheres[index])
                    }));
                near.keys.clear();
                near.keys
                    .extend((caster * views..(caster + 1) * views).map(|layer| {
                        let members = near.members.iter().map(|index| {
                            let index = *index as usize;
                            (casters.still[index], casters.spheres[index])
                        });
                        local_shadow_key(
                            transform_keys[caster],
                            members,
                            frusta.get(layer).copied(),
                        )
                    }));
            }
            let near = &*near;
            for layer in caster * views..(caster + 1) * views {
                let frustum = frusta.get(layer).copied();
                let light = (position, range, frustum);
                let moving = moving.filter(|moving| moving.near(light));
                let still_key = near.keys[layer - caster * views]
                    ^ static_bundle.map_or(0, |bundle| {
                        bundle.local_shadow_key(position, range, frustum)
                    });
                let moving_key = local_shadow_key(0, moving_near.iter().copied(), frustum);
                let key = still_key
                    ^ moving_key
                    ^ moving.map_or(0, |_| moving_frame.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
                let moving_seen = || {
                    moving_near.iter().copied().filter(|(_, bounds)| {
                        frustum.is_none_or(|frustum| frustum.intersects(*bounds))
                    })
                };
                let drawn = &mut drawn[layer];
                if !refresh_all && drawn.key.is_some() {
                    if drawn.key == Some(key) {
                        drawn.at = clock;
                        continue;
                    }
                    let within = tolerance.is_some_and(|tolerance| {
                        drawn.still == still_key
                            && moving.is_none()
                            && drawn.turned(position, moving_seen()).is_some_and(|angle| {
                                let age = (clock - drawn.at) as f32;
                                tolerance.allows(angle, (position, range), texels[layer], age)
                            })
                    });
                    if within {
                        continue;
                    }
                }
                drawn.key = Some(key);
                drawn.still = still_key;
                drawn.transform = transform_keys[caster];
                drawn.at = clock;
                drawn.moving.clear();
                drawn.moving.extend(moving_seen().filter_map(|(mesh, _)| {
                    Some(DrawnCaster {
                        identity: mesh.draw_identity(),
                        revision: mesh.posed_revision(),
                        uniforms: (*mesh.written.borrow())?,
                    })
                }));
                let draw_still = |encoder: &mut wgpu::CommandEncoder, label, view| {
                    let mut pass = self.begin_layer(encoder, label, view, layer, true);
                    let still = near
                        .members
                        .iter()
                        .map(|index| *index as usize)
                        .filter(|index| {
                            frustum
                                .is_none_or(|frustum| frustum.intersects(casters.spheres[*index]))
                        })
                        .map(|index| casters.still[index]);
                    self.draw_still_casters(gfx, rows, &mut pass, pipelines, still);
                    if let Some(bundle) = static_bundle {
                        pass.set_pipeline(pipelines.batched);
                        pass.set_bind_group(1, pipelines.static_model, &[]);
                        bundle.encode_local_shadow_casters(&mut pass, position, range, frustum);
                    }
                };
                let pass_label = self.kind.labels()[5];
                if moving_key == 0 && moving.is_none() {
                    match still.as_ref() {
                        Some(still) if !refresh_all && still.drawn[layer] == Some(still_key) => {
                            still.copy_layer(encoder, &self.texture, layer);
                        }
                        _ => draw_still(encoder, pass_label, &self.layer_views[layer]),
                    }
                    continue;
                }
                let still = still.get_or_insert_with(|| {
                    StillDepth::new(&gfx.device, self.texture.depth_or_array_layers())
                });
                if refresh_all || still.drawn[layer] != Some(still_key) {
                    still.drawn[layer] = Some(still_key);
                    draw_still(encoder, "local_shadow_still_pass", &still.layers[layer]);
                }
                still.copy_layer(encoder, &self.texture, layer);
                let mut pass =
                    self.begin_layer(encoder, pass_label, &self.layer_views[layer], layer, false);
                draw_casters(&mut pass, pipelines, moving_seen().map(|(mesh, _)| mesh));
                if let Some(moving) = moving {
                    pass.set_bind_group(1, pipelines.static_model, &[]);
                    moving.draw(&mut pass, pipelines.instanced, light);
                }
            }
        }
    }

    fn draw_still_casters<'m>(
        &self,
        gfx: &Gfx,
        rows: &StillMeshes,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &LocalShadowPipelines<'_>,
        casters: impl Iterator<Item = &'m GpuMesh>,
    ) {
        let mut commands = Vec::new();
        let mut masked = Vec::new();
        let mut alone = Vec::new();
        for mesh in casters {
            match rows.command(mesh) {
                Some(command) if mesh.alpha_masked() => masked.push(command),
                Some((_, command)) => commands.push(command),
                None => alone.push(mesh),
            }
        }
        let solid = commands.len() as u32;
        masked.sort_unstable_by_key(|(group, _)| *group);
        commands.extend(masked.iter().map(|(_, command)| *command));
        if !commands.is_empty() && rows.bind(gfx, pass) {
            let (buffer, mut at) = self.commands.borrow_mut().write(gfx, &commands);
            let mut draw = |pass: &mut wgpu::RenderPass<'_>, count: u32| {
                pass.multi_draw_indexed_indirect(&buffer, at, count);
                at += u64::from(count) * size_of::<Command>() as u64;
            };
            if solid > 0 {
                pass.set_pipeline(pipelines.batched);
                pass.set_bind_group(1, pipelines.static_model, &[]);
                draw(pass, solid);
            }
            if !masked.is_empty() {
                pass.set_pipeline(pipelines.batched_masked);
            }
            for run in masked.chunk_by(|a, b| a.0 == b.0) {
                pass.set_bind_group(1, rows.binding(run[0].0), &[]);
                draw(pass, run.len() as u32);
            }
        }
        draw_casters(pass, pipelines, alone.into_iter());
    }

    fn begin_layer<'e>(
        &self,
        encoder: &'e mut wgpu::CommandEncoder,
        label: &'static str,
        view: &wgpu::TextureView,
        layer: usize,
        clear: bool,
    ) -> wgpu::RenderPass<'e> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view,
                depth_ops: Some(wgpu::Operations {
                    load: if clear {
                        wgpu::LoadOp::Clear(1.0)
                    } else {
                        wgpu::LoadOp::Load
                    },
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: crate::render::gpu_scopes::render(label),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.camera_bgs[layer], &[]);
        pass
    }
}

fn draw_casters<'m>(
    pass: &mut wgpu::RenderPass<'_>,
    pipelines: &LocalShadowPipelines<'_>,
    casters: impl Iterator<Item = &'m GpuMesh>,
) {
    let mut masked = None;
    for mesh in casters {
        if masked.replace(mesh.alpha_masked()) != Some(mesh.alpha_masked()) {
            pass.set_pipeline(if mesh.alpha_masked() {
                pipelines.masked
            } else {
                pipelines.solid
            });
        }
        pass.set_bind_group(1, mesh.bind_group(), &[]);
        pass.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
        pass.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
    }
}

pub(crate) fn create_shadow_targets(device: &wgpu::Device, resolution: u32) -> ShadowTargets {
    let resolution = resolution.min(device.limits().max_texture_dimension_2d);
    let cascades = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("sun_shadow_cascades"),
        size: wgpu::Extent3d {
            width: resolution,
            height: resolution,
            depth_or_array_layers: SHADOW_CASCADES as u32,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: SHADOW_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let array_view = cascades.create_view(&wgpu::TextureViewDescriptor {
        label: Some("sun_shadow_cascade_array"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    let cascade_target_views = (0..SHADOW_CASCADES as u32)
        .map(|layer| {
            cascades.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sun_shadow_cascade_layer"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        })
        .collect();
    ShadowTargets {
        texture: cascades,
        array_view,
        cascade_target_views,
    }
}

#[derive(Clone, Copy, PartialEq)]
struct SunShadowKey {
    members: u64,
    matrix: glam::Mat4,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ShadowRect {
    low: glam::UVec2,
    high: glam::UVec2,
}

const DAMAGE_TILES: u32 = 32;

fn moving_shadow_rects(
    moving: impl Iterator<Item = BoundingSphere>,
    matrix: glam::Mat4,
    size: u32,
) -> Vec<ShadowRect> {
    let tile = size.div_ceil(DAMAGE_TILES).max(1) as f32;
    let mut rows = [0u32; DAMAGE_TILES as usize];
    let (row_x, row_y) = (matrix.row(0), matrix.row(1));
    let half = size as f32 * 0.5;
    let (reach_x, reach_y) = (
        row_x.truncate().length() * half,
        row_y.truncate().length() * half,
    );
    let tiles = DAMAGE_TILES as i32;
    let to_tile = |texel: f32| ((texel / tile) as i32).clamp(0, tiles);
    for bounds in moving {
        let point = bounds.center.extend(1.0);
        let x = row_x.dot(point) * half + half;
        let y = half - row_y.dot(point) * half;
        let (dx, dy) = (reach_x * bounds.radius + 2.0, reach_y * bounds.radius + 2.0);
        let (x0, x1) = (to_tile(x - dx), to_tile(x + dx) + 1);
        let (y0, y1) = (to_tile(y - dy), (to_tile(y + dy) + 1).min(tiles));
        let x1 = x1.min(tiles);
        if x0 >= x1
            || y0 >= y1
            || x + dx <= 0.0
            || y + dy <= 0.0
            || x - dx >= size as f32
            || y - dy >= size as f32
        {
            continue;
        }
        let span = (x1 - x0) as u32;
        let bits = if span >= 32 {
            u32::MAX
        } else {
            ((1u32 << span) - 1) << x0
        };
        for row in &mut rows[y0 as usize..y1 as usize] {
            *row |= bits;
        }
    }
    let pixel = |tiles: u32| ((tiles as f32 * tile) as u32).min(size);
    let mut rects: Vec<ShadowRect> = Vec::new();
    let mut open: Vec<(u32, u32, usize)> = Vec::new();
    let mut next_open: Vec<(u32, u32, usize)> = Vec::new();
    for (y, row) in rows.iter().enumerate() {
        let mut bits = *row;
        next_open.clear();
        while bits != 0 {
            let start = bits.trailing_zeros();
            let length = (bits >> start).trailing_ones();
            let end = start + length;
            bits &= !(if length >= 32 {
                u32::MAX
            } else {
                ((1u32 << length) - 1) << start
            });
            match open.iter().find(|(s, e, _)| *s == start && *e == end) {
                Some(&(_, _, index)) => {
                    rects[index].high.y = pixel(y as u32 + 1);
                    next_open.push((start, end, index));
                }
                None => {
                    rects.push(ShadowRect {
                        low: glam::UVec2::new(pixel(start), pixel(y as u32)),
                        high: glam::UVec2::new(pixel(end), pixel(y as u32 + 1)),
                    });
                    next_open.push((start, end, rects.len() - 1));
                }
            }
        }
        std::mem::swap(&mut open, &mut next_open);
    }
    rects
}

struct ShadowCell {
    key: u64,
    bounds: BoundingSphere,
    bundles: [wgpu::RenderBundle; SHADOW_CASCADES],
    frame: u64,
}

pub(crate) struct SunShadowCells {
    pub(crate) enabled: bool,
    pub(crate) active: bool,
    cells: std::collections::HashMap<[i32; 4], ShadowCell>,
    frame: u64,
    scene_key: Option<u64>,
    #[cfg(test)]
    pub(crate) rebuilds: usize,
}

impl Default for SunShadowCells {
    fn default() -> Self {
        Self {
            enabled: true,
            active: false,
            cells: Default::default(),
            frame: 0,
            scene_key: None,
            #[cfg(test)]
            rebuilds: 0,
        }
    }
}

impl SunShadowCells {
    pub(crate) fn suspend(&mut self) {
        self.active = false;
        self.cells.clear();
        self.scene_key = None;
    }

    pub(crate) fn refresh(&mut self, gfx: &Gfx, casters: &[&GpuMesh]) {
        self.frame += 1;
        self.active =
            self.enabled && casters.iter().filter(|mesh| mesh.static_shadow).count() >= 128;
        if !self.enabled {
            return;
        }
        if !self.active {
            self.cells.clear();
            self.scene_key = None;
            return;
        }
        let mut scene_key = 0u64;
        let mut count = 0u64;
        for mesh in casters.iter().filter(|mesh| mesh.static_shadow) {
            scene_key ^= mesh.draw_identity().wrapping_add(
                mesh.shadow_revision
                    .get()
                    .wrapping_mul(0x94d0_49bb_1331_11eb),
            );
            count += 1;
        }
        scene_key ^= count.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        if self.scene_key == Some(scene_key) {
            return;
        }
        self.scene_key = Some(scene_key);
        let mut groups: std::collections::HashMap<[i32; 4], Vec<&GpuMesh>> = Default::default();
        for mesh in casters.iter().copied().filter(|mesh| mesh.static_shadow) {
            // Keep large buildings separate from small props: otherwise one
            // building expands a cell enough to draw all its props in every cascade.
            let bounds = mesh.bounds();
            let tier = (bounds.radius.max(1.0) * 2.0).log2().ceil().max(6.0) as i32;
            let edge = 2.0_f32.powi(tier);
            let [x, y, z] = (bounds.center / edge).floor().as_ivec3().to_array();
            let cell = [x, y, z, tier];
            groups.entry(cell).or_default().push(mesh);
        }
        for (cell, mut meshes) in groups {
            let mut key = (meshes.len() as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            let mut low = glam::Vec3::splat(f32::INFINITY);
            let mut high = glam::Vec3::splat(f32::NEG_INFINITY);
            for mesh in &meshes {
                key ^= mesh.draw_identity().wrapping_add(
                    mesh.shadow_revision
                        .get()
                        .wrapping_mul(0x94d0_49bb_1331_11eb),
                );
                let bounds = mesh.bounds();
                let reach = glam::Vec3::splat(bounds.radius);
                low = low.min(bounds.center - reach);
                high = high.max(bounds.center + reach);
            }
            let center = (low + high) * 0.5;
            let bounds = BoundingSphere {
                center,
                radius: (high - center).length() + 12.0,
            };
            if let Some(cached) = self.cells.get_mut(&cell)
                && cached.key == key
            {
                cached.bounds = bounds;
                cached.frame = self.frame;
                continue;
            }
            let mut instances = DynamicInstances::new(true);
            instances.prepare(&gfx.device, &gfx.queue, &mut meshes, None, DrawnAs::Seen);
            let bundles = std::array::from_fn(|cascade| {
                let mut encoder =
                    gfx.device
                        .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                            label: Some("sun_shadow_cell"),
                            color_formats: &[],
                            depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                                format: SHADOW_FORMAT,
                                depth_read_only: false,
                                stencil_read_only: true,
                            }),
                            sample_count: 1,
                            multiview: None,
                        });
                encoder.set_bind_group(0, &gfx.sun_shadows.camera_bgs[cascade], &[]);
                let mut last_masked: Option<bool> = None;
                for mesh in &meshes {
                    let masked = mesh.alpha_masked();
                    if last_masked != Some(masked) {
                        encoder.set_pipeline(if masked {
                            &gfx.shadow_pipelines.sun
                        } else {
                            &gfx.shadow_pipelines.sun_solid
                        });
                        last_masked = Some(masked);
                    }
                    encoder.set_bind_group(1, mesh.bind_group(), &[]);
                    encoder.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                    encoder
                        .set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    encoder.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
                }
                instances.encode_sun_shadow(gfx, &mut encoder, cascade);
                encoder.finish(&wgpu::RenderBundleDescriptor {
                    label: Some("sun_shadow_cell"),
                })
            });
            self.cells.insert(
                cell,
                ShadowCell {
                    key,
                    bounds,
                    bundles,
                    frame: self.frame,
                },
            );
            #[cfg(test)]
            {
                self.rebuilds += 1;
            }
        }
        self.cells.retain(|_, cell| cell.frame == self.frame);
    }

    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, cascade: usize, matrix: glam::Mat4) {
        pass.execute_bundles(
            self.cells
                .values()
                .filter(|cell| scene::sphere_in_cascade(matrix, cell.bounds))
                .map(|cell| &cell.bundles[cascade]),
        );
    }
}

pub(crate) struct SunShadowCache {
    pub(crate) enabled: bool,
    observed: [Option<SunShadowKey>; SHADOW_CASCADES],
    held: [u32; SHADOW_CASCADES],
    destination_keys: [Option<SunShadowKey>; SHADOW_CASCADES],
    footprints: [Vec<footprint::SavedFootprint>; SHADOW_CASCADES],
    pipelines: Option<footprint::FootprintPipelines>,
    #[cfg(test)]
    pub(crate) renders: usize,
    #[cfg(test)]
    pub(crate) restores: usize,
}

impl Default for SunShadowCache {
    fn default() -> Self {
        Self {
            enabled: !cfg!(target_os = "android"),
            observed: [None; SHADOW_CASCADES],
            held: [0; SHADOW_CASCADES],
            destination_keys: [None; SHADOW_CASCADES],
            footprints: Default::default(),
            pipelines: None,
            #[cfg(test)]
            renders: 0,
            #[cfg(test)]
            restores: 0,
        }
    }
}

const MANY_LEAVES: u64 = 150_000;

const LONG_STEP: u32 = 3;

impl SunShadowCache {
    pub(crate) fn invalidate_destination(&mut self) {
        self.destination_keys.fill(None);
        self.observed.fill(None);
        for footprints in &mut self.footprints {
            footprints.clear();
        }
    }

    pub(crate) fn clobbered(&mut self) {
        self.destination_keys.fill(None);
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.footprints
            .iter()
            .flatten()
            .map(|footprint| {
                let extent = footprint.rect.high - footprint.rect.low;
                u64::from(extent.x) * u64::from(extent.y) * 4
            })
            .sum()
    }

    pub(crate) fn prepare(
        &mut self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        casters: &[&GpuMesh],
        moving: &[BoundingSphere],
        cascade: usize,
        matrix: glam::Mat4,
        members: u64,
        leaves: u64,
        drawn: DrawnAs,
        part_bundle: Option<&WorldRenderBundle>,
        terrain: Option<&TerrainScene>,
    ) -> bool {
        if !self.enabled || matrix.row(3) != glam::Vec4::W {
            self.destination_keys[cascade] = None;
            self.footprints[cascade].clear();
            return false;
        }
        let key = SunShadowKey { members, matrix };
        let same = self.observed[cascade] == Some(key);
        self.observed[cascade] = Some(key);
        let held = if same { self.held[cascade] + 1 } else { 0 };
        let before = std::mem::replace(&mut self.held[cascade], held);
        let stable = same || before >= LONG_STEP;
        let size = gfx.sun_shadows.texture.width();
        let mut damage = moving_shadow_rects(moving.iter().copied(), matrix, size);
        let damaged: u64 = damage
            .iter()
            .map(|rect| {
                let extent = rect.high - rect.low;
                u64::from(extent.x) * u64::from(extent.y)
            })
            .sum();
        let most = damaged * 2 > u64::from(size) * u64::from(size);
        let restorable = !most || leaves >= MANY_LEAVES;
        if most && restorable {
            damage = vec![ShadowRect {
                low: glam::UVec2::ZERO,
                high: glam::UVec2::splat(size),
            }];
        }
        if !stable || !restorable {
            self.destination_keys[cascade] = None;
            self.footprints[cascade].clear();
            return false;
        }
        let fresh = self.destination_keys[cascade] != Some(key);
        if fresh {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("stationary_sun_shadow_pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &gfx.sun_shadows.target_views[cascade],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("stationary_sun_shadow_pass"),
                ..Default::default()
            });
            pass.set_bind_group(0, &gfx.sun_shadows.camera_bgs[cascade], &[]);
            let cells = gfx.sun_shadows.cells.borrow();
            let multi = gfx.sun_shadows.multi.borrow();
            let multi = &multi[cascade];
            if multi.active() {
                multi.draw_sun(gfx, &mut pass, cascade);
            } else if cells.active {
                cells.draw(&mut pass, cascade, matrix);
            }
            pass.set_bind_group(0, &gfx.sun_shadows.camera_bgs[cascade], &[]);
            let mut last_masked: Option<bool> = None;
            let volume = scene::CascadeVolume::new(matrix);
            for mesh in casters.iter().copied().filter(|mesh| {
                mesh.static_shadow
                    && if multi.active() {
                        !multi.contains(mesh)
                    } else {
                        !cells.active
                    }
            }) {
                let mut bounds = mesh.bounds();
                bounds.radius += 12.0;
                if !volume.intersects(bounds) {
                    continue;
                }
                let masked = mesh.alpha_masked();
                if last_masked != Some(masked) {
                    pass.set_pipeline(if masked {
                        &gfx.shadow_pipelines.sun
                    } else {
                        &gfx.shadow_pipelines.sun_solid
                    });
                    last_masked = Some(masked);
                }
                let geometry = drawn.geometry(mesh);
                pass.set_bind_group(1, mesh.bind_group(), &[]);
                pass.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
                pass.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..geometry.index_count, 0, 0..1);
            }
            if let Some(bundle) = part_bundle {
                pass.set_pipeline(&gfx.shadow_pipelines.static_sun_solid);
                pass.set_bind_group(0, &gfx.sun_shadows.camera_bgs[cascade], &[]);
                pass.set_bind_group(1, &gfx.static_model_bg, &[]);
                bundle.encode_cascade_casters(&mut pass, matrix);
            }
            if let Some(terrain) = terrain {
                gfx.draw_terrain_shadow(&mut pass, terrain, cascade, matrix);
            }

            #[cfg(test)]
            {
                self.renders += 1;
            }
        } else if !self.footprints[cascade].is_empty() {
            self.pipelines.as_ref().unwrap().restore(
                gfx,
                encoder,
                cascade,
                &self.footprints[cascade],
            );
            #[cfg(test)]
            {
                self.restores += 1;
            }
        }
        let mut before = std::mem::take(&mut self.footprints[cascade]);
        for rect in damage {
            let pipelines = self
                .pipelines
                .get_or_insert_with(|| footprint::FootprintPipelines::new(&gfx.device));
            let held = before.iter().position(|footprint| footprint.rect == rect);
            let saved = held.is_some() && !fresh;
            let footprint = match held {
                Some(index) => before.swap_remove(index),
                None => pipelines.make(gfx, cascade, rect),
            };
            if !saved {
                pipelines.save(encoder, &footprint);
            }
            self.footprints[cascade].push(footprint);
        }
        self.destination_keys[cascade] = Some(key);
        true
    }
}

const CASTER_REACH: f32 = 2048.0;
const RECEIVER_MARGIN: f32 = 168.0;

pub(crate) fn shadow_ortho(
    center: glam::Vec3,
    sun: glam::Vec3,
    radius: f32,
    resolution: u32,
    play: f32,
) -> glam::Mat4 {
    let up = if sun.dot(glam::Vec3::Y).abs() > 0.99 {
        glam::Vec3::Z
    } else {
        glam::Vec3::Y
    };
    let radius = radius.max(1.0);
    // Derive the light basis from its direction, independent of the camera's
    // position. Subtracting two large translated points introduced tiny basis
    // changes that defeated texel snapping and stationary depth reuse.
    let mut view = glam::camera::rh::view::look_to_mat4(glam::Vec3::ZERO, -sun, up);
    let texel = 2.0 * radius / resolution.max(1) as f32;
    let step = (play * std::f32::consts::SQRT_2 / texel).floor().max(1.0) * texel;
    let center = (view.transform_point3(center) / step).round() * step;
    let toward_sun = radius + CASTER_REACH;
    view.w_axis = glam::Vec4::new(-center.x, -center.y, -center.z - toward_sun, 1.0);
    let projection = glam::camera::rh::proj::directx::orthographic(
        -radius,
        radius,
        -radius,
        radius,
        0.05,
        toward_sun + radius + RECEIVER_MARGIN,
    );

    projection * view
}

pub(crate) fn frustum_slice_sphere(near: f32, far: f32, fov_y: f32, aspect: f32) -> (f32, f32) {
    let tan_y = (fov_y * 0.5).tan();
    let tan_x = tan_y * aspect.max(0.01);
    let k_squared = tan_x * tan_x + tan_y * tan_y;
    let axis = 0.5 * (near + far) * (1.0 + k_squared);
    if axis >= far {
        (far, (k_squared * far * far).sqrt())
    } else {
        let radius = (k_squared * far * far + (far - axis) * (far - axis)).sqrt();
        (axis, radius)
    }
}

const CLOSE_REACH: f32 = 1.6;
const CASCADE_RANGE_RATIO: f32 = 1024.0;
const CASCADE_LOG_SHARE: f32 = 0.9;
const CASCADE_DETAIL_REACH: f32 = 560.0;
const CASCADE_BORDER_TEXELS: f32 = 16.0 + 2.0;
const CLOSE_FILTER_METRES: f32 = 0.08;

const FAR_CASCADE_STEP: f32 = 0.125;
const FAR_CASCADE_SUN_STEP: f32 = 0.004_363_3;

pub(crate) fn far_cascade(
    eye: glam::Vec3,
    sun: glam::Vec3,
    quality: ShadowQuality,
    cascades_reach: f32,
    reach: f32,
) -> glam::Mat4 {
    if !reach.is_finite()
        || reach <= cascades_reach * 1.05
        || asterune_env::FAR_SHADOWS.toggle() == Some(false)
    {
        return far_cascade_off();
    }
    let step = reach * FAR_CASCADE_STEP;
    let centre = (eye / step).round() * step;
    let sun = sun.normalize_or(glam::Vec3::Y);
    let elevation =
        (sun.y.clamp(-1.0, 1.0).asin() / FAR_CASCADE_SUN_STEP).round() * FAR_CASCADE_SUN_STEP;
    let azimuth = (sun.z.atan2(sun.x) / FAR_CASCADE_SUN_STEP).round() * FAR_CASCADE_SUN_STEP;
    let quantized = glam::Vec3::new(
        elevation.cos() * azimuth.cos(),
        elevation.sin(),
        elevation.cos() * azimuth.sin(),
    );
    let radius = quantize_shadow_radius(reach + step);
    shadow_ortho(centre, quantized, radius, quality.resolution(), 0.0)
}

pub(crate) fn sun_cascades(
    eye: glam::Vec3,
    forward: glam::Vec3,
    field_of_view: f32,
    aspect: f32,
    sun: glam::Vec3,
    quality: ShadowQuality,
    far: f32,
    reach: f32,
) -> [(glam::Mat4, [f32; 4]); SHADOW_CASCADES] {
    let forward = forward.normalize_or(-glam::Vec3::Z);
    let far = far.max(16.0);
    let near = CAMERA_NEAR.max(0.1);
    let detail = far.min(CASCADE_DETAIL_REACH);
    let outdoor = effects::cascade_splits(
        near.max(detail / CASCADE_RANGE_RATIO),
        detail,
        FAR_CASCADE - 1,
        CASCADE_LOG_SHARE,
    );
    let mut splits = [0.0; FAR_CASCADE];
    splits[0] = CLOSE_REACH.min(outdoor[0] * 0.5);
    splits[1..].copy_from_slice(&outdoor);
    splits[FAR_CASCADE - 1] = far;
    std::array::from_fn(|cascade| {
        if cascade == FAR_CASCADE {
            let map = far_cascade(eye, sun, quality, far, reach);
            return (map, [0.0; 4]);
        }
        let slice_near = if cascade == 0 {
            near
        } else {
            splits[cascade - 1] * 0.75
        };
        let (axis, radius) =
            frustum_slice_sphere(slice_near, splits[cascade], field_of_view, aspect);
        let usable = 1.0 - 2.0 * CASCADE_BORDER_TEXELS / quality.resolution() as f32;
        let padding = if cascade == 0 {
            CLOSE_FILTER_METRES
        } else {
            0.0
        };
        let needed = (radius + padding) / usable;
        let half = quantize_shadow_radius(needed);
        let centre = eye + forward * axis;
        let map = shadow_ortho(centre, sun, half, quality.resolution(), half - needed);
        let at = map.project_point3(centre);
        (map, [at.x, at.y, half / radius, 0.0])
    })
}

pub(crate) fn quantize_shadow_radius(radius: f32) -> f32 {
    let step = 2.0_f32.powf(radius.max(1.0).log2().floor() - 2.0);
    (radius / step).ceil() * step
}

fn local_shadow_key<'m>(
    seed: u64,
    casters: impl Iterator<Item = (&'m GpuMesh, BoundingSphere)>,
    frustum: Option<Frustum>,
) -> u64 {
    casters
        .filter(|(_, bounds)| frustum.is_none_or(|frustum| frustum.intersects(*bounds)))
        .fold(seed, |key, (mesh, _)| {
            let key = key.wrapping_mul(0x100_0000_01b3) ^ mesh.draw_identity();
            key.wrapping_mul(0x100_0000_01b3) ^ mesh.posed_revision()
        })
}

#[cfg(test)]
mod tests {
    use glam::Mat4;

    use super::*;
    use crate::mesh::Vertex;
    use crate::render::geometry::mesh::Geometry;

    #[test]
    fn shadow_quality_parses_names_and_map_sizes() {
        for (value, resolution) in [
            ("low", Some(512)),
            ("medium", Some(1024)),
            ("High", Some(2048)),
            (" ultra ", Some(4096)),
            ("512", Some(512)),
            ("1024", Some(1024)),
            ("2048", Some(2048)),
            ("4096", Some(4096)),
            ("1500", Some(2048)),
            ("best", None),
            ("-1", None),
            ("", None),
        ] {
            let parsed = ShadowQuality::parse(value).map(ShadowQuality::resolution);
            assert_eq!(parsed, resolution, "{value:?}");
        }
    }

    #[test]
    fn moving_casters_invalidate_only_affected_tiles() {
        let matrix =
            glam::camera::rh::proj::directx::orthographic(-100.0, 100.0, -100.0, 100.0, 0.1, 400.0)
                * glam::camera::rh::view::look_to_mat4(
                    glam::Vec3::new(0.0, 200.0, 0.0),
                    -glam::Vec3::Y,
                    glam::Vec3::Z,
                );
        let sphere = |x: f32, z: f32| crate::render::scene::BoundingSphere {
            center: glam::Vec3::new(x, 0.0, z),
            radius: 1.0,
        };
        let rects = moving_shadow_rects(
            [sphere(-90.0, -90.0), sphere(90.0, 90.0)].into_iter(),
            matrix,
            4096,
        );
        let area: u64 = rects
            .iter()
            .map(|rect| u64::from(rect.high.x - rect.low.x) * u64::from(rect.high.y - rect.low.y))
            .sum();
        assert_eq!(rects.len(), 2, "{rects:?}");
        assert!(
            area < 4096 * 4096 / 100,
            "two small casters restore a sliver, got {area}"
        );
        let tall = crate::render::scene::BoundingSphere {
            center: glam::Vec3::ZERO,
            radius: 30.0,
        };
        assert_eq!(
            moving_shadow_rects(std::iter::once(tall), matrix, 4096).len(),
            1
        );
        assert!(moving_shadow_rects(std::iter::empty(), matrix, 4096).is_empty());
    }

    #[test]
    fn imported_scene_shadow_projection_is_stable_inside_texel() {
        let sun = glam::Vec3::new(0.3, 0.8, 0.5).normalize();
        let basis = glam::camera::rh::view::look_to_mat4(glam::Vec3::ZERO, -sun, glam::Vec3::Y);
        let center = basis.inverse().transform_point3(glam::Vec3::splat(100.01));
        let moved = center + basis.inverse().transform_vector3(glam::Vec3::splat(0.0001));
        assert_eq!(
            shadow_ortho(center, sun, 64., 4096, 0.0),
            shadow_ortho(moved, sun, 64., 4096, 0.0)
        );
        let moved = center + basis.inverse().transform_vector3(glam::Vec3::X);
        assert_ne!(
            shadow_ortho(center, sun, 64., 4096, 0.0),
            shadow_ortho(moved, sun, 64., 4096, 0.0)
        );
    }

    #[test]
    fn small_cascades_include_distant_sunward_casters() {
        let sun = glam::Vec3::new(0.7, 0.25, 0.4).normalize();
        let center = glam::Vec3::new(40.0, 12.0, -90.0);
        for radius in [8.0, 60.0, 300.0] {
            let matrix = shadow_ortho(center, sun, radius, 4096, 0.0);
            for along in [400.0 / sun.y, -150.0] {
                let depth = matrix.project_point3(center + sun * along).z;
                assert!((0.0..=1.0).contains(&depth), "{radius} {along}: {depth}");
            }
        }
    }

    #[test]
    fn shadow_cache_invalidation() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU for shadow cache test");
        let vertices = [
            Vertex {
                position: [-2.0, -1.0, -0.5],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                ..Vertex::PLAIN
            },
            Vertex {
                position: [2.0, 1.0, 0.5],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                ..Vertex::PLAIN
            },
            Vertex {
                position: [2.0, -1.0, -0.5],
                normal: [0.0, 1.0, 0.0],
                uv: [0.0, 0.0],
                ..Vertex::PLAIN
            },
        ];
        let geometry = Geometry::new(&gfx, &vertices, &[0, 1, 2]);
        let mut mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        mesh.write_model(&gfx, Mat4::IDENTITY);
        let origin = glam::Vec3::ZERO;
        let key = |seed, mesh: &GpuMesh, frustum| {
            local_shadow_key(seed, std::iter::once((mesh, mesh.bounds())), frustum)
        };
        let empty = local_shadow_key(1, std::iter::empty(), None);
        let initial = key(1, &mesh, None);
        assert_ne!(empty, initial);
        assert_ne!(initial, key(2, &mesh, None));
        mesh.geometry = Geometry::new(&gfx, &vertices, &[2, 1, 0]);
        mesh.write_model(&gfx, Mat4::IDENTITY);
        assert_ne!(initial, key(1, &mesh, None));
        let reversed = key(1, &mesh, None);
        mesh.write_model(&gfx, Mat4::from_rotation_y(0.5));
        assert_ne!(reversed, key(1, &mesh, None));
        let faces = effects::point_shadow_views(origin, 10.0, 0.05);
        let positive_x = Some(Frustum::from_view_projection(faces[0]));
        let negative_x = Some(Frustum::from_view_projection(faces[1]));
        mesh.write_model(&gfx, Mat4::from_translation(glam::Vec3::X * 6.0));
        assert_ne!(empty, key(1, &mesh, positive_x));
        assert_eq!(empty, key(1, &mesh, negative_x));
        mesh.write_model(&gfx, Mat4::from_translation(-glam::Vec3::X * 6.0));
        assert_eq!(empty, key(1, &mesh, positive_x));
        assert_ne!(empty, key(1, &mesh, negative_x));
        mesh.write_model(&gfx, Mat4::from_translation(glam::Vec3::X * 100.0));
        assert_eq!(empty, key(1, &mesh, positive_x));
    }

    fn spot(turn: f32) -> ProjectedShadowLight {
        let position = Vec3::Y * 10.0;
        let view = glam::camera::rh::view::look_to_mat4(
            position,
            glam::Vec3::new(turn.sin(), -1.0, turn.cos()).normalize(),
            Vec3::Y,
        );
        let lens = glam::camera::rh::proj::directx::perspective(1.0, 1.0, 0.1, 20.0);
        ProjectedShadowLight {
            view: lens * view,
            position,
            range: 20.0,
            layers: LightLayers::Both,
        }
    }

    fn views_in_a_second(gfx: &Gfx, frames: u32, speed: f32, seen: bool) -> usize {
        let shadows = &gfx.projected_shadows;
        let seconds = 1.0 / frames as f32;
        let mut views: Vec<Mat4> = Vec::new();
        for frame in 0..2 * frames {
            let mut layers = [spot(frame as f32 * seconds * speed)];
            let now = layers[0].view;
            shadows.hold(seconds, &mut layers);
            gfx.write_projected_shadow_casters(&layers);
            shadows.clock.set(shadows.clock.get() + f64::from(seconds));
            shadows.sighted(&shadows.lamps().clone(), |_| seen);
            if frame >= frames {
                views.push(layers[0].view);
                let off = (layers[0].view.row(0) - now.row(0)).truncate().length();
                assert!(off <= 0.31 * now.row(0).truncate().length());
            }
        }
        views.dedup();
        views.len()
    }

    #[test]
    fn rotating_lamp_shadows_update_at_60hz_visible_10hz_hidden() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU for shadow hold test");
        let seen = views_in_a_second(&gfx, 240, 0.5, true);
        assert!((55..=65).contains(&seen), "{seen} views");
        assert_eq!(views_in_a_second(&gfx, 30, 0.5, true), 30);
        let unseen = views_in_a_second(&gfx, 240, 0.5, false);
        assert!((8..=13).contains(&unseen), "{unseen} views unseen");
    }

    #[cfg(feature = "render-atmosphere")]
    #[test]
    fn fog_marks_lamps_visible() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU for shadow hold test");
        assert!(gfx.local_shadow_tolerance().unseen, "clear air");
        gfx.volumetric_fog.prepare(
            &gfx.device,
            &gfx.queue,
            true,
            64.0,
            true,
            None,
            None,
            Mat4::IDENTITY,
            Vec3::ZERO,
        );
        assert!(!gfx.local_shadow_tolerance().unseen, "in fog");
    }

    #[test]
    fn lamp_teleport_triggers_immediate_redraw() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU for shadow hold test");
        let hold = |layer| {
            let mut layers = [layer];
            gfx.projected_shadows.hold(1.0 / 240.0, &mut layers);
            layers[0].view
        };
        assert_eq!(hold(spot(0.0)), spot(0.0).view);
        assert_eq!(hold(spot(0.001)), spot(0.0).view, "hardly turned");
        assert_eq!(hold(spot(0.2)), spot(0.2).view, "turned");
        let mut moved = spot(0.2);
        moved.view *= Mat4::from_translation(-Vec3::X);
        moved.position += Vec3::X;
        assert_eq!(hold(moved), moved.view, "moved");
    }

    #[test]
    fn shadow_tolerance_is_quarter_pixel() {
        let view = ShadowTolerance {
            eye: Vec3::X * 10.0,
            pixel: 0.001,
            seconds: 0.0,
            unseen: false,
        };
        let lamp = (Vec3::ZERO, 2.0);
        assert!(view.allows(0.0009, lamp, 0.01, 1.0), "1.8 mm");
        assert!(!view.allows(0.0011, lamp, 0.01, 1.0), "2.2 mm");
        let inside = ShadowTolerance {
            eye: Vec3::X,
            ..view
        };
        assert!(!inside.allows(0.0009, lamp, 0.01, 1.0));
        let quick = ShadowTolerance {
            seconds: 1.0 / 240.0,
            ..inside
        };
        assert!(quick.allows(0.002, lamp, 0.01, 2.0 / 240.0));
        assert!(!quick.allows(0.002, lamp, 0.01, 4.0 / 240.0));
        assert!(!quick.allows(0.003, lamp, 0.01, 2.0 / 240.0));
    }

    #[test]
    fn moved_since_bounds_every_vertex() {
        let gfx = Gfx::new_offscreen(32, 32).expect("GPU for shadow motion test");
        let (vertices, indices) = crate::mesh::cuboid(Vec3::new(1.0, 2.0, 3.0));
        let geometry = Geometry::new(&gfx, &vertices, &indices);
        let mut mesh = GpuMesh::new(&gfx, geometry, None, [1.0; 4], [1.0; 2], false, 0);
        let was = Mat4::from_scale_rotation_translation(
            Vec3::new(2.0, 1.0, 0.5),
            glam::Quat::from_rotation_x(0.3),
            Vec3::ONE,
        );
        mesh.write_model(&gfx, was);
        let uniforms = mesh.written.borrow().expect("written");
        assert_eq!(mesh.moved_since(&uniforms), Some(0.0));
        for step in [
            Mat4::from_translation(Vec3::new(0.01, 0.0, 0.02)),
            Mat4::from_rotation_y(0.05),
            Mat4::from_rotation_z(-0.2) * Mat4::from_translation(Vec3::Y * 0.1),
        ] {
            let now = step * was;
            mesh.write_model(&gfx, now);
            let most = vertices
                .iter()
                .map(|vertex| Vec3::from(vertex.position))
                .map(|at| now.transform_point3(at).distance(was.transform_point3(at)))
                .fold(0.0, f32::max);
            let moved = mesh.moved_since(&uniforms).expect("only moved");
            assert!((most..most * 3.0).contains(&moved), "{moved} for {most}");
        }
        mesh.set_material_slot(2, 0);
        mesh.rewrite(&gfx);
        assert_eq!(mesh.moved_since(&uniforms), None, "it looks different");
    }
}
