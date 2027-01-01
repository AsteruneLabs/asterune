use bytemuck::{Pod, Zeroable};

use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::frame::passes::FrameContext;
use crate::render::frame::targets::FrameTargets;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::pipelines::opaque_color_targets;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{bind, buffers};

fn shader_source() -> String {
    let source = wgsl!("post/msaa_resolve");
    if cfg!(feature = "render-reflections") {
        source.replace("//REFLECTIONS ", "")
    } else {
        source.to_owned()
    }
}

/// Must stay byte-identical to `ResolveUniforms` in `post/msaa_resolve.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct ResolveUniforms {
    exposure: [f32; 4],
}

pub(crate) struct MsaaResolve {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl MsaaResolve {
    pub(crate) fn new(
        device: &wgpu::Device,
        targets: &FrameTargets,
        adapted: [&wgpu::TextureView; 2],
    ) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let multisampled = |binding| {
            layout::texture(binding, fragment)
                .unfilterable()
                .multisampled(true)
        };
        let mut entries = vec![
            layout::uniform(0, fragment),
            multisampled(1),
            layout::depth_texture(2, fragment).multisampled(true),
            layout::texture(3, fragment).uint().multisampled(true),
            multisampled(4),
            layout::texture(5, fragment).unfilterable(),
            layout::texture(6, fragment).unfilterable(),
        ];
        if cfg!(feature = "render-reflections") {
            entries.push(multisampled(7));
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("msaa_resolve_bgl"),
            entries: &entries,
        });
        let shader =
            crate::render::builtin_shaders::module(device, "msaa_resolve", shader_source());
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("msaa_resolve"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let targets_written: Vec<_> = opaque_color_targets(HDR_FORMAT)
            .into_iter()
            .map(|target| {
                target.map(|target| wgpu::ColorTargetState {
                    blend: None,
                    ..target
                })
            })
            .collect();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("msaa_resolve"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_resolve"),
                compilation_options: Default::default(),
                targets: &targets_written,
            }),
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let uniform = buffers::uniform(
            device,
            "msaa_resolve",
            std::mem::size_of::<ResolveUniforms>() as u64,
        );
        let bind_group = Self::bind_group(device, &layout, &uniform, targets, adapted);
        Self {
            pipeline,
            layout,
            uniform,
            bind_group,
        }
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        targets: &FrameTargets,
        adapted: [&wgpu::TextureView; 2],
    ) -> wgpu::BindGroup {
        let world = targets
            .world
            .as_ref()
            .expect("a resolved world has its multisampled targets");
        #[cfg_attr(not(feature = "render-reflections"), allow(unused_mut))]
        let mut entries = vec![
            bind::buffer(0, uniform),
            bind::view(1, &targets.msaa_view),
            bind::view(2, &targets.world_depth_view),
            bind::view(3, &world.surface),
            bind::view(4, &world.motion),
            bind::view(5, adapted[0]),
            bind::view(6, adapted[1]),
        ];
        #[cfg(feature = "render-reflections")]
        entries.push(bind::view(7, &world.reflection));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("msaa_resolve_bg"),
            layout,
            entries: &entries,
        })
    }

    pub(crate) fn resize(
        &mut self,
        device: &wgpu::Device,
        targets: &FrameTargets,
        adapted: [&wgpu::TextureView; 2],
    ) {
        self.bind_group = Self::bind_group(device, &self.layout, &self.uniform, targets, adapted);
    }
}

impl Gfx {
    pub(crate) fn resolve_world(&self, frame: &mut FrameContext<'_>) {
        let Some(resolve) = &self.msaa_resolve else {
            return;
        };
        let automatic = self.auto_exposure_settings.get().0 && self.auto_exposure.is_primed();
        self.queue.write_buffer(
            &resolve.uniform,
            0,
            bytemuck::bytes_of(&ResolveUniforms {
                exposure: [
                    self.exposure.get(),
                    if automatic { 1.0 } else { 0.0 },
                    self.auto_exposure.adapted_index() as f32,
                    0.0,
                ],
            }),
        );
        let attachments = self.opaque_attachments(
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            wgpu::StoreOp::Store,
            false,
        );
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("msaa_resolve"),
                color_attachments: &attachments,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(DEPTH_CLEAR),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("msaa_resolve"),
                ..Default::default()
            });
        pass.set_pipeline(&resolve.pipeline);
        pass.set_bind_group(0, &resolve.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_shader_validates() {
        let source = shader_source();
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap_or_else(|error| panic!("{error:?}"));
    }
}
