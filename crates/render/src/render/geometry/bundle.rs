use std::cell::RefCell;
use std::rc::Rc;

use wgpu::util::DeviceExt;

use crate::render::geometry::gpu_cull::{GpuCullWorld, gpu_culling_enabled};
use crate::render::geometry::mesh::{Geometry, GpuMesh, pack_surface_types};
use crate::render::gfx::Gfx;
use crate::render::materials::material_library::{
    installed_material_slot, packed_material, want_pictures,
};
use crate::render::materials::material_variants::MaterialRows;
use crate::render::multisample::world_multisampled;
#[cfg(feature = "render-shadows")]
use crate::render::scene::sphere_in_cascade;
use crate::render::scene::{BoundingSphere, Frustum};
use crate::render::uniforms::ModelUniforms;
use crate::render::world_variants::{DrawNeeds, VariantKey};

pub const FAST_CLUSTER_BATCH_MAX_VERTICES: u32 = 32_768;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct StaticInstance {
    model: [[f32; 4]; 4],
    base_color: [f32; 4],
    part_params: [f32; 4],
    pub(crate) part_meta: [u32; 4],
}

impl StaticInstance {
    pub(crate) fn part_params(&self) -> [f32; 4] {
        self.part_params
    }

    #[cfg(feature = "particles")]
    pub(crate) fn model_matrix(&self) -> glam::Mat4 {
        glam::Mat4::from_cols_array_2d(&self.model)
    }

    pub(crate) fn from_model(model: ModelUniforms) -> Self {
        Self {
            model: model.model,
            base_color: model.base_color,
            part_params: [
                model.uv_scale[0],
                model.uv_scale[1],
                model.reflectance,
                model.extent,
            ],
            part_meta: [
                model.use_texture,
                model.surface_style,
                model.material,
                model.surface_types,
            ],
        }
    }

    pub fn part(
        model: glam::Mat4,
        base_color: [f32; 4],
        material: u8,
        material_asset: &str,
        surfaces: [u8; 6],
        reflectance: f32,
    ) -> Self {
        let scale = model.to_scale_rotation_translation().0;
        let slot = installed_material_slot(material_asset);
        want_pictures(material, slot);
        Self {
            model: model.to_cols_array_2d(),
            base_color,
            part_params: [
                (scale.x / 2.0).max(1.0),
                (scale.z / 2.0).max(1.0),
                reflectance.clamp(0.0, 1.0),
                0.0,
            ],
            part_meta: [
                0,
                1,
                packed_material(material, slot),
                pack_surface_types(surfaces),
            ],
        }
    }

    pub(crate) fn with_extent(mut self, extent: f32) -> Self {
        if !matches!(self.part_meta[1], 4 | 5) {
            self.part_params[3] = extent;
        }
        self
    }

    #[cfg(any(test, feature = "particles"))]
    pub fn particle(
        model: glam::Mat4,
        base_color: [f32; 4],
        surface_style: u32,
        depth: f32,
        moved: glam::Vec3,
    ) -> Self {
        Self {
            model: model.to_cols_array_2d(),
            base_color,
            part_params: [moved.x, moved.y, moved.z, depth],
            part_meta: [1, surface_style, 0, 0],
        }
    }

    #[cfg(feature = "particles")]
    pub fn mesh_particle(model: glam::Mat4, base_color: [f32; 4]) -> Self {
        Self {
            model: model.to_cols_array_2d(),
            base_color,
            part_params: [1.0, 1.0, 0.0, 0.0],
            part_meta: [1, 0, 0, 0],
        }
    }

