use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers};

const MOTION_BLUR_MAX_LENGTH: f32 = 0.08;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct MotionBlurUniforms {
    sky_reprojection: [[f32; 4]; 4],
    viewport: [f32; 4],
    params: [f32; 4],
    world: [f32; 4],
}

pub(crate) struct MotionBlurFrame {
    pub shutter: f32,
    pub samples: u32,
    pub sky_reprojection: Mat4,
    pub viewport: [f32; 4],
    pub world: [f32; 4],
    pub frame: u64,
}

pub(crate) struct MotionBlur {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    size: (u32, u32),
    output: RefCell<Option<(wgpu::Texture, wgpu::TextureView)>>,
    bound: RefCell<Option<(wgpu::TextureView, wgpu::BindGroup)>>,
}

impl MotionBlur {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("motion_blur_bgl"),
            entries: &[
                layout::texture(0, fragment),
                layout::texture(1, fragment).unfilterable(),
                layout::depth_texture(2, fragment),
                layout::sampler(3, fragment),
                layout::uniform(4, fragment),
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "motion_blur_shader",
            wgsl!("post/motion_blur"),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("motion_blur_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("motion_blur_pipeline"),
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
            label: Some("motion_blur_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = buffers::uniform(
            device,
            "motion_blur_uniform",
            std::mem::size_of::<MotionBlurUniforms>() as u64,
        );
        Self {
            pipeline,
            layout,
            sampler,
            uniform,
            size: (width, height),
            output: RefCell::new(None),
            bound: RefCell::new(None),
        }
    }

    fn create_output(
        device: &wgpu::Device,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("motion_blur_output"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        (texture, view)
    }

    pub fn resize(&mut self, _device: &wgpu::Device, width: u32, height: u32) {
        self.size = (width, height);
        *self.output.borrow_mut() = None;
        *self.bound.borrow_mut() = None;
    }

    pub(crate) fn output_view(&self) -> wgpu::TextureView {
        self.output
            .borrow()
            .as_ref()
            .expect("motion blur rendered before reading output")
            .1
            .clone()
    }

    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::TextureView,
        motion: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        frame: &MotionBlurFrame,
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&MotionBlurUniforms {
                sky_reprojection: frame.sky_reprojection.to_cols_array_2d(),
                viewport: frame.viewport,
                params: [
                    frame.shutter.clamp(0.0, 1.0),
                    frame.samples.max(1) as f32,
                    (frame.frame % 64) as f32,
                    MOTION_BLUR_MAX_LENGTH,
                ],
                world: frame.world,
            }),
        );
        let mut bound = self.bound.borrow_mut();
        if bound.as_ref().is_none_or(|(view, _)| view != source) {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("motion_blur_bg"),
                layout: &self.layout,
                entries: &[
                    view(0, source),
                    view(1, motion),
                    view(2, depth),
                    bind::sampler(3, &self.sampler),
                    bind::buffer(4, &self.uniform),
                ],
            });
            *bound = Some((source.clone(), group));
        }
        let mut output = self.output.borrow_mut();
        let (_, output_view) =
            output.get_or_insert_with(|| Self::create_output(device, self.size.0, self.size.1));
        let (_, group) = bound.as_ref().expect("bound just above");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("motion_blur_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: output_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: crate::render::gpu_scopes::render("motion_blur_pass"),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }
}
