use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::multisample::{scene_multisampled, scene_sampled_shader};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{bind, buffers};

pub(crate) struct DepthOfField {
    prefilter_pipeline: wgpu::RenderPipeline,
    gather_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    targets: Option<Targets>,
}

struct Targets {
    prefiltered: wgpu::TextureView,
    gathered: wgpu::TextureView,
    resolved: wgpu::TextureView,
    prefilter_bind_group: wgpu::BindGroup,
    gather_bind_group: wgpu::BindGroup,
    composite_bind_group: wgpu::BindGroup,
    half_size: [f32; 2],
    source: wgpu::TextureView,
    translucent: wgpu::TextureView,
    _textures: Vec<wgpu::Texture>,
}

const MAX_BLUR_RADIUS: f32 = 11.0;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DofUniform {
    inv_view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    focus: [f32; 4],
    params: [f32; 4],
    world: [f32; 4],
    translucent: [f32; 4],
}

pub(crate) use super::place_post::DepthOfFieldSettings;

impl DepthOfField {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("dof_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
                layout::depth_texture(3, wgpu::ShaderStages::FRAGMENT)
                    .multisampled(scene_multisampled()),
                layout::texture(4, wgpu::ShaderStages::FRAGMENT),
                layout::texture(5, wgpu::ShaderStages::FRAGMENT).unfilterable(),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("dof_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            ..Default::default()
        });
        let uniform = buffers::uniform(
            device,
            "dof_uniform",
            std::mem::size_of::<DofUniform>() as u64,
        );
        let shader = crate::render::builtin_shaders::module(
            device,
            "dof_shader",
            scene_sampled_shader(wgsl!("post/depth_of_field")),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("dof_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, label: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: HDR_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        Self {
            prefilter_pipeline: pipeline("fs_prefilter", "dof_prefilter_pipeline"),
            gather_pipeline: pipeline("fs_gather", "dof_gather_pipeline"),
            composite_pipeline: pipeline("fs_composite", "dof_composite_pipeline"),
            layout,
            sampler,
            uniform,
            targets: None,
        }
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        depth_view: &wgpu::TextureView,
        translucent_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> bool {
        let half = [(width / 2).max(1), (height / 2).max(1)];
        if self.targets.as_ref().is_some_and(|targets| {
            targets.half_size == [half[0] as f32, half[1] as f32]
                && &targets.source == scene_view
                && &targets.translucent == translucent_view
        }) {
            return false;
        }
        let make = |label: &str, size: [u32; 2]| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let prefiltered = make("dof_prefiltered", half);
        let gathered = make("dof_gathered", half);
        let resolved = make("dof_resolved", [width, height]);
        let views = [
            prefiltered.create_view(&Default::default()),
            gathered.create_view(&Default::default()),
            resolved.create_view(&Default::default()),
        ];
        let bind_group = |source: &wgpu::TextureView, sharp: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("dof_bg"),
                layout: &self.layout,
                entries: &[
                    bind::view(0, source),
                    bind::sampler(1, &self.sampler),
                    bind::buffer(2, &self.uniform),
                    bind::view(3, depth_view),
                    bind::view(4, sharp),
                    bind::view(5, translucent_view),
                ],
            })
        };
        self.targets = Some(Targets {
            prefilter_bind_group: bind_group(scene_view, scene_view),
            gather_bind_group: bind_group(&views[0], scene_view),
            composite_bind_group: bind_group(&views[1], scene_view),
            prefiltered: views[0].clone(),
            gathered: views[1].clone(),
            resolved: views[2].clone(),
            half_size: [half[0] as f32, half[1] as f32],
            source: scene_view.clone(),
            translucent: translucent_view.clone(),
            _textures: vec![prefiltered, gathered, resolved],
        });
        true
    }

    pub(crate) fn resolved_view(&self) -> Option<&wgpu::TextureView> {
        self.targets.as_ref().map(|targets| &targets.resolved)
    }

    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        inv_view_proj: glam::Mat4,
        camera_pos: glam::Vec3,
        settings: DepthOfFieldSettings,
        bokeh_step: f32,
        world: [f32; 4],
        translucent: bool,
    ) {
        let Some(targets) = &self.targets else {
            return;
        };
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&DofUniform {
                inv_view_proj: inv_view_proj.to_cols_array_2d(),
                camera_pos: camera_pos.extend(1.0).to_array(),
                focus: [
                    settings.focus_distance.max(0.0),
                    settings.in_focus_radius.max(0.01),
                    settings.near_intensity.clamp(0.0, 1.0),
                    settings.far_intensity.clamp(0.0, 1.0),
                ],
                params: [
                    MAX_BLUR_RADIUS,
                    bokeh_step,
                    targets.half_size[0],
                    targets.half_size[1],
                ],
                world,
                translucent: [if translucent { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            }),
        );
        let mut pass = |pipeline: &wgpu::RenderPipeline,
                        bind_group: &wgpu::BindGroup,
                        view: &wgpu::TextureView,
                        label: &'static str| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render(label),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        };
        pass(
            &self.prefilter_pipeline,
            &targets.prefilter_bind_group,
            &targets.prefiltered,
            "dof_prefilter_pass",
        );
        pass(
            &self.gather_pipeline,
            &targets.gather_bind_group,
            &targets.gathered,
            "dof_gather_pass",
        );
        pass(
            &self.composite_pipeline,
            &targets.composite_bind_group,
            &targets.resolved,
            "dof_composite_pass",
        );
    }
}
