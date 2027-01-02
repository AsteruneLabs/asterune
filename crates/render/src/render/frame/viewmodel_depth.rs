use std::cell::{OnceCell, RefCell};

use crate::render::depth::DEPTH_FORMAT;
use crate::render::frame::passes::FrameContext;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::{bind, multisample};

const SHADER: &str = r"
@group(0) @binding(0) var viewmodel_depth: texture_depth_multisampled_2d;

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(
    @builtin(position) position: vec4<f32>,
    @builtin(sample_index) index: u32,
) -> @builtin(frag_depth) f32 {
    let depth = textureLoad(viewmodel_depth, vec2<i32>(position.xy), index);
    if depth <= 0.0 {
        discard;
    }
    return depth;
}
";

#[derive(Default)]
pub(crate) struct ViewmodelDepth {
    pipeline: OnceCell<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    bind_group: RefCell<Option<(wgpu::TextureView, wgpu::BindGroup)>>,
}

check_on_demand!(|gfx| drop(pipeline(&gfx.device)));

fn pipeline(device: &wgpu::Device) -> (wgpu::RenderPipeline, wgpu::BindGroupLayout) {
    let bindings = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("viewmodel_depth_bgl"),
        entries: &[layout::depth_texture(0, wgpu::ShaderStages::FRAGMENT)
            .multisampled(multisample::scene_multisampled())],
    });
    let shader = crate::render::builtin_shaders::module(
        device,
        "viewmodel_depth",
        multisample::scene_sampled_shader(SHADER),
    );
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("viewmodel_depth"),
        bind_group_layouts: &[Some(&bindings)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("viewmodel_depth"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[],
        }),
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: multisample::sample_count(),
            ..Default::default()
        },
        multiview_mask: None,
        cache: pipeline_cache::current().as_ref(),
    });
    (pipeline, bindings)
}

impl Gfx {
    pub(super) fn compose_viewmodel_depth(&self, frame: &mut FrameContext<'_>) {
        let (pipeline, bindings) = self
            .viewmodel_depth
            .pipeline
            .get_or_init(|| pipeline(&self.device));
        let view = &self.targets.viewmodel_depth_view;
        let mut cached = self.viewmodel_depth.bind_group.borrow_mut();
        if cached.as_ref().is_none_or(|(made_for, _)| made_for != view) {
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("viewmodel_depth_bg"),
                layout: bindings,
                entries: &[bind::view(0, view)],
            });
            *cached = Some((view.clone(), bind_group));
        }
        let Some((_, bind_group)) = cached.as_ref() else {
            return;
        };
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("viewmodel_depth_pass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(self.scene_depth_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("viewmodel_depth_pass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
