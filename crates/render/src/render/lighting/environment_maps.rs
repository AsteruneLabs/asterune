use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::render::bind;
use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::pipelines::{ENVIRONMENT_MIP_LEVELS, ENVIRONMENT_SIZE};
use crate::render::shaders::ENVIRONMENT_PREFILTER_SHADER_SOURCE;

pub(super) const ENVIRONMENT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(crate) fn create_skybox_texture(device: &wgpu::Device, size: u32) -> wgpu::Texture {
    create_skybox_texture_as(device, size, wgpu::TextureFormat::Rgba8UnormSrgb)
}

pub(crate) fn create_skybox_texture_as(
    device: &wgpu::Device,
    size: u32,
    format: wgpu::TextureFormat,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("loaded_skybox_cube"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

#[cfg(any(test, feature = "render-atmosphere"))]
fn face_direction(face: usize, x: u32, y: u32, side: u32) -> glam::Vec3 {
    let s = 2.0 * (x as f32 + 0.5) / side as f32 - 1.0;
    let t = 2.0 * (y as f32 + 0.5) / side as f32 - 1.0;
    match face {
        0 => glam::Vec3::new(1.0, -t, -s),
        1 => glam::Vec3::new(-1.0, -t, s),
        2 => glam::Vec3::new(s, 1.0, t),
        3 => glam::Vec3::new(s, -1.0, -t),
        4 => glam::Vec3::new(s, -t, 1.0),
        _ => glam::Vec3::new(-s, -t, -1.0),
    }
    .normalize()
}

#[cfg(feature = "render-atmosphere")]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SkyboxLight {
    pub top: glam::Vec3,
    pub sides: [glam::Vec3; 4],
}

#[cfg(feature = "render-atmosphere")]
impl SkyboxLight {
    pub(crate) fn of(side: u32, texel: impl Fn(usize, usize) -> glam::Vec3) -> Self {
        const LOOKS: u32 = 32;
        const BRIGHTEST: f32 = 8.0;
        let looks = side.min(LOOKS);
        let mut seen: Vec<(glam::Vec3, glam::Vec3, f32)> = Vec::new();
        for face in 0..6 {
            for index in 0..looks * looks {
                let [x, y] =
                    [index % looks, index / looks].map(|at| (2 * at + 1) * side / (2 * looks));
                let direction = face_direction(face, x, y, side);
                if direction.y > 0.0 {
                    let color = texel(face, (y * side + x) as usize);
                    let covers = direction.abs().max_element().powi(3);
                    seen.push((direction, color, covers));
                }
            }
        }
        let peaks = seen.iter().map(|(_, color, _)| color.max_element());
        let ceiling = peaks.sum::<f32>() / seen.len().max(1) as f32 * BRIGHTEST;
        let mean = |share: &dyn Fn(glam::Vec3) -> f32| {
            let mut sum = glam::Vec4::ZERO;
            for (direction, color, covers) in &seen {
                let weight = share(*direction) * covers;
                let held = *color * (ceiling / color.max_element().max(1e-6)).min(1.0);
                sum += held.extend(1.0) * weight;
            }
            sum.truncate() / sum.w.max(1e-6)
        };
        use glam::Vec3;
        Self {
            top: mean(&|direction| direction.y * direction.y),
            sides: [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].map(|toward| {
                mean(&|direction| direction.dot(toward).max(0.0).powi(2) * (1.0 - direction.y))
            }),
        }
    }
}

const ENVIRONMENT_CEILING: f32 = 100.0;

const ENVIRONMENT_FACE_MAX: u32 = 1024;

pub fn environment_cube(
    map: &image::Rgb32FImage,
    brightness: f32,
    rotation: f32,
) -> (u32, Vec<Vec<u16>>) {
    use rayon::prelude::*;
    let side = (map.width() / 4).clamp(16, ENVIRONMENT_FACE_MAX);
    let (width, height) = (map.width() as usize, map.height() as usize);
    let raw = map.as_raw();
    let texel = |x: usize, y: usize| -> [f32; 3] {
        let at = (y.min(height - 1) * width + x % width) * 3;
        [raw[at], raw[at + 1], raw[at + 2]]
    };
    let (sin, cos) = (-rotation.to_radians()).sin_cos();
    let faces = (0..6u32)
        .into_par_iter()
        .map(|face| {
            let mut out = Vec::with_capacity((side * side * 4) as usize);
            for y in 0..side {
                for x in 0..side {
                    let s = 2.0 * (x as f32 + 0.5) / side as f32 - 1.0;
                    let t = 2.0 * (y as f32 + 0.5) / side as f32 - 1.0;
                    let d = match face {
                        0 => glam::Vec3::new(1.0, -t, -s),
                        1 => glam::Vec3::new(-1.0, -t, s),
                        2 => glam::Vec3::new(s, 1.0, t),
                        3 => glam::Vec3::new(s, -1.0, -t),
                        4 => glam::Vec3::new(s, -t, 1.0),
                        _ => glam::Vec3::new(-s, -t, -1.0),
                    }
                    .normalize();
                    let d = glam::Vec3::new(cos * d.x + sin * d.z, d.y, -sin * d.x + cos * d.z);
                    let (u, v) = asterune_texture::equirect::direction_to_uv(d.to_array());
                    let fx = u * width as f32 - 0.5;
                    let fy = (v * height as f32 - 0.5).max(0.0);
                    let (x0, y0) = (fx.floor(), fy.floor());
                    let (ax, ay) = (fx - x0, fy - y0);
                    let x0 = (x0 as isize).rem_euclid(width as isize) as usize;
                    let y0 = y0 as usize;
                    let mix = |a: [f32; 3], b: [f32; 3], w: f32| {
                        [
                            a[0] + (b[0] - a[0]) * w,
                            a[1] + (b[1] - a[1]) * w,
                            a[2] + (b[2] - a[2]) * w,
                        ]
                    };
                    let top = mix(texel(x0, y0), texel(x0 + 1, y0), ax);
                    let bottom = mix(texel(x0, y0 + 1), texel(x0 + 1, y0 + 1), ax);
                    let colour = mix(top, bottom, ay);
                    let luminance =
                        (0.2126 * colour[0] + 0.7152 * colour[1] + 0.0722 * colour[2]) * brightness;
                    let scale = if luminance > ENVIRONMENT_CEILING {
                        brightness * ENVIRONMENT_CEILING / luminance
                    } else {
                        brightness
                    };
                    for channel in colour {
                        let value = (channel * scale).max(0.0);
                        out.push(
                            half::f16::from_f32(if value.is_finite() { value } else { 0.0 })
                                .to_bits(),
                        );
                    }
                    out.push(half::f16::ONE.to_bits());
                }
            }
            out
        })
        .collect();
    (side, faces)
}

pub(crate) fn create_environment_texture(device: &wgpu::Device, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: ENVIRONMENT_SIZE,
            height: ENVIRONMENT_SIZE,
            depth_or_array_layers: 6,
        },
        mip_level_count: ENVIRONMENT_MIP_LEVELS,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ENVIRONMENT_FORMAT,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::STORAGE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

#[cfg(test)]
struct RasterPrefilter {
    pipeline: wgpu::RenderPipeline,
    bind_groups: Vec<wgpu::BindGroup>,
    targets: Vec<wgpu::TextureView>,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct EnvironmentPrefilterUniforms {
    params: [f32; 4],
    source: [f32; 4],
}

pub(crate) fn environment_level_roughness(level: u32) -> f32 {
    (level as f32 / (ENVIRONMENT_MIP_LEVELS - 1) as f32).sqrt()
}

#[cfg(test)]
impl RasterPrefilter {
    pub(crate) fn new(
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        sampler: &wgpu::Sampler,
        chain: &SourceChain,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("environment_prefilter_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).cube(),
                layout::sampler(1, wgpu::ShaderStages::FRAGMENT),
                layout::uniform(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "environment_prefilter_shader",
            ENVIRONMENT_PREFILTER_SHADER_SOURCE,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("environment_prefilter_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("environment_prefilter_pipeline"),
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
                    format: ENVIRONMENT_FORMAT,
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

        let mut bind_groups = Vec::new();
        let mut targets = Vec::new();
        for level in 1..ENVIRONMENT_MIP_LEVELS {
            let source = &chain.view;
            let size = (ENVIRONMENT_SIZE >> level).max(1);
            for face in 0..6 {
                let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("environment_prefilter_uniforms"),
                    contents: bytemuck::bytes_of(&EnvironmentPrefilterUniforms {
                        params: [
                            face as f32,
                            environment_level_roughness(level),
                            size as f32,
                            level as f32,
                        ],
                        source: [chain.coarsest(), 0.0, 0.0, 0.0],
                    }),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                bind_groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("environment_prefilter_bg"),
                    layout: &layout,
                    entries: &[
                        bind::view(0, source),
                        bind::sampler(1, sampler),
                        bind::buffer(2, &uniforms),
                    ],
                }));
                targets.push(texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("environment_prefilter_target"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_mip_level: level,
                    mip_level_count: Some(1),
                    base_array_layer: face,
                    array_layer_count: Some(1),
                    ..Default::default()
                }));
            }
        }
        Self {
            pipeline,
            bind_groups,
            targets,
        }
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder, levels: std::ops::Range<u32>) {
        self.run_faces(encoder, levels, 0..6);
    }

    pub(crate) fn run_faces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        levels: std::ops::Range<u32>,
        faces: std::ops::Range<u32>,
    ) {
        for level in levels {
            for face in faces.clone() {
                let index = ((level - 1) * 6 + face) as usize;
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("environment_prefilter_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: &self.targets[index],
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    timestamp_writes: crate::render::gpu_scopes::render(
                        "environment_prefilter_pass",
                    ),
                    ..Default::default()
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &self.bind_groups[index], &[]);
                pass.draw(0..3, 0..1);
            }
        }
    }
}