    #[cfg(feature = "particles")]
    pub fn with_flipbook_frame(mut self, frame: u32, grid: u32) -> Self {
        if grid > 1 {
            self.part_meta[2] = (frame % grid) | (frame / grid) << 8 | grid << 16;
        }
        self
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn base_color(&self) -> [f32; 4] {
        self.base_color
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn model_array(&self) -> [[f32; 4]; 4] {
        self.model
    }

    pub(crate) fn model(&self) -> glam::Mat4 {
        glam::Mat4::from_cols_array_2d(&self.model)
    }

    #[cfg(any(test, feature = "particles"))]
    pub fn sort_depth(&self) -> f32 {
        self.part_params[3]
    }

    fn is_neon(&self) -> bool {
        self.part_meta[2] & 0xff == 2
    }

    #[cfg(test)]
    pub(crate) fn material(&self) -> u32 {
        self.part_meta[2]
    }
}

pub struct StaticBatchGroup {
    pub geometry: std::rc::Rc<Geometry>,
    pub instances: Vec<StaticInstance>,
    pub caster_count: u32,
}

pub struct StaticCellInput {
    pub bounds: BoundingSphere,
    pub groups: Vec<StaticBatchGroup>,
}

struct UploadedGroup {
    geometry: std::rc::Rc<Geometry>,
    instances: std::ops::Range<u64>,
    instance_count: u32,
    caster_count: u32,
    needs: DrawNeeds,
}

struct StaticCell {
    bounds: BoundingSphere,
    groups: Vec<UploadedGroup>,
    #[cfg(feature = "render-shadows")]
    caster_count: u32,
    glow: bool,
}

impl WorldRenderBundle {
    pub fn figures(&self) -> crate::render::MeshFigures {
        let mut figures = crate::render::MeshFigures::default();
        for group in self.cells.iter().flat_map(|cell| &cell.groups) {
            figures += group.geometry.figures() * u64::from(group.instance_count);
        }
        figures
    }

    pub fn view_pass_groups(&self) -> Vec<crate::render::view_pass::ViewPassGroup> {
        let Some(buffer) = &self.instances else {
            return Vec::new();
        };
        self.cells
            .iter()
            .flat_map(|cell| &cell.groups)
            .map(|group| crate::render::view_pass::ViewPassGroup {
                geometry: std::rc::Rc::clone(&group.geometry),
                buffer: buffer.clone(),
                instances: group.instances.clone(),
                count: group.instance_count,
            })
            .collect()
    }
}

pub struct WorldRenderBundle {
    cells: Vec<StaticCell>,
    instances: Option<wgpu::Buffer>,
    #[cfg(feature = "render-reflections")]
    instance_data: Vec<StaticInstance>,
    mirror_like: Vec<(f32, u32, glam::Mat4)>,
    gpu: Option<GpuCullWorld>,
    has_glow: bool,
    total_indices: u64,
    generation: u64,
    id: u64,
    opaque: RefCell<[StaticOpaqueCache; 4]>,
}

#[derive(Default)]
struct StaticOpaqueCache {
    generation: u64,
    cells: Vec<usize>,
    variants: Vec<Option<VariantKey>>,
    bundle: Option<wgpu::RenderBundle>,
    after_prepass: bool,
}

impl WorldRenderBundle {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn total_indices(&self) -> u64 {
        self.total_indices
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn mirror_like(
        &self,
        reflectance: f32,
    ) -> impl Iterator<Item = (u32, glam::Mat4)> + '_ {
        self.mirror_like
            .iter()
            .filter(move |(value, ..)| *value >= reflectance)
            .map(|(_, index, model)| (*index, *model))
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn instance_groups(
        &self,
    ) -> impl Iterator<Item = (&std::rc::Rc<Geometry>, &[StaticInstance])> {
        let size = std::mem::size_of::<StaticInstance>() as u64;
        let data = &self.instance_data;
        self.cells
            .iter()
            .flat_map(|cell| &cell.groups)
            .filter(move |_| !data.is_empty())
            .map(move |group| {
                let start = (group.instances.start / size) as usize;
                let end = (group.instances.end / size) as usize;
                (&group.geometry, &data[start..end])
            })
    }

    pub fn batch_count(&self) -> usize {
        self.cells.iter().map(|cell| cell.groups.len()).sum()
    }

    #[cfg(all(test, feature = "render-shadows"))]
    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    pub(crate) fn gpu(&self) -> Option<&GpuCullWorld> {
        self.gpu.as_ref()
    }

    pub fn has_glow(&self) -> bool {
        self.has_glow
    }

    pub(crate) fn visible_cells(
        &self,
        frustum: &Frustum,
        camera: glam::Vec3,
        draw_distance: f32,
    ) -> Vec<usize> {
        self.cells
            .iter()
            .enumerate()
            .filter(|(_, cell)| {
                frustum.intersects(cell.bounds)
                    && (cell.bounds.center.distance(camera) - cell.bounds.radius).max(0.0)
                        <= draw_distance
            })
            .map(|(index, _)| index)
            .collect()
    }

    pub(crate) fn visible_instances(&self, cells: &[usize]) -> usize {
        cells
            .iter()
            .map(|&index| {
                self.cells[index]
                    .groups
                    .iter()
                    .map(|group| group.instance_count as usize)
                    .sum::<usize>()
            })
            .sum()
    }

    pub(crate) fn encode_cells<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, cells: &[usize]) {
        let Some(instances) = &self.instances else {
            return;
        };
        let mut groups = GroupEncoder::new(instances);
        for &index in cells {
            groups.encode(pass, &self.cells[index].groups, false);
        }
    }

    pub(crate) fn opaque_bundle(&self, gfx: &Gfx, cells: &[usize]) -> Option<wgpu::RenderBundle> {
        use crate::render::depth::DEPTH_FORMAT;
        use crate::render::multisample::world_sample_count;
        use crate::render::post::temporal::opaque_color_formats;
        let instances = self.instances.as_ref()?;
        let environment = gfx.active_environment.get();
        let cache_index = usize::from(gfx.secondary_view.get()) * 2 + environment;
        let frame_key = gfx.world_variants.frame_key();
        let rows = gfx.material_rows.borrow();
        let groups: Vec<_> = cells.iter().flat_map(|&i| &self.cells[i].groups).collect();
        let pipelines: Vec<_> = groups
            .iter()
            .map(|group| gfx.world_variants.for_draw(frame_key, &group.needs, &rows))
            .collect();
        let variants: Vec<_> = pipelines
            .iter()
            .map(|p| p.as_ref().map(|(key, _)| *key))
            .collect();
        let mut caches = self.opaque.borrow_mut();
        let cache = &mut caches[cache_index];
        let generation = gfx.world_bind_generation.get();
        let after_prepass = gfx.opaque_after_prepass.get();
        if cache.bundle.is_none()
            || cache.generation != generation
            || cache.cells != cells
            || cache.variants != variants
            || cache.after_prepass != after_prepass
        {
            let mut encoder =
                gfx.device
                    .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: Some("static_opaque_bundle"),
                        color_formats: opaque_color_formats(),
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: DEPTH_FORMAT,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: world_sample_count(),
                        multiview: None,
                    });
            encoder.set_bind_group(0, &gfx.camera_bgs[environment], &[]);
            encoder.set_bind_group(1, &gfx.static_model_bg, &[]);
            let mut draws = GroupEncoder::new(instances);
            let mut last = None;
            for (group, pipeline) in groups.iter().zip(&pipelines) {
                let key = pipeline.as_ref().map(|(key, _)| *key);
                if last != Some(key) {
                    encoder.set_pipeline(
                        pipeline
                            .as_ref()
                            .map_or(&gfx.pipelines.static_world, |(_, pipelines)| {
                                pipelines.static_for(after_prepass)
                            }),
                    );
                    last = Some(key);
                }
                draws.encode(&mut encoder, std::slice::from_ref(*group), false);
            }
            cache.bundle = Some(encoder.finish(&wgpu::RenderBundleDescriptor {
                label: Some("static_opaque_bundle"),
            }));
            cache.generation = generation;
            cache.after_prepass = after_prepass;
            cache.cells.clear();
            cache.cells.extend_from_slice(cells);
            cache.variants = variants;
        }
        cache.bundle.clone()
    }

