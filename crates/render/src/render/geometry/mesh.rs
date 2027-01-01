use std::cell::{Cell, RefCell};
use std::rc::Rc;

use asterune_core_types::enums::{MATERIAL_WATER, RENDER_LAYER_DEFAULT};
use glam::Mat4;
use wgpu::util::DeviceExt;

use crate::mesh::pieces::{Piece, pieces};
use crate::mesh::{MeshData, Vertex};
use crate::render::bind;
use crate::render::effects::BlendMode;
use crate::render::geometry::mesh_lod::MeshLods;
use crate::render::gfx::Gfx;
use crate::render::materials::material_library::{
    installed_material_slot, packed_material, want_pictures,
};
use crate::render::materials::material_variants::{installed_variant_slot, with_variant};
use crate::render::pipelines::create_texture;
use crate::render::scene::BoundingSphere;
use crate::render::small_copies::SmallCopies;
use crate::render::uniforms::ModelUniforms;
use crate::render::world_variants::DrawNeeds;

pub struct Geometry {
    pub vbuf: wgpu::Buffer,
    pub ibuf: wgpu::Buffer,
    pub index_count: u32,
    pub vertex_count: u32,
    local_center: Cell<glam::Vec3>,
    local_radius: Cell<f32>,
    local_extent: f32,
    local_box: Option<(glam::Vec3, glam::Vec3)>,
    pub(super) lod_error: f32,
    pieces: Vec<Piece>,
    pub(crate) previous: Option<PreviousPositions>,
    pub(crate) poses: Cell<u64>,
}

/// A skinned mesh's vertex positions as the skinning pass found them before
/// it wrote this frame's: what the vertex shader measures motion vectors
/// from, so temporal anti-aliasing follows a swinging arm rather than only
/// the part it hangs from (which leaves every animated limb smeared). One
/// texel a vertex, `row` to a line; a texture rather than a storage buffer
/// because every GPU can read one in a vertex shader.
pub(crate) struct PreviousPositions {
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) row: u32,
}

pub(crate) const PREVIOUS_POSITIONS_ROW: u32 = 1024;

impl PreviousPositions {
    fn new(gfx: &Gfx, vertex_count: usize) -> Self {
        let row = PREVIOUS_POSITIONS_ROW;
        let texture = gfx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("previous_positions"),
            size: wgpu::Extent3d {
                width: row,
                height: (vertex_count.max(1) as u32).div_ceil(row),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PREVIOUS_POSITIONS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            row,
        }
    }
}

pub(crate) const PREVIOUS_POSITIONS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

