use asterune_platform::time::{Duration, Instant};
use std::sync::Arc;

use anyhow::{Context, Result};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::render::{bind, buffers, layout};

const SHADER: &str = r#"
struct Crop { rect: vec4<f32> };
@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var source_sampler: sampler;
@group(0) @binding(2) var<uniform> crop: Crop;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs(@builtin(vertex_index) index: u32) -> Out {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: Out;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    let uv = vec2<f32>(corner.x, 1.0 - corner.y);
    out.uv = crop.rect.xy + uv * crop.rect.zw;
    return out;
}

@fragment
fn fs(in: Out) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(source, source_sampler, in.uv).rgb, 1.0);
}
"#;

pub(crate) struct Mirror {
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    crop: wgpu::Buffer,
    window: Arc<Window>,
    image: wgpu::Texture,
    image_view: wgpu::TextureView,
    present_group: wgpu::BindGroup,
    identity_crop: wgpu::Buffer,
    eye_groups: Vec<(wgpu::Texture, wgpu::BindGroup)>,
    interval: Option<Duration>,
    next: Instant,
    pending: bool,
}

impl Mirror {
    pub(crate) fn forget_eyes(&mut self) {
        self.eye_groups.clear();
    }

    pub(crate) fn new(
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        window: Arc<Window>,
    ) -> Result<Self> {
        let surface = instance
            .create_surface(Arc::clone(&window))
            .context("failed to create the mirror window's surface")?;
        let capabilities = surface.get_capabilities(adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::has_srgb_suffix)
            .or_else(|| capabilities.formats.first().copied())
            .context("the mirror window offers no surface format")?;
        let present_mode = [wgpu::PresentMode::Mailbox, wgpu::PresentMode::Immediate]
            .into_iter()
            .find(|mode| capabilities.present_modes.contains(mode))
            .unwrap_or(wgpu::PresentMode::Fifo);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            color_space: wgpu::SurfaceColorSpace::Auto,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            alpha_mode: capabilities
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque),
            view_formats: vec![],
            desired_maximum_frame_latency: 3,
        };
        surface.configure(device, &config);
        tracing::debug!(
            "VR mirror present mode {present_mode:?} (available: {:?})",
            capabilities.present_modes
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vr_mirror"),
            source: crate::render::builtin_shaders::wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vr_mirror"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::VERTEX),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vr_mirror"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vr_mirror"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(format.into())],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vr_mirror"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let crop = buffers::uniform(device, "vr_mirror_crop", 16);
        let identity_crop = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("mirror_identity_crop"),
            contents: bytemuck::cast_slice(&[0.0_f32, 0.0, 1.0, 1.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let image = mirror_image(device, &config);
        let image_view = image.create_view(&Default::default());
        let present_group = source_group(device, &layout, &sampler, &identity_crop, &image_view);
        let hz = asterune_env::VR_MIRROR_HZ
            .parse::<f32>()
            .filter(|v| v.is_finite())
            .unwrap_or(60.0);
        let interval = (hz > 0.0).then(|| Duration::from_secs_f32(1.0 / hz.clamp(1.0, 240.0)));
        Ok(Self {
            surface,
            config,
            pipeline,
            layout,
            sampler,
            crop,
            window,
            image,
            image_view,
            present_group,
            identity_crop,
            eye_groups: Vec::new(),
            interval,
            next: Instant::now(),
            pending: false,
        })
    }

    pub(crate) fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(device, &self.config);
        self.image = mirror_image(device, &self.config);
        self.image_view = self.image.create_view(&Default::default());
        self.present_group = source_group(
            device,
            &self.layout,
            &self.sampler,
            &self.identity_crop,
            &self.image_view,
        );
        self.pending = false;
    }

    /// Must run while the eye is still acquired; never acquires a desktop surface.
    pub(crate) fn copy_eye(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        eye: &wgpu::Texture,
    ) {
        let Some(interval) = self.interval else {
            return;
        };
        let now = Instant::now();
        if now < self.next || self.window.is_minimized().unwrap_or(false) {
            return;
        }
        self.next = now + interval;
        let source_aspect = eye.width() as f32 / eye.height().max(1) as f32;
        let target_aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        let rect = if target_aspect > source_aspect {
            let height = source_aspect / target_aspect;
            [
                0.0,
                (0.46 - height * 0.5).clamp(0.0, 1.0 - height),
                1.0,
                height,
            ]
        } else {
            let width = target_aspect / source_aspect;
            [(1.0 - width) * 0.5, 0.0, width, 1.0]
        };
        queue.write_buffer(&self.crop, 0, bytemuck::cast_slice(&rect));
        let index = self
            .eye_groups
            .iter()
            .position(|(texture, _)| texture == eye)
            .unwrap_or_else(|| {
                let source = eye.create_view(&Default::default());
                let group = source_group(device, &self.layout, &self.sampler, &self.crop, &source);
                self.eye_groups.push((eye.clone(), group));
                self.eye_groups.len() - 1
            });
        self.blit(encoder, &self.image_view, &self.eye_groups[index].1);
        self.pending = true;
    }

    pub(crate) fn present(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if !std::mem::replace(&mut self.pending, false) {
            return;
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.configure(device, &self.config);
                return;
            }
            _ => return,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("vr_mirror_present"),
        });
        self.blit(
            &mut encoder,
            &frame.texture.create_view(&Default::default()),
            &self.present_group,
        );
        queue.submit(std::iter::once(encoder.finish()));
        queue.present(frame);
    }

    fn blit(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        source: &wgpu::BindGroup,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("vr_mirror"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, source, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn mirror_image(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vr_mirror_copy"),
        size: wgpu::Extent3d {
            width: config.width,
            height: config.height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: config.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn source_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    crop: &wgpu::Buffer,
    source: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vr_mirror_source"),
        layout,
        entries: &[
            bind::view(0, source),
            bind::sampler(1, sampler),
            bind::buffer(2, crop),
        ],
    })
}

pub(crate) fn restore_color_target(encoder: &mut wgpu::CommandEncoder, texture: &wgpu::Texture) {
    let view = texture.create_view(&Default::default());
    let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        multiview_mask: None,
        label: Some("xr_release_layout"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            depth_slice: None,
            view: &view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
    });
}