pub(crate) struct EnvironmentPrefilter {
    pipeline: wgpu::ComputePipeline,
    bind_groups: Vec<wgpu::BindGroup>,
    chain: SourceChain,
    #[cfg(test)]
    reference: RasterPrefilter,
}

pub(crate) struct SourceChain {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    target: wgpu::Texture,
    pipeline: wgpu::ComputePipeline,
    levels: Vec<(u32, wgpu::BindGroup)>,
}

impl SourceChain {
    fn new(device: &wgpu::Device, target: &wgpu::Texture, module: &wgpu::ShaderModule) -> Self {
        let size = target.width();
        let mips = target.mip_level_count();
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("environment_prefilter_chain"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ENVIRONMENT_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("environment_prefilter_chain_cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("environment_prefilter_chain_bgl"),
            entries: &[
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, ENVIRONMENT_FORMAT).array(),
                layout::texture(4, wgpu::ShaderStages::COMPUTE).array(),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("environment_prefilter_chain_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("environment_prefilter_chain"),
            layout: Some(&pipeline_layout),
            module,
            entry_point: Some("downsample"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let level_view = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("environment_prefilter_chain_level"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let levels = (1..mips)
            .map(|level| {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("environment_prefilter_chain_bg"),
                    layout: &layout,
                    entries: &[
                        bind::view(3, &level_view(level)),
                        bind::view(4, &level_view(level - 1)),
                    ],
                });
                ((size >> level).max(1), group)
            })
            .collect();
        Self {
            texture,
            view,
            target: target.clone(),
            pipeline,
            levels,
        }
    }

    fn coarsest(&self) -> f32 {
        self.levels.len() as f32
    }

    fn build(&self, encoder: &mut wgpu::CommandEncoder) {
        let size = self.texture.width();
        encoder.copy_texture_to_texture(
            self.target.as_image_copy(),
            self.texture.as_image_copy(),
            wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6,
            },
        );
        for (side, group) in &self.levels {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("environment_prefilter_chain"),
                timestamp_writes: crate::render::gpu_scopes::compute("environment_prefilter_chain"),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(side.div_ceil(8), side.div_ceil(8), 6);
        }
    }
}

impl EnvironmentPrefilter {
    pub(crate) fn new(
        device: &wgpu::Device,
        texture: &wgpu::Texture,
        sampler: &wgpu::Sampler,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("environment_prefilter_compute_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::COMPUTE).cube(),
                layout::sampler(1, wgpu::ShaderStages::COMPUTE),
                layout::uniform(2, wgpu::ShaderStages::COMPUTE),
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, ENVIRONMENT_FORMAT).array(),
            ],
        });
        let module = crate::render::builtin_shaders::module(
            device,
            "environment_prefilter_compute",
            ENVIRONMENT_PREFILTER_SHADER_SOURCE,
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("environment_prefilter_compute_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("environment_prefilter_compute"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("filter_cube"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let chain = SourceChain::new(device, texture, &module);
        let mut bind_groups = Vec::new();
        for level in 1..ENVIRONMENT_MIP_LEVELS {
            let source = &chain.view;
            let target = texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("environment_prefilter_output"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            });
            for first_face in 0..6 {
                let uniforms = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("environment_prefilter_compute_uniforms"),
                    contents: bytemuck::bytes_of(&EnvironmentPrefilterUniforms {
                        params: [
                            first_face as f32,
                            environment_level_roughness(level),
                            (ENVIRONMENT_SIZE >> level).max(1) as f32,
                            level as f32,
                        ],
                        source: [chain.coarsest(), 0.0, 0.0, 0.0],
                    }),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
                bind_groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("environment_prefilter_compute_bg"),
                    layout: &layout,
                    entries: &[
                        bind::view(0, source),
                        bind::sampler(1, sampler),
                        bind::buffer(2, &uniforms),
                        bind::view(3, &target),
                    ],
                }));
            }
        }
        Self {
            pipeline,
            bind_groups,
            #[cfg(test)]
            reference: RasterPrefilter::new(device, texture, sampler, &chain),
            chain,
        }
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder, levels: std::ops::Range<u32>) {
        self.run_faces(encoder, levels, 0..6);
    }

    pub(crate) fn run_faces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        levels: std::ops::Range<u32>,
        faces: std::ops::Range<u32>,
    ) {
        if levels.start == 1 && faces.start == 0 {
            self.chain.build(encoder);
        }
        for level in levels {
            let size = (ENVIRONMENT_SIZE >> level).max(1);
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("environment_prefilter_compute"),
                timestamp_writes: crate::render::gpu_scopes::compute(
                    "environment_prefilter_compute",
                ),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(
                0,
                &self.bind_groups[((level - 1) * 6 + faces.start) as usize],
                &[],
            );
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), faces.end - faces.start);
        }
    }

    #[cfg(test)]
    pub(crate) fn run_reference(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        levels: std::ops::Range<u32>,
    ) {
        if levels.start == 1 {
            self.chain.build(encoder);
        }
        self.reference.run(encoder, levels);
    }
}