pub(crate) fn no_previous_positions(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("no_previous_positions"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: PREVIOUS_POSITIONS_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&Default::default())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MeshFigures {
    pub triangles: u64,
    pub vertices: u64,
    /// Vertex and index buffers.
    pub bytes: u64,
}

impl std::ops::AddAssign for MeshFigures {
    fn add_assign(&mut self, other: Self) {
        self.triangles += other.triangles;
        self.vertices += other.vertices;
        self.bytes += other.bytes;
    }
}

impl std::ops::Mul<u64> for MeshFigures {
    type Output = Self;
    fn mul(self, count: u64) -> Self {
        Self {
            triangles: self.triangles * count,
            vertices: self.vertices * count,
            bytes: self.bytes,
        }
    }
}

pub fn texture_bytes(texture: &wgpu::Texture) -> u64 {
    let format = texture.format();
    let (block_w, block_h) = format.block_dimensions();
    let block = u64::from(format.block_copy_size(None).unwrap_or(4));
    let size = texture.size();
    (0..texture.mip_level_count())
        .map(|level| {
            let mip = size.mip_level_size(level, texture.dimension());
            let across = u64::from(mip.width.div_ceil(block_w));
            let down = u64::from(mip.height.div_ceil(block_h));
            across * down * u64::from(mip.depth_or_array_layers) * block
        })
        .sum()
}

impl Geometry {
    pub fn figures(&self) -> MeshFigures {
        MeshFigures {
            triangles: u64::from(self.index_count / 3),
            vertices: u64::from(self.vertex_count),
            bytes: self.vbuf.size() + self.ibuf.size(),
        }
    }
    pub(crate) fn with_indices(
        gfx: &Gfx,
        source: &Self,
        vertices: &[Vertex],
        indices: &[u32],
        lod_error: f32,
    ) -> Rc<Self> {
        debug_assert!(source.previous.is_none());
        let ibuf = gfx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("lod_ibuf"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
            });
        Rc::new(Self {
            vbuf: source.vbuf.clone(),
            ibuf,
            index_count: indices.len() as u32,
            vertex_count: source.vertex_count,
            local_center: Cell::new(source.local_center.get()),
            local_radius: Cell::new(source.local_radius.get()),
            local_extent: source.local_extent,
            local_box: source.local_box,
            lod_error,
            pieces: if vertices.is_empty() || source.pieces.is_empty() {
                Vec::new()
            } else {
                pieces(vertices, indices)
            },
            previous: None,
            poses: Cell::new(0),
        })
    }

    pub(crate) fn instead_of(
        gfx: &Gfx,
        source: &Self,
        vertices: &[Vertex],
        indices: &[u32],
        lod_error: f32,
    ) -> Rc<Self> {
        Rc::new(Self {
            local_center: Cell::new(source.local_center.get()),
            local_radius: Cell::new(source.local_radius.get()),
            local_extent: source.local_extent,
            local_box: source.local_box,
            lod_error,
            pieces: if source.pieces.is_empty() {
                Vec::new()
            } else {
                pieces(vertices, indices)
            },
            ..Self::whole(&gfx.device, vertices, indices)
        })
    }

    pub fn local_sphere(&self) -> (glam::Vec3, f32) {
        (self.local_center.get(), self.local_radius.get())
    }

    pub(crate) fn local_box(&self) -> Option<(glam::Vec3, glam::Vec3)> {
        self.local_box
    }

    pub(crate) fn corners(&self, model: glam::Mat4) -> [glam::Vec3; 8] {
        let (low, high) = self.local_box.unwrap_or_else(|| {
            let (center, radius) = self.local_sphere();
            (center - radius, center + radius)
        });
        std::array::from_fn(|corner| {
            let side = |axis: usize| corner >> axis & 1 == 1;
            model.transform_point3(glam::Vec3::select(
                glam::BVec3::new(side(0), side(1), side(2)),
                high,
                low,
            ))
        })
    }

    pub(crate) fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    pub fn local_extent(&self) -> f32 {
        self.local_extent
    }

    pub fn set_local_sphere(&self, (center, radius): (glam::Vec3, f32)) {
        self.local_center.set(center);
        self.local_radius.set(radius);
    }

    pub fn new(gfx: &Gfx, vertices: &[Vertex], indices: &[u32]) -> Rc<Self> {
        Rc::new(Self::whole(&gfx.device, vertices, indices))
    }

    pub(crate) fn from_device(
        device: &wgpu::Device,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Rc<Self> {
        Rc::new(Self::whole(device, vertices, indices))
    }

    pub fn in_pieces(gfx: &Gfx, vertices: &[Vertex], indices: &[u32]) -> Rc<Self> {
        Rc::new(Self::in_pieces_on(&gfx.device, vertices, indices))
    }

    pub fn in_pieces_on(device: &wgpu::Device, vertices: &[Vertex], indices: &[u32]) -> Self {
        Self {
            pieces: pieces(vertices, indices),
            ..Self::whole(device, vertices, indices)
        }
    }

    fn whole(device: &wgpu::Device, vertices: &[Vertex], indices: &[u32]) -> Self {
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vbuf"),
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_SRC,
        });
        let ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ibuf"),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
        });
        let (local_center, local_radius) = local_bounding_sphere(vertices);
        Self {
            vbuf,
            ibuf,
            index_count: indices.len() as u32,
            vertex_count: vertices.len() as u32,
            local_center: Cell::new(local_center),
            local_radius: Cell::new(local_radius),
            local_extent: local_extent(vertices),
            local_box: local_box(vertices),
            lod_error: 0.0,
            pieces: Vec::new(),
            previous: None,
            poses: Cell::new(0),
        }
    }
}

impl Geometry {
    pub fn dynamic(
        gfx: &Gfx,
        vertices: &[Vertex],
        indices: &[u32],
        bounds: (glam::Vec3, f32),
    ) -> Rc<Self> {
        let vbuf = gfx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vbuf_dynamic"),
                contents: bytemuck::cast_slice(vertices),
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            });
        let ibuf = gfx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ibuf"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX,
            });
        Rc::new(Self {
            vbuf,
            ibuf,
            index_count: indices.len() as u32,
            vertex_count: vertices.len() as u32,
            local_center: Cell::new(bounds.0),
            local_radius: Cell::new(bounds.1),
            local_extent: 0.0,
            local_box: None,
            lod_error: 0.0,
            pieces: Vec::new(),
            previous: None,
            poses: Cell::new(0),
        })
    }

    pub fn skinned(
        gfx: &Gfx,
        vertex_count: usize,
        indices: &[u32],
        bounds: (glam::Vec3, f32),
    ) -> Rc<Self> {
        let vbuf = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vbuf_skinned"),
            size: (vertex_count.max(1) * std::mem::size_of::<Vertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX
                | wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let ibuf = gfx
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ibuf"),
                contents: bytemuck::cast_slice(indices),
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_SRC,
            });
        Rc::new(Self {
            vbuf,
            ibuf,
            index_count: indices.len() as u32,
            vertex_count: vertex_count as u32,
            local_center: Cell::new(bounds.0),
            local_radius: Cell::new(bounds.1),
            local_extent: 0.0,
            local_box: None,
            lod_error: 0.0,
            pieces: Vec::new(),
            previous: Some(PreviousPositions::new(gfx, vertex_count)),
            poses: Cell::new(0),
        })
    }

    pub fn write_vertices(&self, gfx: &Gfx, vertices: &[Vertex]) {
        debug_assert_eq!(vertices.len() as u32, self.vertex_count);
        gfx.queue
            .write_buffer(&self.vbuf, 0, bytemuck::cast_slice(vertices));
    }
}