    pub(crate) fn encode_glow_cells<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        cells: &[usize],
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        let mut groups = GroupEncoder::new(instances);
        for &index in cells {
            let cell = &self.cells[index];
            if cell.glow {
                groups.encode(pass, &cell.groups, false);
            }
        }
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn encode_cascade_casters<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        matrix: glam::Mat4,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        let mut groups = GroupEncoder::new(instances);
        for cell in self.cascade_cells(matrix) {
            groups.encode(pass, &cell.groups, true);
        }
    }

    #[cfg(feature = "render-shadows")]
    fn cascade_cells(&self, matrix: glam::Mat4) -> impl Iterator<Item = &StaticCell> {
        self.cells
            .iter()
            .filter(move |cell| cell.caster_count > 0 && sphere_in_cascade(matrix, cell.bounds))
    }

    #[cfg(feature = "render-shadows")]
    #[cfg(test)]
    pub fn cascade_cell_count(&self, matrix: glam::Mat4) -> usize {
        self.cascade_cells(matrix).count()
    }

    #[cfg(all(test, feature = "render-shadows"))]
    pub fn instance_bytes(&self) -> u64 {
        self.instances.as_ref().map_or(0, wgpu::Buffer::size)
    }

    #[cfg(feature = "render-shadows")]
    pub(crate) fn encode_local_shadow_casters<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        position: glam::Vec3,
        range: f32,
        frustum: Option<Frustum>,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        let mut groups = GroupEncoder::new(instances);
        for cell in &self.cells {
            if cell.caster_count == 0
                || cell.bounds.center.distance_squared(position)
                    > (range + cell.bounds.radius).powi(2)
                || frustum.is_some_and(|frustum| !frustum.intersects(cell.bounds))
            {
                continue;
            }
            groups.encode(pass, &cell.groups, true);
        }
    }

    pub(crate) fn encode_cells_in<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        frustum: &Frustum,
    ) {
        let Some(instances) = &self.instances else {
            return;
        };
        let mut groups = GroupEncoder::new(instances);
        for cell in &self.cells {
            if frustum.intersects(cell.bounds) {
                groups.encode(pass, &cell.groups, false);
            }
        }
    }
    #[cfg(feature = "render-shadows")]
    pub(crate) fn local_shadow_key(
        &self,
        position: glam::Vec3,
        range: f32,
        frustum: Option<Frustum>,
    ) -> u64 {
        let mut key = 0x51ed_270b_u64;
        for (index, cell) in self.cells.iter().enumerate() {
            if cell.caster_count == 0
                || cell.bounds.center.distance_squared(position)
                    > (range + cell.bounds.radius).powi(2)
                || frustum.is_some_and(|frustum| !frustum.intersects(cell.bounds))
            {
                continue;
            }
            key = key.wrapping_mul(0x100_0000_01b3) ^ (index as u64 + 1);
        }
        key
    }
}

