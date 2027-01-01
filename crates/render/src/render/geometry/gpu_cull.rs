use std::cell::Cell;
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::render::geometry::bundle::{
    FAST_CLUSTER_BATCH_MAX_VERTICES, StaticCellInput, StaticInstance,
};
use crate::render::geometry::mesh::Geometry;
use crate::render::geometry::still_meshes::StillCull;
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
#[cfg(feature = "render-shadows")]
use crate::render::lighting::light_sight::LightSight;
use crate::render::materials::material_variants::MaterialRows;
use crate::render::scene::Frustum;
use crate::render::shaders::Wgsl;
use crate::render::world_variants::DrawNeeds;
use crate::render::{bind, buffers};
use crate::settings;

const GPU_CULL_SHADER: Wgsl = Wgsl::new(|| wgsl!("gpu_cull"));
const OCCLUSION_PYRAMID_SHADER: Wgsl = Wgsl::new(|| wgsl!("occlusion_pyramid"));

/// Must match `groups` in `gpu_cull.wgsl`. A group is one shape and one class of
/// shading need.
const MAX_CULL_GROUPS: usize = 128;
const OCCLUSION_LEVELS: u32 = 12;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CullFrameUniform {
    view_proj: [[f32; 4]; 4],
    planes: [[f32; 4]; 6],
    eye: [f32; 4],
    viewport: [f32; 4],
    pyramid: [u32; 4],
    counts: [u32; 4],
    groups: [[u32; 4]; MAX_CULL_GROUPS],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct CullDrawEntry {
    group: u32,
    offset: u32,
    index_count: u32,
    limit: u32,
}

struct CullDraw {
    geometry: Rc<Geometry>,
    first: u32,
}

pub(crate) struct GpuCullWorld {
    instance_count: u32,
    groups: Vec<[u32; 4]>,
    needs: Vec<DrawNeeds>,
    draws: Vec<CullDraw>,
    output: wgpu::Buffer,
    counters: wgpu::Buffer,
    indirect: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    primed: Cell<bool>,
    multi_draw: bool,
}

pub(crate) struct GpuCull {
    world_layout: wgpu::BindGroupLayout,
    pyramid_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    early: wgpu::ComputePipeline,
    late: wgpu::ComputePipeline,
    finalize: wgpu::ComputePipeline,
    copy_layout: wgpu::BindGroupLayout,
    copy4_layout: wgpu::BindGroupLayout,
    reduce_layout: wgpu::BindGroupLayout,
    copy_pipeline: wgpu::ComputePipeline,
    copy4_pipeline: wgpu::ComputePipeline,
    reduce_pipeline: wgpu::ComputePipeline,
    pyramid: Option<OcclusionPyramid>,
    multi_draw: bool,
    pub(crate) still: StillCull,
    #[cfg(feature = "render-shadows")]
    pub(crate) sight: LightSight,
}

struct OcclusionPyramid {
    size: [u32; 2],
    #[cfg(test)]
    texture: wgpu::Texture,
    copy: wgpu::BindGroup,
    copy_fused: bool,
    reduce: Vec<(wgpu::BindGroup, [u32; 2])>,
    bind_group: wgpu::BindGroup,
}

impl GpuCull {
    pub(crate) fn supported(adapter: &wgpu::Adapter) -> bool {
        let flags = adapter.get_downlevel_capabilities().flags;
        flags.contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION)
            && flags.contains(wgpu::DownlevelFlags::COMPUTE_SHADERS)
    }

    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;

        let world_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu_cull_world_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage(1, compute),
                layout::storage(2, compute),
                layout::storage_mut(3, compute),
                layout::storage_mut(4, compute),
                layout::storage_mut(5, compute),
                layout::storage(6, compute),
                layout::storage_mut(7, compute),
            ],
        });
        let float_texture = |binding| layout::texture(binding, compute).unfilterable();
        let pyramid_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gpu_cull_pyramid_bgl"),
            entries: &[float_texture(8)],
        });
        let uniform = buffers::uniform(
            device,
            "gpu_cull_frame",
            std::mem::size_of::<CullFrameUniform>() as u64,
        );
        let shader = crate::render::builtin_shaders::module(device, "gpu_cull", GPU_CULL_SHADER);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gpu_cull"),
            bind_group_layouts: &[Some(&world_layout), Some(&pyramid_layout)],
            immediate_size: 0,
        });
        let pipeline = |module: &wgpu::ShaderModule, layout: &wgpu::PipelineLayout, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let early = pipeline(&shader, &layout, "cull_early");
        let late = pipeline(&shader, &layout, "cull_late");
        let finalize = pipeline(&shader, &layout, "finalize");

        let copy_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("occlusion_pyramid_copy_bgl"),
            entries: &[
                layout::depth_texture(0, compute),
                layout::storage_texture(
                    1,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::TextureFormat::R32Float,
                ),
            ],
        });
        let copy4_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("occlusion_pyramid_copy4_bgl"),
            entries: &[
                layout::depth_texture(0, compute),
                layout::storage_texture(1, compute, wgpu::TextureFormat::R32Float),
                layout::storage_texture(4, compute, wgpu::TextureFormat::R32Float),
                layout::storage_texture(5, compute, wgpu::TextureFormat::R32Float),
                layout::storage_texture(6, compute, wgpu::TextureFormat::R32Float),
            ],
        });
        let reduce_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("occlusion_pyramid_reduce_bgl"),
            entries: &[
                float_texture(2),
                layout::storage_texture(
                    3,
                    wgpu::ShaderStages::COMPUTE,
                    wgpu::TextureFormat::R32Float,
                ),
            ],
        });
        let pyramid_shader = crate::render::builtin_shaders::module(
            device,
            "occlusion_pyramid",
            OCCLUSION_PYRAMID_SHADER,
        );
        let copy_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("occlusion_pyramid_copy"),
            bind_group_layouts: &[Some(&copy_layout)],
            immediate_size: 0,
        });
        let copy4_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("occlusion_pyramid_copy4"),
                bind_group_layouts: &[Some(&copy4_layout)],
                immediate_size: 0,
            });
        let reduce_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("occlusion_pyramid_reduce"),
                bind_group_layouts: &[Some(&reduce_layout)],
                immediate_size: 0,
            });
        let copy_pipeline = pipeline(&pyramid_shader, &copy_pipeline_layout, "copy_depth");
        let copy4_pipeline = pipeline(&pyramid_shader, &copy4_pipeline_layout, "copy_depth_4");
        let reduce_pipeline = pipeline(&pyramid_shader, &reduce_pipeline_layout, "reduce");
        Self {
            still: StillCull::new(device, &pyramid_layout),
            #[cfg(feature = "render-shadows")]
            sight: LightSight::new(device, &pyramid_layout),
            world_layout,
            pyramid_layout,
            uniform,
            early,
            late,
            finalize,
            copy_layout,
            copy4_layout,
            reduce_layout,
            copy_pipeline,
            copy4_pipeline,
            reduce_pipeline,
            pyramid: None,
            multi_draw: device
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE),
        }
    }

    pub fn resize(&mut self) {
        self.pyramid = None;
    }

    pub(crate) fn pyramid_shape(size: [u32; 2]) -> [u32; 4] {
        let [width, height] = [size[0].max(1), size[1].max(1)];
        let levels = OCCLUSION_LEVELS.min(width.max(height).ilog2() + 1);
        [width, height, levels, 0]
    }

    pub(crate) fn pyramid_binding(&self) -> Option<&wgpu::BindGroup> {
        self.pyramid.as_ref().map(|pyramid| &pyramid.bind_group)
    }

    fn ensure_pyramid(&mut self, device: &wgpu::Device, depth: &wgpu::TextureView, size: [u32; 2]) {
        if self
            .pyramid
            .as_ref()
            .is_some_and(|pyramid| pyramid.size == size)
        {
            return;
        }
        let [width, height] = [size[0].max(1), size[1].max(1)];
        let [_, _, levels, _] = Self::pyramid_shape(size);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("occlusion_pyramid"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | if cfg!(test) {
                    wgpu::TextureUsages::COPY_SRC
                } else {
                    wgpu::TextureUsages::empty()
                },
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let level = |mip| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let copy_fused = levels >= 4 && width.is_multiple_of(8) && height.is_multiple_of(8);
        let copy = if copy_fused {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("occlusion_pyramid_copy4"),
                layout: &self.copy4_layout,
                entries: &[
                    bind::view(0, depth),
                    bind::view(1, &level(0)),
                    bind::view(4, &level(1)),
                    bind::view(5, &level(2)),
                    bind::view(6, &level(3)),
                ],
            })
        } else {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("occlusion_pyramid_copy"),
                layout: &self.copy_layout,
                entries: &[bind::view(0, depth), bind::view(1, &level(0))],
            })
        };
        let start_mip = if copy_fused { 4 } else { 1 };
        let reduce = (start_mip..levels)
            .map(|mip| {
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("occlusion_pyramid_reduce"),
                    layout: &self.reduce_layout,
                    entries: &[bind::view(2, &level(mip - 1)), bind::view(3, &level(mip))],
                });
                (bind_group, [(width >> mip).max(1), (height >> mip).max(1)])
            })
            .collect();
        let whole = texture.create_view(&Default::default());
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("occlusion_pyramid"),
            layout: &self.pyramid_layout,
            entries: &[bind::view(8, &whole)],
        });
        self.pyramid = Some(OcclusionPyramid {
            size,
            #[cfg(test)]
            texture,
            copy,
            copy_fused,
            reduce,
            bind_group,
        });
    }

    pub(crate) fn world(
        &self,
        device: &wgpu::Device,
        cells: &[StaticCellInput],
        rows: &MaterialRows,
    ) -> Option<GpuCullWorld> {
        let mut shapes: Vec<(Rc<Geometry>, u32, DrawNeeds, Vec<StaticInstance>)> = Vec::new();
        for cell in cells {
            for group in &cell.groups {
                for instance in &group.instances {
                    let needs = DrawNeeds::of_meta(instance.part_meta);
                    let class = needs.off(rows);
                    match shapes.iter_mut().find(|(geometry, known, ..)| {
                        *known == class && Rc::ptr_eq(geometry, &group.geometry)
                    }) {
                        Some((_, _, merged, instances)) => {
                            merged.merge(&needs);
                            instances.push(*instance);
                        }
                        None => {
                            shapes.push((Rc::clone(&group.geometry), class, needs, vec![*instance]))
                        }
                    }
                }
            }
        }
        shapes.sort_by_key(|(_, class, ..)| *class);
        if shapes.is_empty() || shapes.len() > MAX_CULL_GROUPS {
            return None;
        }
        let mut source: Vec<StaticInstance> = Vec::new();
        let mut bounds: Vec<[f32; 4]> = Vec::new();
        let mut groups = Vec::new();
        let mut draws = Vec::new();
        let mut entries = Vec::new();
        for (index, (geometry, _, _, instances)) in shapes.iter().enumerate() {
            let base = source.len() as u32;
            let count = instances.len() as u32;
            let (center, radius) = geometry.local_sphere();
            for instance in instances {
                let model = instance.model();
                let scale = model
                    .x_axis
                    .truncate()
                    .length()
                    .max(model.y_axis.truncate().length())
                    .max(model.z_axis.truncate().length());
                bounds.push(
                    model
                        .transform_point3(center)
                        .extend(radius * scale)
                        .to_array(),
                );
            }
            source.extend_from_slice(instances);
            let per_draw = (FAST_CLUSTER_BATCH_MAX_VERTICES / geometry.vertex_count.max(1)).max(1);
            let first_draw = draws.len() as u32;
            let mut offset = 0;
            while offset < count {
                entries.push(CullDrawEntry {
                    group: index as u32,
                    offset,
                    index_count: geometry.index_count,
                    limit: per_draw,
                });
                draws.push(CullDraw {
                    geometry: Rc::clone(geometry),
                    first: base + offset,
                });
                offset += per_draw;
            }
            groups.push([base, count, first_draw, draws.len() as u32 - first_draw]);
        }
        let instance_count = source.len() as u32;
        let buffer = |label, contents: &[u8], usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let source_buffer = buffer("gpu_cull_source", bytemuck::cast_slice(&source), storage);
        let bounds_buffer = buffer("gpu_cull_bounds", bytemuck::cast_slice(&bounds), storage);
        let visible = buffer(
            "gpu_cull_visible",
            bytemuck::cast_slice(&vec![0_u32; source.len()]),
            storage,
        );
        let draw_buffer = buffer("gpu_cull_draws", bytemuck::cast_slice(&entries), storage);
        let output = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_cull_output"),
            size: 2 * u64::from(instance_count) * std::mem::size_of::<StaticInstance>() as u64,
            usage: storage | wgpu::BufferUsages::VERTEX,
            mapped_at_creation: false,
        });
        let counters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_cull_counters"),
            size: (2 * groups.len() * 4) as u64,
            usage: storage | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu_cull_indirect"),
            size: (2 * draws.len() * 20) as u64,
            usage: storage | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gpu_cull_world"),
            layout: &self.world_layout,
            entries: &[
                bind::buffer(0, &self.uniform),
                bind::buffer(1, &source_buffer),
                bind::buffer(2, &bounds_buffer),
                bind::buffer(3, &visible),
                bind::buffer(4, &output),
                bind::buffer(5, &counters),
                bind::buffer(6, &draw_buffer),
                bind::buffer(7, &indirect),
            ],
        });
        Some(GpuCullWorld {
            instance_count,
            groups,
            needs: shapes.into_iter().map(|(_, _, needs, _)| needs).collect(),
            draws,
            output,
            counters,
            indirect,
            bind_group,
            primed: Cell::new(false),
            multi_draw: self.multi_draw,
        })
    }

    pub(crate) fn cull_early(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        world: &GpuCullWorld,
        view_proj: glam::Mat4,
        eye: glam::Vec3,
        draw_distance: f32,
        viewport: [f32; 4],
        target: [u32; 2],
    ) {
        let mut groups = [[0_u32; 4]; MAX_CULL_GROUPS];
        for (slot, group) in groups.iter_mut().zip(&world.groups) {
            *slot = *group;
        }
        let frustum = Frustum::from_view_projection(view_proj);
        let uniform = CullFrameUniform {
            view_proj: view_proj.to_cols_array_2d(),
            planes: frustum.planes().map(|plane| plane.to_array()),
            eye: eye.extend(draw_distance.min(1.0e9)).to_array(),
            viewport,
            pyramid: [target[0].max(1), target[1].max(1), 1, 0],
            counts: [
                world.instance_count,
                world.groups.len() as u32,
                world.draws.len() as u32,
                u32::from(world.multi_draw),
            ],
            groups,
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniform));
        encoder.clear_buffer(&world.counters, 0, None);
        let Some(pyramid) = &self.pyramid else {
            return self.finalize_empty(encoder, world);
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu_cull_early"),
            timestamp_writes: crate::render::gpu_scopes::compute("gpu_cull_early"),
        });
        pass.set_bind_group(0, &world.bind_group, &[]);
        pass.set_bind_group(1, &pyramid.bind_group, &[]);
        pass.set_pipeline(&self.early);
        dispatch_instances(&mut pass, world.instance_count);
        pass.set_pipeline(&self.finalize);
        pass.dispatch_workgroups((world.draws.len() as u32).div_ceil(64), 1, 1);
    }

    fn finalize_empty(&self, encoder: &mut wgpu::CommandEncoder, world: &GpuCullWorld) {
        encoder.clear_buffer(&world.indirect, 0, Some((world.draws.len() * 20) as u64));
    }

    pub(crate) fn build_pyramid(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        size: [u32; 2],
    ) {
        self.ensure_pyramid(device, depth, size);
        let pyramid = self.pyramid.as_ref().expect("made above");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("occlusion_pyramid"),
            timestamp_writes: crate::render::gpu_scopes::compute("occlusion_pyramid"),
        });
        if pyramid.copy_fused {
            pass.set_pipeline(&self.copy4_pipeline);
            pass.set_bind_group(0, &pyramid.copy, &[]);
            pass.dispatch_workgroups(size[0].div_ceil(16), size[1].div_ceil(16), 1);
        } else {
            pass.set_pipeline(&self.copy_pipeline);
            pass.set_bind_group(0, &pyramid.copy, &[]);
            pass.dispatch_workgroups(size[0].div_ceil(8), size[1].div_ceil(8), 1);
        }
        if !pyramid.reduce.is_empty() {
            pass.set_pipeline(&self.reduce_pipeline);
            for (bind_group, [width, height]) in &pyramid.reduce {
                pass.set_bind_group(0, bind_group, &[]);
                pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
            }
        }
    }

    pub(crate) fn cull_late(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        world: &GpuCullWorld,
    ) {
        let Some(pyramid) = &self.pyramid else {
            return;
        };
        let [width, height, levels, _] = Self::pyramid_shape(pyramid.size);
        queue.write_buffer(
            &self.uniform,
            std::mem::offset_of!(CullFrameUniform, pyramid) as u64,
            bytemuck::cast_slice(&[width, height, levels, 1]),
        );
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu_cull_late"),
            timestamp_writes: crate::render::gpu_scopes::compute("gpu_cull_late"),
        });
        pass.set_bind_group(0, &world.bind_group, &[]);
        pass.set_bind_group(1, &pyramid.bind_group, &[]);
        pass.set_pipeline(&self.late);
        dispatch_instances(&mut pass, world.instance_count);
        pass.set_pipeline(&self.finalize);
        pass.dispatch_workgroups((world.draws.len() as u32).div_ceil(64), 2, 1);
        world.primed.set(true);
    }
}