pub fn local_extent(vertices: &[Vertex]) -> f32 {
    vertices
        .iter()
        .map(|vertex| glam::Vec3::from(vertex.position).abs().max_element())
        .fold(0.0, f32::max)
}

fn local_box(vertices: &[Vertex]) -> Option<(glam::Vec3, glam::Vec3)> {
    vertices
        .iter()
        .map(|vertex| glam::Vec3::from(vertex.position))
        .fold(None, |bounds, position| {
            let (low, high) = bounds.unwrap_or((position, position));
            Some((low.min(position), high.max(position)))
        })
}

pub fn local_bounding_sphere(vertices: &[Vertex]) -> (glam::Vec3, f32) {
    let Some((min, max)) = local_box(vertices) else {
        return (glam::Vec3::ZERO, 0.0);
    };
    let center = (min + max) * 0.5;
    let mut radius_squared = 0.0_f32;
    for vertex in vertices {
        radius_squared =
            radius_squared.max((glam::Vec3::from(vertex.position) - center).length_squared());
    }
    (center, radius_squared.sqrt())
}

impl Gfx {
    pub fn upload_texture(&self, rgba: &[u8], size: u32) -> wgpu::TextureView {
        self.finish_gpu_work();
        create_texture(&self.device, &self.queue, rgba, size)
    }

    pub(crate) fn model_bind_group(
        &self,
        uniforms: &super::model_uniforms::ModelUniformSlot,
        color: &wgpu::TextureView,
        repeat: bool,
        normal: Option<&wgpu::TextureView>,
        surface: Option<&wgpu::TextureView>,
        emissive: Option<&wgpu::TextureView>,
        previous: Option<&PreviousPositions>,
    ) -> wgpu::BindGroup {
        self.pending_bind(repeat)
            .make(uniforms, color, normal, surface, emissive, previous)
    }

    fn pending_bind(&self, repeat: bool) -> PendingBind {
        PendingBind {
            device: self.device.clone(),
            layout: self.model_bgl.clone(),
            sampler: if repeat {
                self.sampler_repeat.clone()
            } else {
                self.sampler_clamp.clone()
            },
            white: self.white_texture_view.clone(),
            flat_normal: self.flat_normal_view.clone(),
            no_previous: self.no_previous_positions_view.clone(),
        }
    }
}

struct PendingBind {
    device: wgpu::Device,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    white: wgpu::TextureView,
    flat_normal: wgpu::TextureView,
    no_previous: wgpu::TextureView,
}

impl PendingBind {
    fn make(
        &self,
        uniforms: &super::model_uniforms::ModelUniformSlot,
        color: &wgpu::TextureView,
        normal: Option<&wgpu::TextureView>,
        surface: Option<&wgpu::TextureView>,
        emissive: Option<&wgpu::TextureView>,
        previous: Option<&PreviousPositions>,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("model_bg"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.binding(),
                },
                bind::view(1, color),
                bind::sampler(2, &self.sampler),
                bind::view(3, normal.unwrap_or(&self.flat_normal)),
                bind::view(4, surface.unwrap_or(&self.white)),
                bind::view(5, emissive.unwrap_or(&self.white)),
                bind::view(6, previous.map_or(&self.no_previous, |p| &p.view)),
            ],
        })
    }
}

/// Bit positions must match `SURFACE_*` in `world.wgsl`.
pub const SURFACE_NORMAL: u32 = 1;
pub const SURFACE_ROUGHNESS: u32 = 2;
pub const SURFACE_METALNESS: u32 = 4;
pub const SURFACE_EMISSIVE: u32 = 8;
pub const SURFACE_APPEARANCE: u32 = 16;
pub const SURFACE_EMISSIVE_COLOR: u32 = 32;
pub const SURFACE_OCCLUSION: u32 = 1 << 24;
pub const SURFACE_NORMAL_RG: u32 = 1 << 25;
pub const SURFACE_EMISSIVE_MISSING: u32 = 1 << 26;
pub const SURFACE_FILTER_CUTOUT: u32 = 1 << 27;

