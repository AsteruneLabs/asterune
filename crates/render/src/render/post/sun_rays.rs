use std::cell::RefCell;

use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::multisample::{scene_multisampled, scene_sampled_shader};
use crate::render::post::bloom::BloomExposure;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers};

const BLUR_PASSES: usize = 3;
const TAPS: f32 = 12.0;
const STRENGTH: f32 = 2.0;
const DECAY: f32 = 0.6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct RaysUniforms {
    sun: [f32; 4],
    world: [f32; 4],
    display: [f32; 4],
    exposure: [f32; 4],
    blur: [f32; 4],
    light: [f32; 4],
}

pub(crate) struct SunRaysFrame<'a> {
    pub(crate) intensity: f32,
    pub(crate) spread: f32,
    pub(crate) sun: glam::Vec2,
    pub(crate) light: glam::Vec3,
    pub(crate) display: [f32; 4],
    pub(crate) world: [f32; 4],
    pub(crate) aspect: f32,
    pub(crate) exposure: BloomExposure<'a>,
}

fn reach(spread: f32) -> f32 {
    let fraction = 0.3 + 0.65 * spread.clamp(0.0, 1.0);
    -(1.0 - fraction).ln()
}

fn fade(sun: glam::Vec2) -> f32 {
    let outside = (-sun).max(sun - glam::Vec2::ONE).max_element();
    1.0 - smoothstep(0.0, 0.35, outside)
}

impl SunRaysFrame<'_> {
    fn uniforms(&self, blur: [f32; 4]) -> RaysUniforms {
        let [x, y, width, height] = self.display;
        let spread = self.spread.clamp(0.0, 1.0);
        RaysUniforms {
            sun: [
                x + self.sun.x * width,
                y + self.sun.y * height,
                self.aspect.max(1e-3),
                self.intensity.max(0.0) * STRENGTH,
            ],
            world: self.world,
            display: self.display,
            exposure: [
                self.exposure.manual.max(0.0),
                if self.exposure.automatic { 1.0 } else { 0.0 },
                0.08 + 0.14 * spread,
                fade(self.sun),
            ],
            blur,
            light: self.light.extend(0.0).to_array(),
        }
    }
}

