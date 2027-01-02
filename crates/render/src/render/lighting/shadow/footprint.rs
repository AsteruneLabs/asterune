use super::{SHADOW_FORMAT, ShadowRect};
use crate::render::gfx::pipeline_cache;
use crate::render::layout::Shape;
use crate::render::{Gfx, bind, buffers, layout};

pub(super) struct SavedFootprint {
    pub(super) rect: ShadowRect,
    view: wgpu::TextureView,
    save: wgpu::BindGroup,
    restore: wgpu::BindGroup,
}

pub(super) struct FootprintPipelines {
    save_layout: wgpu::BindGroupLayout,
    restore_layout: wgpu::BindGroupLayout,
    save: wgpu::RenderPipeline,
    restore: wgpu::RenderPipeline,
}

check_on_demand!(|gfx| drop(FootprintPipelines::new(&gfx.device)));

impl FootprintPipelines {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let save_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow_footprint_save"),
            entries: &[
                layout::depth_texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let restore_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shadow_footprint_restore"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::uniform(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline = |label, source: &str, layout: &wgpu::BindGroupLayout, depth| {
            let shader = crate::render::builtin_shaders::module(device, label, source);
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            let colors = [Some(wgpu::ColorTargetState {
                format: wgpu::TextureFormat::R32Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })];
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
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: if depth { &[] } else { &colors },
                }),
                primitive: Default::default(),
                depth_stencil: depth.then_some(wgpu::DepthStencilState {
                    format: SHADOW_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                multiview_mask: None,
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let save = pipeline(
            "shadow_footprint_save",
            wgsl!("shadow_save"),
            &save_layout,
            false,
        );
        let restore = pipeline(
            "shadow_footprint_restore",
            wgsl!("shadow_restore"),
            &restore_layout,
            true,
        );
        Self {
            save_layout,
            restore_layout,
            save,
            restore,
        }
    }

    pub(super) fn make(&self, gfx: &Gfx, cascade: usize, rect: ShadowRect) -> SavedFootprint {
        let extent = rect.high - rect.low;
        let texture = gfx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow_footprint"),
            size: wgpu::Extent3d {
                width: extent.x,
                height: extent.y,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let offset = buffers::uniform(&gfx.device, "shadow_footprint_offset", 16);
        gfx.queue.write_buffer(
            &offset,
            0,
            bytemuck::cast_slice(&[rect.low.x, rect.low.y, 0, 0]),
        );
        let save = gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow_footprint_save"),
            layout: &self.save_layout,
            entries: &[
                bind::view(0, &gfx.sun_shadows.target_views[cascade]),
                bind::buffer(1, &offset),
            ],
        });
        let restore = gfx.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow_footprint_restore"),
            layout: &self.restore_layout,
            entries: &[bind::view(0, &view), bind::buffer(1, &offset)],
        });
        SavedFootprint {
            rect,
            view,
            save,
            restore,
        }
    }

    pub(super) fn save(&self, encoder: &mut wgpu::CommandEncoder, footprint: &SavedFootprint) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow_footprint_save"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &footprint.view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("shadow_footprint_save"),
            ..Default::default()
        });
        pass.set_pipeline(&self.save);
        pass.set_bind_group(0, &footprint.save, &[]);
        pass.draw(0..3, 0..1);
    }

    pub(super) fn restore(
        &self,
        gfx: &Gfx,
        encoder: &mut wgpu::CommandEncoder,
        cascade: usize,
        footprints: &[SavedFootprint],
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow_footprint_restore"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &gfx.sun_shadows.target_views[cascade],
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: crate::render::gpu_scopes::render("shadow_footprint_restore"),
            ..Default::default()
        });
        pass.set_pipeline(&self.restore);
        for footprint in footprints {
            let extent = footprint.rect.high - footprint.rect.low;
            pass.set_viewport(
                footprint.rect.low.x as f32,
                footprint.rect.low.y as f32,
                extent.x as f32,
                extent.y as f32,
                0.0,
                1.0,
            );
            pass.set_scissor_rect(
                footprint.rect.low.x,
                footprint.rect.low.y,
                extent.x,
                extent.y,
            );
            pass.set_bind_group(0, &footprint.restore, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