pub struct SurfaceBinding {
    pub color: Option<Rc<wgpu::TextureView>>,
    pub normal: Option<Rc<wgpu::TextureView>>,
    pub surface: Option<Rc<wgpu::TextureView>>,
    pub emissive: Option<Rc<wgpu::TextureView>>,
    pub flags: u32,
    pub key: u64,
}

pub struct GpuMesh {
    pub id: u64,
    pub geometry: Rc<Geometry>,
    pub lod_echo: Option<Rc<Geometry>>,
    pub levels: Option<Rc<MeshLods>>,
    pub pictured: bool,
    uniform_buf: super::model_uniforms::ModelUniformSlot,
    bind_group: std::cell::OnceCell<wgpu::BindGroup>,
    pending_bind: RefCell<Option<Box<PendingBind>>>,
    pub base_color: [f32; 4],
    uv_scale: [f32; 2],
    use_texture: bool,
    color_view: wgpu::TextureView,
    repeat_sampler: bool,
    surface_maps: u32,
    surface_key: Option<u64>,
    pub surface_residency: Option<Rc<SurfaceBinding>>,
    pub texture_residency: Option<Rc<wgpu::TextureView>>,
    pub surface_sync_stamp: Option<(u64, u64)>,
    surface_style: u32,
    material: u32,
    surface_types: u32,
    reflectance: f32,
    force_transparent: bool,
    blend: BlendMode,
    cast_shadow: bool,
    haloless: bool,
    pub static_shadow: bool,
    pub shadow_revision: Cell<u64>,
    pub synced_revision: Cell<u64>,
    pub synced_visual_revision: Cell<u64>,
    pub synced_eye: Cell<glam::Vec3>,
    pub(crate) caster_revision: Cell<u64>,
    pub(super) still_slot: Cell<u32>,
    render_layer: u8,
    visibility_mask: u32,
    pub center: Cell<glam::Vec3>,
    radius: Cell<f32>,
    pub(crate) written: RefCell<Option<ModelUniforms>>,
    motion: Cell<Option<MeshMotion>>,
    lod_fade: Cell<f32>,
    hidden: Cell<bool>,
    pub shadow_only: Cell<bool>,
    outside_gi: bool,
    debug_tint: Cell<Option<[f32; 3]>>,
    mixed_tint: Cell<Option<[f32; 4]>>,
}

#[derive(Clone, Copy)]
struct MeshMotion {
    frame: u64,
    model: Mat4,
    previous: Mat4,
}

impl GpuMesh {
    pub fn texture_views(&self) -> Vec<Rc<wgpu::TextureView>> {
        let mut views: Vec<Rc<wgpu::TextureView>> =
            self.texture_residency.iter().cloned().collect();
        if let Some(surface) = &self.surface_residency {
            views.extend(
                [
                    &surface.color,
                    &surface.normal,
                    &surface.surface,
                    &surface.emissive,
                ]
                .into_iter()
                .flatten()
                .cloned(),
            );
        }
        views
    }

    pub fn new(
        gfx: &Gfx,
        geometry: Rc<Geometry>,
        texture_rgba: Option<(&[u8], u32)>,
        base_color: [f32; 4],
        uv_scale: [f32; 2],
        repeat_sampler: bool,
        surface_style: u32,
    ) -> Self {
        let owned_view = texture_rgba
            .map(|(pixels, size)| create_texture(&gfx.device, &gfx.queue, pixels, size));
        Self::with_texture(
            gfx,
            geometry,
            owned_view.as_ref(),
            base_color,
            uv_scale,
            repeat_sampler,
            surface_style,
        )
    }