pub const STATIC_CELL_SIZE: f32 = 71.68;

fn split_by_needs(
    group: StaticBatchGroup,
    rows: &MaterialRows,
) -> Vec<(StaticBatchGroup, DrawNeeds)> {
    let casters = group.caster_count as usize;
    let mut classes: Vec<(u32, DrawNeeds, Vec<StaticInstance>, u32)> = Vec::new();
    for (index, instance) in group.instances.into_iter().enumerate() {
        let needs = DrawNeeds::of_meta(instance.part_meta);
        let class = needs.off(rows);
        let caster = index < casters;
        match classes.iter_mut().find(|(known, ..)| *known == class) {
            Some((_, merged, instances, caster_count)) => {
                merged.merge(&needs);
                if caster {
                    instances.insert(*caster_count as usize, instance);
                    *caster_count += 1;
                } else {
                    instances.push(instance);
                }
            }
            None => classes.push((class, needs, vec![instance], u32::from(caster))),
        }
    }
    classes
        .into_iter()
        .map(|(_, needs, instances, caster_count)| {
            (
                StaticBatchGroup {
                    geometry: Rc::clone(&group.geometry),
                    instances,
                    caster_count,
                },
                needs,
            )
        })
        .collect()
}

impl Gfx {
    pub fn create_world_bundle(&self, mut cells: Vec<StaticCellInput>) -> WorldRenderBundle {
        for group in cells.iter_mut().flat_map(|cell| &mut cell.groups) {
            let extent = group.geometry.local_extent();
            for instance in &mut group.instances {
                *instance = instance.with_extent(extent);
            }
        }
        let gpu = self
            .gpu_cull
            .as_ref()
            .filter(|_| gpu_culling_enabled() && !world_multisampled())
            .and_then(|cull| cull.world(&self.device, &cells, &self.material_rows.borrow()));
        #[cfg(feature = "render-shadows")]
        self.local_shadows_dirty.set(true);
        self.static_world_version
            .set(self.static_world_version.get() + 1);
        let mut data: Vec<StaticInstance> = Vec::new();
        let mut has_glow = false;
        let rows = self.material_rows.borrow();
        let cells: Vec<StaticCell> = cells
            .into_iter()
            .filter(|cell| cell.groups.iter().any(|group| !group.instances.is_empty()))
            .map(|cell| {
                let glow = cell
                    .groups
                    .iter()
                    .flat_map(|group| &group.instances)
                    .any(StaticInstance::is_neon);
                has_glow |= glow;
                let groups: Vec<_> = cell
                    .groups
                    .into_iter()
                    .filter(|group| !group.instances.is_empty())
                    .flat_map(|group| split_by_needs(group, &rows))
                    .map(|(group, needs)| {
                        let size = std::mem::size_of::<StaticInstance>() as u64;
                        let start = data.len() as u64 * size;
                        data.extend_from_slice(&group.instances);
                        UploadedGroup {
                            instance_count: group.instances.len() as u32,
                            caster_count: group.caster_count.min(group.instances.len() as u32),
                            instances: start..data.len() as u64 * size,
                            geometry: group.geometry,
                            needs,
                        }
                    })
                    .collect();
                StaticCell {
                    bounds: cell.bounds,
                    #[cfg(feature = "render-shadows")]
                    caster_count: groups.iter().map(|group| group.caster_count).sum(),
                    groups,
                    glow,
                }
            })
            .collect();
        drop(rows);
        let instances = (!data.is_empty()).then(|| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("static_world_instances"),
                    contents: bytemuck::cast_slice(&data),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        let mirror_like = data
            .iter()
            .enumerate()
            .filter(|(_, instance)| {
                instance.part_params[2] >= 0.3
                    && instance.base_color[3] >= 0.5
                    && !matches!(instance.part_meta[1], 4..=6)
            })
            .map(|(index, instance)| (instance.part_params[2], index as u32, instance.model()))
            .collect();
        #[cfg(feature = "render-reflections")]
        let instance_data = if self.keeps_instances_for_ray_tracing() {
            data
        } else {
            Vec::new()
        };
        #[cfg(not(feature = "render-reflections"))]
        drop(data);
        let total_indices: u64 = cells
            .iter()
            .flat_map(|cell| &cell.groups)
            .map(|group| u64::from(group.geometry.index_count) * u64::from(group.instance_count))
            .sum();
        WorldRenderBundle {
            cells,
            instances,
            #[cfg(feature = "render-reflections")]
            instance_data,
            mirror_like,
            gpu,
            has_glow,
            total_indices,
            generation: self.world_bind_generation.get(),
            id: {
                static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            },
            opaque: Default::default(),
        }
    }

    pub fn world_bundle_is_current(&self, bundle: &WorldRenderBundle) -> bool {
        bundle.generation == self.world_bind_generation.get()
    }
}

struct GroupEncoder<'a> {
    instances: &'a wgpu::Buffer,
    instances_bound: bool,
    geometry: Option<*const Geometry>,
}