fn smoothstep(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

pub(crate) struct SunRays {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    source_pipeline: wgpu::RenderPipeline,
    blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    blur_uniforms: [wgpu::Buffer; BLUR_PASSES],
    size: (u32, u32),
    targets: RefCell<Option<Targets>>,
    bound: RefCell<Option<Bound>>,
}

struct Targets {
    half: [wgpu::TextureView; 2],
    output: wgpu::TextureView,
}

struct Bound {
    input: wgpu::TextureView,
    depth: wgpu::TextureView,
    adapted: wgpu::TextureView,
    source: [wgpu::BindGroup; 2],
    blur: [wgpu::BindGroup; BLUR_PASSES],
    composite: [wgpu::BindGroup; 2],
}

impl SunRays {
    pub(crate) fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sun_rays_bgl"),
            entries: &[
                layout::texture(0, fragment),
                layout::sampler(1, fragment),
                layout::uniform(2, fragment),
                layout::depth_texture(3, fragment).multisampled(scene_multisampled()),
                layout::texture(4, fragment),
                layout::texture(5, fragment),
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun_rays_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "sun_rays_shader",
            scene_sampled_shader(wgsl!("post/sun_rays")),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sun_rays_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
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
        let size = std::mem::size_of::<RaysUniforms>() as u64;
        Self {
            source_pipeline: pipeline("fs_source"),
            blur_pipeline: pipeline("fs_blur"),
            composite_pipeline: pipeline("fs_composite"),
            layout,
            sampler,
            uniform: buffers::uniform(device, "sun_rays_uniform", size),
            blur_uniforms: std::array::from_fn(|_| {
                buffers::uniform(device, "sun_rays_blur_uniform", size)
            }),
            size: (width, height),
            targets: RefCell::new(None),
            bound: RefCell::new(None),
        }
    }

    pub fn resize(&mut self, _device: &wgpu::Device, width: u32, height: u32) {
        self.size = (width, height);
        *self.targets.borrow_mut() = None;
        *self.bound.borrow_mut() = None;
    }

    pub(crate) fn output_view(&self) -> wgpu::TextureView {
        self.targets
            .borrow()
            .as_ref()
            .expect("sun rays rendered before reading output")
            .output
            .clone()
    }

    pub fn render(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        input: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        frame: &SunRaysFrame<'_>,
    ) {
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&frame.uniforms([0.0; 4])),
        );
        let mut reach = reach(frame.spread);
        for buffer in &self.blur_uniforms {
            queue.write_buffer(
                buffer,
                0,
                bytemuck::bytes_of(&frame.uniforms([reach, DECAY, 0.0, 0.0])),
            );
            reach /= TAPS;
        }

        let mut targets_slot = self.targets.borrow_mut();
        let targets =
            targets_slot.get_or_insert_with(|| Targets::new(device, self.size.0, self.size.1));
        let adapted = frame.exposure.adapted;
        let mut bound = self.bound.borrow_mut();
        if bound.as_ref().is_none_or(|bound| {
            &bound.input != input || &bound.depth != depth || &bound.adapted != adapted[0]
        }) {
            let group = |label: &str,
                         first: &wgpu::TextureView,
                         uniform: &wgpu::Buffer,
                         adapted: &wgpu::TextureView,
                         shafts: &wgpu::TextureView| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &self.layout,
                    entries: &[
                        view(0, first),
                        bind::sampler(1, &self.sampler),
                        bind::buffer(2, uniform),
                        view(3, depth),
                        view(4, adapted),
                        view(5, shafts),
                    ],
                })
            };
            let [first, second] = &targets.half;
            *bound = Some(Bound {
                input: input.clone(),
                depth: depth.clone(),
                adapted: adapted[0].clone(),
                source: adapted.map(|adapted| {
                    group("sun_rays_source_bg", input, &self.uniform, adapted, second)
                }),
                blur: std::array::from_fn(|pass| {
                    let read = if pass % 2 == 0 { first } else { second };
                    group(
                        "sun_rays_blur_bg",
                        read,
                        &self.blur_uniforms[pass],
                        adapted[0],
                        read,
                    )
                }),
                composite: adapted.map(|adapted| {
                    group(
                        "sun_rays_composite_bg",
                        input,
                        &self.uniform,
                        adapted,
                        second,
                    )
                }),
            });
        }
        let bound = bound.as_ref().expect("bound just above");
        let index = frame.exposure.index.min(1);
        let draw = |encoder: &mut wgpu::CommandEncoder,
                    target: &wgpu::TextureView,
                    pipeline: &wgpu::RenderPipeline,
                    group: &wgpu::BindGroup| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sun_rays_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("sun_rays_pass"),
                ..Default::default()
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        let [first, second] = &targets.half;
        draw(encoder, first, &self.source_pipeline, &bound.source[index]);
        for (pass, group) in bound.blur.iter().enumerate() {
            let target = if pass % 2 == 0 { second } else { first };
            draw(encoder, target, &self.blur_pipeline, group);
        }
        draw(
            encoder,
            &targets.output,
            &self.composite_pipeline,
            &bound.composite[index],
        );
    }
}

impl Targets {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let texture = |label: &str, width: u32, height: u32| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: width.max(1),
                        height: height.max(1),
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
                .create_view(&Default::default())
        };
        let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
        Self {
            half: [
                texture("sun_rays_half_a", half_width, half_height),
                texture("sun_rays_half_b", half_width, half_height),
            ],
            output: texture("sun_rays_output", width, height),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_reaches_further_toward_sun() {
        let near = 1.0 - (-reach(0.0)).exp();
        let far = 1.0 - (-reach(1.0)).exp();
        assert!((near - 0.3).abs() < 1e-5, "a third of the way at 0: {near}");
        assert!((far - 0.95).abs() < 1e-5, "95% of the way at 1: {far}");
        assert!(reach(0.6) > reach(0.3));
        assert_eq!(reach(-1.0), reach(0.0), "Spread is held to 0..1");
        assert_eq!(reach(4.0), reach(1.0));
    }

    #[test]
    fn shafts_fade_as_sun_leaves_view() {
        assert_eq!(fade(glam::Vec2::new(0.5, 0.5)), 1.0);
        assert_eq!(fade(glam::Vec2::new(0.0, 1.0)), 1.0, "on the edge");
        let leaving = fade(glam::Vec2::new(1.15, 0.5));
        assert!(leaving > 0.0 && leaving < 1.0);
        assert_eq!(fade(glam::Vec2::new(0.5, -0.4)), 0.0);
    }
}
