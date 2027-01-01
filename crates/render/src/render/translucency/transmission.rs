use crate::render::gfx::pipeline_cache;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{bind, layout};
const TRANSMISSION_LEVELS: u32 = 7;

pub(crate) struct Transmission {
    texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    levels: Vec<wgpu::TextureView>,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bind_groups: Vec<wgpu::BindGroup>,
    size: [u32; 2],
    made: bool,
}

impl Transmission {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let shader = crate::render::builtin_shaders::module(
            device,
            "transmission_downsample",
            wgsl!("transmission_downsample"),
        );
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("transmission_downsample"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("transmission_downsample"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("transmission_downsample"),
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
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("transmission"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let (texture, view, levels, bind_groups) = Self::targets(device, &layout, &sampler, 1, 1);
        Self {
            texture,
            view,
            levels,
            pipeline,
            layout,
            sampler,
            bind_groups,
            size: [width, height],
            made: false,
        }
    }

    fn targets(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        width: u32,
        height: u32,
    ) -> (
        wgpu::Texture,
        wgpu::TextureView,
        Vec<wgpu::TextureView>,
        Vec<wgpu::BindGroup>,
    ) {
        let width = width.max(1);
        let height = height.max(1);
        let levels = TRANSMISSION_LEVELS.min(width.max(height).ilog2() + 1);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transmission_source"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let level_views: Vec<_> = (0..levels)
            .map(|level| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("transmission_level"),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let bind_groups = level_views
            .iter()
            .take(level_views.len().saturating_sub(1))
            .map(|source| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("transmission_downsample"),
                    layout,
                    entries: &[bind::view(0, source), bind::sampler(1, sampler)],
                })
            })
            .collect();
        (texture, view, level_views, bind_groups)
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.size = [width, height];
        if self.made {
            self.make(device);
        }
    }

    pub(crate) fn want(&mut self, device: &wgpu::Device) -> bool {
        if self.made {
            return false;
        }
        self.made = true;
        self.make(device);
        true
    }

    fn make(&mut self, device: &wgpu::Device) {
        let [width, height] = self.size;
        (self.texture, self.view, self.levels, self.bind_groups) =
            Self::targets(device, &self.layout, &self.sampler, width, height);
    }

    pub(crate) fn base_level(&self) -> &wgpu::TextureView {
        &self.levels[0]
    }

    pub(crate) fn copy_from(&self, encoder: &mut wgpu::CommandEncoder, frame: &wgpu::Texture) {
        encoder.copy_texture_to_texture(
            frame.as_image_copy(),
            self.texture.as_image_copy(),
            wgpu::Extent3d {
                width: self.texture.width().min(frame.width()),
                height: self.texture.height().min(frame.height()),
                depth_or_array_layers: 1,
            },
        );
    }

    pub(crate) fn build_mips(&self, encoder: &mut wgpu::CommandEncoder) {
        for (level, bind_group) in self.bind_groups.iter().enumerate() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("transmission_downsample"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.levels[level + 1],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: crate::render::gpu_scopes::render("transmission_downsample"),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}