    pub fn with_texture(
        gfx: &Gfx,
        geometry: Rc<Geometry>,
        texture_view: Option<&wgpu::TextureView>,
        base_color: [f32; 4],
        uv_scale: [f32; 2],
        repeat_sampler: bool,
        surface_style: u32,
    ) -> Self {
        let uniform_buf = gfx.model_uniforms.borrow_mut().allocate(&gfx.device);

        let use_texture = texture_view.is_some();
        let texture_view = texture_view.unwrap_or(&gfx.white_texture_view).clone();

        Self {
            geometry,
            lod_echo: None,
            levels: None,
            pictured: false,
            uniform_buf,
            bind_group: std::cell::OnceCell::new(),
            pending_bind: RefCell::new(Some(Box::new(gfx.pending_bind(repeat_sampler)))),
            base_color,
            uv_scale,
            use_texture,
            color_view: texture_view,
            repeat_sampler,
            surface_maps: 0,
            surface_key: None,
            surface_residency: None,
            texture_residency: None,
            surface_sync_stamp: None,
            surface_style,
            material: 0,
            surface_types: 0,
            reflectance: 0.0,
            force_transparent: false,
            blend: BlendMode::Alpha,
            cast_shadow: true,
            haloless: false,
            static_shadow: false,
            shadow_revision: Cell::new(0),
            synced_revision: Cell::new(u64::MAX),
            synced_visual_revision: Cell::new(u64::MAX),
            synced_eye: Cell::new(glam::Vec3::splat(f32::NAN)),
            caster_revision: Cell::new(0),
            still_slot: Cell::new(u32::MAX),
            render_layer: RENDER_LAYER_DEFAULT,
            visibility_mask: 1,
            id: next_mesh_id(),
            center: Cell::new(glam::Vec3::ZERO),
            radius: Cell::new(1.0),
            written: RefCell::new(None),
            motion: Cell::new(None),
            lod_fade: Cell::new(0.0),
            hidden: Cell::new(false),
            shadow_only: Cell::new(false),
            outside_gi: false,
            debug_tint: Cell::new(None),
            mixed_tint: Cell::new(None),
        }
    }

    pub fn from_mesh_data(gfx: &Gfx, mesh: &MeshData) -> Self {
        let geometry = Geometry::new(gfx, &mesh.vertices, &mesh.indices);
        Self::new(
            gfx,
            geometry,
            mesh.texture_rgba
                .as_deref()
                .map(|pixels| (pixels, mesh.texture_size)),
            mesh.base_color,
            [1.0, 1.0],
            false,
            0,
        )
    }

    pub fn set_color(&mut self, color: [f32; 4]) {
        self.base_color = color;
    }

    pub fn set_uv_scale(&mut self, scale: [f32; 2]) {
        self.uv_scale = scale;
    }

    pub fn set_material(&mut self, material: u8, asset: &str) {
        self.set_material_slot(material, installed_material_slot(asset));
    }

    pub fn set_material_slot(&mut self, material: u8, slot: u32) {
        want_pictures(material, slot);
        self.material = packed_material(material, slot);
    }

    pub fn set_material_variant(&mut self, name: &str, material: u8) {
        self.material = with_variant(self.material, installed_variant_slot(name, material));
    }

    pub fn set_surface_appearance_slot(&mut self, slot: u32) {
        self.material = with_variant(self.material, slot);
    }

    pub fn set_surface_maps(
        &mut self,
        gfx: &Gfx,
        color: Option<&wgpu::TextureView>,
        normal: Option<&wgpu::TextureView>,
        surface: Option<&wgpu::TextureView>,
        emissive: Option<&wgpu::TextureView>,
        flags: u32,
    ) {
        if let Some(color) = color {
            self.color_view = color.clone();
            self.use_texture = true;
            self.repeat_sampler = true;
        }
        if normal.is_some() || surface.is_some() || emissive.is_some() {
            self.repeat_sampler = true;
        }
        self.surface_maps = flags;
        self.surface_residency = None;
        self.surface_key = None;
        self.surface_sync_stamp = None;
        self.id = next_mesh_id();
        self.set_bind_group(gfx.model_bind_group(
            &self.uniform_buf,
            &self.color_view,
            self.repeat_sampler,
            normal,
            surface,
            emissive,
            self.geometry.previous.as_ref(),
        ));
        self.forget_written();
    }

    pub fn wear_small_copies(&mut self, gfx: &Gfx, copies: &mut SmallCopies) -> bool {
        if self.surface_residency.is_none() && self.texture_residency.is_none() {
            return false;
        }
        let color = self.use_texture.then(|| copies.of(gfx, &self.color_view));
        let maps = self.surface_residency.take().map(|worn| {
            let mut small =
                |map: &Option<Rc<wgpu::TextureView>>| map.as_ref().map(|map| copies.of(gfx, map));
            SurfaceBinding {
                color: color.clone(),
                normal: small(&worn.normal),
                surface: small(&worn.surface),
                emissive: small(&worn.emissive),
                flags: worn.flags,
                key: worn.key,
            }
        });
        let texture = self.texture_residency.take().and(color.clone());
        self.set_surface_maps(
            gfx,
            color.as_deref(),
            maps.as_ref().and_then(|maps| maps.normal.as_deref()),
            maps.as_ref().and_then(|maps| maps.surface.as_deref()),
            maps.as_ref().and_then(|maps| maps.emissive.as_deref()),
            self.surface_maps,
        );
        self.rewrite(gfx);
        self.surface_residency = maps.map(Rc::new);
        self.texture_residency = texture;
        true
    }