impl<'a> GroupEncoder<'a> {
    fn new(instances: &'a wgpu::Buffer) -> Self {
        Self {
            instances,
            instances_bound: false,
            geometry: None,
        }
    }

    fn encode(
        &mut self,
        encoder: &mut impl wgpu::util::RenderEncoder<'a>,
        groups: &'a [UploadedGroup],
        casters_only: bool,
    ) {
        const STRIDE: u64 = std::mem::size_of::<StaticInstance>() as u64;
        for group in groups {
            let count = if casters_only {
                group.caster_count
            } else {
                group.instance_count
            };
            if count == 0 {
                continue;
            }
            if !self.instances_bound {
                encoder.set_vertex_buffer(1, Some(self.instances.slice(..)));
                self.instances_bound = true;
            }
            let geometry = &group.geometry;
            if self.geometry != Some(std::rc::Rc::as_ptr(geometry)) {
                encoder.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
                encoder.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                self.geometry = Some(std::rc::Rc::as_ptr(geometry));
            }
            let first = (group.instances.start / STRIDE) as u32;
            for range in draw_ranges(geometry.vertex_count, count) {
                encoder.draw_indexed(
                    0..geometry.index_count,
                    0,
                    first + range.start..first + range.end,
                );
            }
        }
    }
}

pub(crate) fn draw_ranges(
    vertex_count: u32,
    instance_count: u32,
) -> impl Iterator<Item = std::ops::Range<u32>> {
    let per_draw = (FAST_CLUSTER_BATCH_MAX_VERTICES / vertex_count.max(1)).max(1);
    (0..instance_count)
        .step_by(per_draw as usize)
        .map(move |start| start..(start + per_draw).min(instance_count))
}
#[derive(Default)]
pub(crate) struct OpaqueBundleCache {
    pub(crate) meshes: Vec<(u64, Rc<Geometry>)>,
    pub(crate) bundle: Option<wgpu::RenderBundle>,
    pub(crate) variants: Vec<Option<VariantKey>>,
    pub(crate) after_prepass: bool,
}

impl OpaqueBundleCache {
    pub(crate) fn matches(&self, meshes: &[&GpuMesh]) -> bool {
        self.bundle.is_some()
            && self.meshes.len() == meshes.len()
            && self
                .meshes
                .iter()
                .zip(meshes)
                .all(|((id, geometry), mesh)| {
                    *id == mesh.id && Rc::ptr_eq(geometry, &mesh.geometry)
                })
    }
}