fn dispatch_instances(pass: &mut wgpu::ComputePass<'_>, count: u32) {
    let groups = count.div_ceil(64).max(1);
    pass.dispatch_workgroups(groups.min(65_535), groups.div_ceil(65_535), 1);
}

impl GpuCullWorld {
    pub(crate) fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, phase: u32) {
        self.draw_groups(pass, phase, |_| None);
    }

    pub(crate) fn needs(&self) -> &[DrawNeeds] {
        &self.needs
    }

    pub(crate) fn draw_groups<'a, 'p>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        phase: u32,
        pipeline_for: impl Fn(usize) -> Option<&'p wgpu::RenderPipeline>,
    ) {
        let mut current: Option<&wgpu::RenderPipeline> = None;
        let stride = std::mem::size_of::<StaticInstance>() as u64;
        let region = u64::from(phase) * u64::from(self.instance_count);
        for (group, [_, _, first_draw, draw_count]) in self.groups.iter().enumerate() {
            if let Some(pipeline) = pipeline_for(group)
                && current.is_none_or(|current| current != pipeline)
            {
                pass.set_pipeline(pipeline);
                current = Some(pipeline);
            }
            if self.multi_draw {
                let geometry = &self.draws[*first_draw as usize].geometry;
                pass.set_vertex_buffer(0, Some(geometry.vbuf.slice(..)));
                pass.set_vertex_buffer(1, Some(self.output.slice(..)));
                pass.set_index_buffer(geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                let args =
                    (u64::from(phase) * self.draws.len() as u64 + u64::from(*first_draw)) * 20;
                pass.multi_draw_indexed_indirect(&self.indirect, args, *draw_count);
                continue;
            }
            for index in *first_draw..*first_draw + *draw_count {
                let draw = &self.draws[index as usize];
                let first = (region + u64::from(draw.first)) * stride;
                pass.set_vertex_buffer(0, Some(draw.geometry.vbuf.slice(..)));
                pass.set_vertex_buffer(1, Some(self.output.slice(first..)));
                pass.set_index_buffer(draw.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                let args = (u64::from(phase) * self.draws.len() as u64 + u64::from(index)) * 20;
                pass.draw_indexed_indirect(&self.indirect, args);
            }
        }
    }
}

pub(crate) fn gpu_culling_enabled() -> bool {
    static OVERRIDE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    OVERRIDE
        .get_or_init(|| {
            asterune_env::GPU_CULLING
                .string()
                .map(|value| value.trim() != "0")
        })
        .unwrap_or_else(|| settings::current().profile().gpu_culling)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cull_uniform_sizes_match_shader() {
        assert_eq!(
            std::mem::size_of::<CullFrameUniform>(),
            64 + 96 + 16 * 4 + 16 * MAX_CULL_GROUPS
        );
        assert_eq!(std::mem::size_of::<CullDrawEntry>(), 16);
        assert_eq!(std::mem::size_of::<StaticInstance>(), 112);
    }

    #[test]
    fn fused_occlusion_pyramid_matches_min_reduction() {
        let Ok(gfx) = crate::render::gfx::Gfx::new_offscreen(32, 32) else {
            return;
        };
        let (width, height) = (32_u32, 24_u32);
        let expected_at = |x: u32, y: u32| 0.125 + ((x * 7 + y * 13) % 64) as f32 / 128.0;
        let depth_tex = gfx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test_depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth_tex.create_view(&Default::default());
        let seed_shader = gfx.device.create_shader_module(
            crate::render::builtin_shaders::for_browsers(wgpu::ShaderModuleDescriptor {
                label: Some("seed_depth"),
                source: wgpu::ShaderSource::Wgsl(
                    "@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
                        let uv = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
                        return vec4<f32>(uv * 2.0 - 1.0, 0.5, 1.0);
                    }
                    @fragment fn fs(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
                        let p = vec2<u32>(pos.xy);
                        return 0.125 + f32((p.x * 7u + p.y * 13u) % 64u) / 128.0;
                    }"
                    .into(),
                ),
            }),
        );
        let seed_pipeline = gfx
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("seed_depth"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &seed_shader,
                    entry_point: Some("vs"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &seed_shader,
                    entry_point: Some("fs"),
                    targets: &[],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: wgpu::TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        let mut cull = GpuCull::new(&gfx.device);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("seed_depth"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&seed_pipeline);
            pass.draw(0..3, 0..1);
        }
        cull.build_pyramid(&gfx.device, &mut encoder, &depth_view, [width, height]);
        let pyramid = cull.pyramid.as_ref().expect("pyramid built");
        assert!(pyramid.copy_fused);
        for mip in 0..4_u32 {
            let mw = width >> mip;
            let mh = height >> mip;
            let block = 1_u32 << mip;
            let row_bytes = (mw * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let readback = buffers::readback(&gfx.device, "pyr_rb", u64::from(row_bytes * mh));
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &pyramid.texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row_bytes),
                        rows_per_image: Some(mh),
                    },
                },
                wgpu::Extent3d {
                    width: mw,
                    height: mh,
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit([encoder.finish()]);
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            gfx.device
                .poll(wgpu::PollType::wait_indefinitely())
                .unwrap();
            let mapped = readback.slice(..).get_mapped_range().unwrap();
            for y in 0..mh {
                let start = (y * row_bytes) as usize;
                let row: &[f32] = bytemuck::cast_slice(&mapped[start..start + (mw * 4) as usize]);
                for (x, &v) in row.iter().enumerate() {
                    let mut expected = f32::INFINITY;
                    for dy in 0..block {
                        for dx in 0..block {
                            expected =
                                expected.min(expected_at(x as u32 * block + dx, y * block + dy));
                        }
                    }
                    assert!(
                        (v - expected).abs() < 1e-6,
                        "mip {mip} ({x},{y}): got {v}, expected {expected}"
                    );
                }
            }
            drop(mapped);
            encoder = gfx.device.create_command_encoder(&Default::default());
        }
        assert_eq!(gfx.gpu_error_count(), 0);
    }
}