    pub fn set_geometry(&mut self, gfx: &Gfx, geometry: Rc<Geometry>) {
        let view = |geometry: &Geometry| geometry.previous.as_ref().map(|p| p.view.clone());
        let rebind = view(&self.geometry) != view(&geometry);
        self.geometry = geometry;
        if rebind {
            self.rebind(gfx);
        }
    }

    fn forget_written(&self) {
        self.written.replace(None);
        self.synced_revision.set(u64::MAX);
    }

    pub fn rebind(&mut self, gfx: &Gfx) {
        let maps = self.surface_residency.clone();
        let maps = maps.as_deref();
        self.id = next_mesh_id();
        self.set_bind_group(gfx.model_bind_group(
            &self.uniform_buf,
            &self.color_view,
            self.repeat_sampler,
            maps.and_then(|maps| maps.normal.as_deref()),
            maps.and_then(|maps| maps.surface.as_deref()),
            maps.and_then(|maps| maps.emissive.as_deref()),
            self.geometry.previous.as_ref(),
        ));
        self.forget_written();
    }

    pub fn bind_group(&self) -> &wgpu::BindGroup {
        self.bind_group.get_or_init(|| {
            let pending = self
                .pending_bind
                .borrow_mut()
                .take()
                .expect("a mesh with no bind group holds how to make one");
            pending.make(
                &self.uniform_buf,
                &self.color_view,
                None,
                None,
                None,
                self.geometry.previous.as_ref(),
            )
        })
    }

    pub fn bound(&self) -> bool {
        self.bind_group.get().is_some()
    }

    fn set_bind_group(&mut self, group: wgpu::BindGroup) {
        self.bind_group = std::cell::OnceCell::from(group);
        *self.pending_bind.get_mut() = None;
    }

    pub fn surface_key(&self) -> Option<u64> {
        self.surface_key
    }

    pub(crate) fn instance_texture_key(&self) -> Option<(wgpu::TextureView, bool, usize)> {
        if !self.can_instance_texture() {
            return None;
        }
        Some((
            self.color_view.clone(),
            self.repeat_sampler,
            self.surface_residency
                .as_ref()
                .map_or(0, |maps| Rc::as_ptr(maps) as usize),
        ))
    }

    pub(crate) fn can_instance_texture(&self) -> bool {
        self.surface_maps == 0 || self.surface_residency.is_some()
    }

    pub fn set_surface_key(&mut self, key: u64) {
        self.surface_key = Some(key);
    }

    pub fn material_word(&self) -> u32 {
        self.material
    }

    pub(crate) fn draw_needs(&self) -> DrawNeeds {
        DrawNeeds::of_meta(self.draw_meta())
    }

    pub(crate) fn draw_meta(&self) -> [u32; 4] {
        [
            self.use_texture as u32 | (self.surface_maps << 1),
            self.surface_style,
            self.material,
            self.surface_types,
        ]
    }

    fn material_id(&self) -> u32 {
        self.material & 0xff
    }

    pub fn set_surface_types(&mut self, surfaces: [u8; 6]) {
        self.surface_types = pack_surface_types(surfaces);
    }

    pub fn set_reflectance(&mut self, reflectance: f32) {
        self.reflectance = reflectance.clamp(0.0, 1.0);
    }

    pub fn set_decal(&mut self) {
        self.force_transparent = true;
    }

    pub fn set_blend_mode(&mut self, blend: BlendMode) {
        self.blend = blend;
    }

    pub fn blend(&self) -> BlendMode {
        self.blend
    }

    pub fn set_cast_shadow(&mut self, enabled: bool) {
        self.cast_shadow = enabled;
    }

    pub fn set_outside_gi(&mut self, outside: bool) {
        self.outside_gi = outside;
    }