#[cfg(test)]
mod environment_cube_tests {
    use super::{environment_cube, face_direction};

    fn brightest(side: u32, faces: &[Vec<u16>]) -> glam::Vec3 {
        let mut best = (0.0f32, glam::Vec3::ZERO);
        for (face, texels) in faces.iter().enumerate() {
            for (index, texel) in texels.as_chunks::<4>().0.iter().enumerate() {
                let red = half::f16::from_bits(texel[0]).to_f32();
                if red > best.0 {
                    let (x, y) = (index as u32 % side, index as u32 / side);
                    best = (red, face_direction(face, x, y, side));
                }
            }
        }
        best.1
    }

    #[test]
    fn bright_spot_tracks_map_rotation() {
        let (width, height) = (256u32, 128u32);
        let toward = glam::Vec3::new(0.5, 0.5, -0.7).normalize();
        let (u, v) = asterune_texture::equirect::direction_to_uv(toward.to_array());
        let mut map = image::Rgb32FImage::from_pixel(width, height, image::Rgb([0.1, 0.1, 0.1]));
        let (px, py) = ((u * width as f32) as u32, (v * height as f32) as u32);
        for dy in 0..3 {
            for dx in 0..3 {
                map.put_pixel(
                    (px + dx - 1) % width,
                    py + dy - 1,
                    image::Rgb([50.0, 50.0, 50.0]),
                );
            }
        }
        let (side, faces) = environment_cube(&map, 1.0, 0.0);
        let found = brightest(side, &faces);
        assert!(found.angle_between(toward) < 0.08, "{found} for {toward}");

        let (side, faces) = environment_cube(&map, 1.0, 90.0);
        let turned = glam::Quat::from_rotation_y(90f32.to_radians()) * toward;
        let found = brightest(side, &faces);
        assert!(found.angle_between(turned) < 0.08, "{found} for {turned}");
    }

    #[test]
    fn painted_sun_respects_brightness_limit() {
        let mut map = image::Rgb32FImage::from_pixel(64, 32, image::Rgb([1.0, 1.0, 1.0]));
        map.put_pixel(10, 5, image::Rgb([1.0e6, 1.0e6, 1.0e6]));
        let (_, faces) = environment_cube(&map, 2.0, 0.0);
        let peak = faces
            .iter()
            .flatten()
            .map(|bits| half::f16::from_bits(*bits).to_f32())
            .fold(0.0f32, f32::max);
        assert!(peak.is_finite() && peak <= 101.0, "{peak}");
    }
}
