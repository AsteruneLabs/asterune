use std::cell::Cell;

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::post::color_lut::{self, ColorLut};
use crate::render::{bind, buffers, effects};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct PostUniform {
    values: [f32; 4],
    tint: [f32; 4],
    accessibility: [f32; 4],
    grade_shadows: [f32; 4],
    grade_midtones: [f32; 4],
    grade_highlights: [f32; 4],
    vignette: [f32; 4],
    vignette_color: [f32; 4],
    lens: [f32; 4],
    grain: [f32; 4],
    frame: [f32; 4],
}

struct PostTarget {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    gui_format: wgpu::TextureFormat,
    uniform: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PostSource {
    A,
    B,
}

impl PostSource {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
        }
    }

    pub(crate) fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }
}

pub(crate) struct PostProcessPass {
    lut: wgpu::TextureView,
    seconds: Cell<f32>,
    size: Cell<(u32, u32)>,
    format: wgpu::TextureFormat,
    gui_format: wgpu::TextureFormat,
    targets: [PostTarget; 2],
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pipeline: wgpu::RenderPipeline,
    fxaa_pipeline: wgpu::RenderPipeline,
}

#[cfg(feature = "render-post")]
impl effects::PostProcess {
    pub(crate) fn wants_bloom(self) -> bool {
        self.bloom_intensity > 0.0 && self.bloom_size > 0.0
    }

    pub(crate) fn wants_rays(self) -> bool {
        self.rays_intensity > 0.0 && self.sun_visible > 0.5
    }
}

impl PostProcessPass {
    pub(crate) fn seconds(&self) -> f32 {
        self.seconds.get()
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        gui_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
                layout::texture(3, wgpu::ShaderStages::FRAGMENT).d3(),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("post_sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let lut = color_lut::upload(&ColorLut::identity(), device, queue);
        let targets = std::array::from_fn(|index| {
            create_post_target(
                device, &layout, &sampler, &lut, format, gui_format, width, height, index,
            )
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "post_shader",
            wgsl!("post/post_process"),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline =
            create_post_pipeline(device, &pipeline_layout, &shader, format, "post_pipeline");
        let fxaa_shader =
            crate::render::builtin_shaders::module(device, "fxaa_shader", wgsl!("post/fxaa"));
        let fxaa_pipeline = create_post_pipeline(
            device,
            &pipeline_layout,
            &fxaa_shader,
            format,
            "fxaa_pipeline",
        );
        Self {
            targets,
            layout,
            sampler,
            pipeline,
            fxaa_pipeline,
            lut,
            seconds: Cell::new(0.0),
            size: Cell::new((width, height)),
            format,
            gui_format,
        }
    }

    pub(crate) fn set_lut(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        lut: Option<&ColorLut>,
    ) {
        let identity;
        let lut = match lut {
            Some(lut) => lut,
            None => {
                identity = ColorLut::identity();
                &identity
            }
        };
        self.lut = color_lut::upload(lut, device, queue);
        let (width, height) = self.size.get();
        self.resize(device, self.format, self.gui_format, width, height);
    }

    pub(crate) fn set_seconds(&self, seconds: f32) {
        self.seconds.set(seconds);
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        gui_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) {
        self.size.set((width, height));
        self.targets = std::array::from_fn(|index| {
            create_post_target(
                device,
                &self.layout,
                &self.sampler,
                &self.lut,
                format,
                gui_format,
                width,
                height,
                index,
            )
        });
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size.get()
    }

    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub fn view(&self, source: PostSource) -> &wgpu::TextureView {
        &self.targets[source.index()].view
    }

    pub fn texture(&self, source: PostSource) -> &wgpu::Texture {
        &self.targets[source.index()].texture
    }

    pub(crate) fn gui_view(&self, source: PostSource) -> wgpu::TextureView {
        let target = &self.targets[source.index()];
        target.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("post_target_gui_view"),
            format: Some(target.gui_format),
            ..Default::default()
        })
    }

    pub fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: PostSource,
        target: &wgpu::TextureView,
        settings: effects::PostProcess,
        filter: [f32; 2],
        frame: [f32; 4],
    ) {
        queue.write_buffer(
            &self.targets[source.index()].uniform,
            0,
            bytemuck::bytes_of(&post_uniform(
                settings,
                filter,
                self.seconds.get(),
                [self.size.get().0 as f32, self.size.get().1 as f32],
                frame,
            )),
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("post_process_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("post_process_pass"),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.targets[source.index()].bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

impl PostProcessPass {
    pub(crate) fn render_fxaa(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        source: PostSource,
        target: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("fxaa_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("fxaa_pass"),
            ..Default::default()
        });
        pass.set_pipeline(&self.fxaa_pipeline);
        pass.set_bind_group(0, &self.targets[source.index()].bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

fn post_uniform(
    settings: effects::PostProcess,
    filter: [f32; 2],
    seconds: f32,
    size: [f32; 2],
    frame: [f32; 4],
) -> PostUniform {
    PostUniform {
        values: [
            settings.brightness,
            settings.contrast,
            settings.saturation,
            settings.blur.max(0.0),
        ],
        tint: settings.tint.extend(1.0).to_array(),
        accessibility: [filter[0], filter[1], 0.0, 0.0],
        grade_shadows: settings.grade_shadows.extend(0.0).to_array(),
        grade_midtones: settings
            .grade_midtones
            .extend(settings.lut_strength)
            .to_array(),
        grade_highlights: settings.grade_highlights.extend(0.0).to_array(),
        vignette: [
            settings.vignette[0],
            settings.vignette[1],
            settings.vignette[2],
            (frame[2] * size[0]) / (frame[3] * size[1]).max(1.0),
        ],
        vignette_color: settings.vignette_color.extend(0.0).to_array(),
        lens: [
            settings.chromatic_aberration,
            settings.distortion,
            settings.distortion_zoom,
            settings.grain,
        ],
        grain: [settings.grain_size, seconds, size[0], size[1]],
        frame,
    }
}

fn create_post_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    label: &str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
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
}

fn create_post_target(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    lut: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    gui_format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    index: usize,
) -> PostTarget {
    let uniform = buffers::uniform(
        device,
        ["post_uniform_a", "post_uniform_b"][index],
        std::mem::size_of::<PostUniform>() as u64,
    );
    let view_formats: &[wgpu::TextureFormat] = if gui_format == format {
        &[]
    } else {
        std::slice::from_ref(&gui_format)
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(["post_target_a", "post_target_b"][index]),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats,
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("post_bg"),
        layout,
        entries: &[
            bind::view(0, &view),
            bind::sampler(1, sampler),
            bind::buffer(2, &uniform),
            bind::view(3, lut),
        ],
    });
    PostTarget {
        texture,
        view,
        gui_format,
        uniform,
        bind_group,
    }
}