    pub(crate) fn reflectance(&self) -> f32 {
        self.reflectance
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn colour_texture(&self) -> Option<&wgpu::TextureView> {
        self.use_texture.then_some(&self.color_view)
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn emission_mask(&self) -> Option<&wgpu::TextureView> {
        let maps = self.surface_residency.as_deref()?;
        if maps.flags & SURFACE_APPEARANCE == 0 {
            None
        } else if maps.flags & SURFACE_EMISSIVE_COLOR != 0 {
            maps.emissive.as_deref()
        } else if maps.flags & SURFACE_EMISSIVE != 0 {
            maps.surface.as_deref()
        } else {
            None
        }
    }

    #[cfg(any(feature = "render-gi", feature = "render-reflections"))]
    pub(crate) fn outside_gi(&self) -> bool {
        self.outside_gi
    }

    pub fn casts_shadow(&self) -> bool {
        self.cast_shadow
            && !self.alpha_blended()
            && !self.force_transparent
            && self.material_id() != u32::from(MATERIAL_WATER)
    }

    pub fn set_render_layer(&mut self, layer: u8) {
        self.render_layer = layer;
    }

    pub fn set_visibility_mask(&mut self, mask: u32) {
        self.visibility_mask = mask;
    }

    pub fn visibility_mask(&self) -> u32 {
        self.visibility_mask
    }

    pub fn render_layer(&self) -> u8 {
        self.render_layer
    }

    pub fn is_neon(&self) -> bool {
        self.material_id() == 2 && !self.haloless
    }

    pub fn set_haloless(&mut self, haloless: bool) {
        self.haloless = haloless;
    }

    pub fn is_haloless(&self) -> bool {
        self.haloless
    }

    pub fn is_water(&self) -> bool {
        self.material_id() == u32::from(MATERIAL_WATER) && !self.use_texture
    }

    pub fn write_model(&self, gfx: &Gfx, model: Mat4) {
        let max_scale = model
            .x_axis
            .truncate()
            .length()
            .max(model.y_axis.truncate().length())
            .max(model.z_axis.truncate().length());
        self.write_model_with_scale(gfx, model, max_scale);
    }

    pub fn write_model_with_scale(&self, gfx: &Gfx, model: Mat4, max_scale: f32) {
        let (center, radius) = self.geometry.local_sphere();
        self.center.set(model.transform_point3(center));
        self.radius.set(radius * max_scale);
        let frame = gfx.temporal.frame.get();
        let previous = match self.motion.get() {
            Some(motion) if motion.frame == frame => motion.previous,
            Some(motion) => motion.model,
            None => model,
        };
        self.motion.set(Some(MeshMotion {
            frame,
            model,
            previous,
        }));
        self.upload(gfx, model, previous);
    }

    pub fn rewrite(&self, gfx: &Gfx) {
        if let Some(motion) = self.motion.get() {
            self.upload(gfx, motion.model, motion.previous);
        }
    }

    pub(crate) fn settle(&self, gfx: &Gfx) {
        let frame = gfx.temporal.frame.get();
        let Some(motion) = self.motion.get() else {
            return;
        };
        if motion.frame == frame || motion.previous == motion.model {
            return;
        }
        self.motion.set(Some(MeshMotion {
            frame,
            model: motion.model,
            previous: motion.model,
        }));
        self.upload(gfx, motion.model, motion.model);
    }

    fn upload(&self, gfx: &Gfx, model: Mat4, previous: Mat4) {
        let uniforms = ModelUniforms {
            model: model.to_cols_array_2d(),
            previous_model: previous.to_cols_array_2d(),
            base_color: match self.debug_tint.get() {
                Some([r, g, b]) => [r, g, b, -1.0],
                None => match self.mixed_tint.get() {
                    Some([r, g, b, share]) => {
                        let [br, bg, bb, ba] = self.base_color;
                        let mix = |own: f32, tint: f32| own + (tint - own) * share;
                        [mix(br, r), mix(bg, g), mix(bb, b), ba]
                    }
                    None => self.base_color,
                },
            },
            uv_scale: self.uv_scale,
            use_texture: self.use_texture as u32 | (self.surface_maps << 1),
            surface_style: self.surface_style,
            material: self.material,
            surface_types: self.surface_types,
            reflectance: self.reflectance,
            render_layer: u32::from(self.render_layer),
            lod_fade: self.lod_fade.get(),
            previous_positions: self.geometry.previous.as_ref().map_or(0, |p| p.row),
            extent: self.geometry.local_extent(),
            lod_shadow_offset: self.lod_echo.as_ref().map_or(0.0, |echo| {
                self.radius.get() * BOX_PER_SPHERE * echo.lod_error.max(self.geometry.lod_error)
            }),
        };
        if *self.written.borrow() == Some(uniforms) {
            return;
        }
        self.shadow_revision
            .set(self.shadow_revision.get().wrapping_add(1));
        let was = self.written.replace(Some(uniforms));
        if was.map(cast_uniforms) != Some(cast_uniforms(uniforms)) {
            self.caster_revision
                .set(self.caster_revision.get().wrapping_add(1));
        }
        self.uniform_buf
            .write(&gfx.queue, &uniforms, gfx.model_uniforms.borrow().batching);
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn posed_revision(&self) -> u64 {
        self.shadow_revision
            .get()
            .wrapping_add(self.geometry.poses.get())
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn moved_since(&self, was: &ModelUniforms) -> Option<f32> {
        let now = (*self.written.borrow())?;
        if self.geometry.previous.is_some() {
            return None;
        }
        let placed = ModelUniforms {
            model: now.model,
            previous_model: now.previous_model,
            ..*was
        };
        if placed != now {
            return None;
        }
        let (center, radius) = self.geometry.local_sphere();
        let change = Mat4::from_cols_array_2d(&now.model) - Mat4::from_cols_array_2d(&was.model);
        let turned = [change.x_axis, change.y_axis, change.z_axis]
            .iter()
            .map(|axis| axis.truncate().length_squared())
            .sum::<f32>()
            .sqrt();
        Some(change.transform_point3(center).length() + turned * radius)
    }

    pub fn set_mixed_tint(&self, gfx: &Gfx, tint: Option<[f32; 4]>) {
        if self.mixed_tint.replace(tint) != tint {
            self.rewrite(gfx);
        }
    }

    pub fn set_debug_tint(&self, gfx: &Gfx, tint: Option<[f32; 3]>) {
        if self.debug_tint.replace(tint) != tint {
            self.rewrite(gfx);
        }
    }

    pub fn model(&self) -> Option<Mat4> {
        self.motion.get().map(|motion| motion.model)
    }

    pub fn previous_model(&self) -> Option<Mat4> {
        self.motion.get().map(|motion| motion.previous)
    }

    pub fn set_lod_fade(&self, share: f32) {
        self.lod_fade
            .set(if share >= 1.0 { 0.0 } else { share.max(1e-3) });
    }

    pub fn lod_fade(&self) -> f32 {
        self.lod_fade.get()
    }

    pub fn set_hidden(&self, hidden: bool, keep_shadow: bool) {
        self.hidden.set(hidden);
        self.shadow_only.set(hidden && keep_shadow);
    }

    pub fn is_hidden(&self) -> bool {
        self.hidden.get()
    }

    pub fn world_sphere(&self) -> (glam::Vec3, f32) {
        (self.center.get(), self.radius.get())
    }

    pub fn world_corners(&self) -> [glam::Vec3; 8] {
        let model = self.written.borrow().map_or(Mat4::IDENTITY, |uniforms| {
            Mat4::from_cols_array_2d(&uniforms.model)
        });
        self.geometry.corners(model)
    }

    pub(crate) fn bounds(&self) -> BoundingSphere {
        BoundingSphere {
            center: self.center.get(),
            radius: self.radius.get(),
        }
    }

    pub(crate) fn surface_alpha_mode(&self) -> u32 {
        (self.surface_maps >> 6) & 3
    }

    pub(crate) fn alpha_masked(&self) -> bool {
        self.surface_alpha_mode() == 2
    }

    pub(crate) fn alpha_blended(&self) -> bool {
        self.surface_alpha_mode() == 3
    }

    pub(crate) fn is_decal(&self) -> bool {
        self.force_transparent
    }

    pub(crate) fn draw_whole(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(1, self.bind_group(), &[]);
        pass.set_vertex_buffer(0, Some(self.geometry.vbuf.slice(..)));
        pass.set_index_buffer(self.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.geometry.index_count, 0, 0..1);
    }

    #[cfg(any(test, feature = "render-shadows"))]
    pub fn drawn_colour(&self) -> Option<[f32; 4]> {
        self.written.borrow().map(|uniforms| uniforms.base_color)
    }

    pub fn draw_identity(&self) -> u64 {
        self.identity(&self.geometry)
    }

    pub(crate) fn identity(&self, geometry: &Rc<Geometry>) -> u64 {
        let geometry = Rc::as_ptr(geometry) as usize as u64;
        let mut hash = self.id.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        hash ^= geometry.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        hash ^= hash >> 31;
        hash
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn caster(&self, texel: f32) -> &Rc<Geometry> {
        let Some(levels) = &self.levels else {
            return &self.geometry;
        };
        // A solid surface must not fall behind its own shadow; leaves may.
        let slack = texel * if self.alpha_masked() { 2.5 } else { 0.75 };
        let error = slack / (self.radius.get() * BOX_PER_SPHERE).max(1e-6);
        levels
            .caster(error, self.pictured)
            .filter(|level| {
                (self.pictured && self.alpha_masked()) || level.lod_error >= self.geometry.lod_error
            })
            .unwrap_or(&self.geometry)
    }
}

const BOX_PER_SPHERE: f32 = 1.732_050_8;

fn cast_uniforms(uniforms: ModelUniforms) -> ModelUniforms {
    ModelUniforms {
        previous_model: [[0.0; 4]; 4],
        base_color: [0.0, 0.0, 0.0, uniforms.base_color[3]],
        surface_types: 0,
        reflectance: 0.0,
        lod_fade: 0.0,
        lod_shadow_offset: 0.0,
        ..uniforms
    }
}

fn next_mesh_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn pack_surface_types(surfaces: [u8; 6]) -> u32 {
    surfaces
        .into_iter()
        .enumerate()
        .fold(0, |packed, (face, surface)| {
            packed | (u32::from(surface.min(15)) << (face * 4))
        })
}
