use std::cell::Cell;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::shaders::Wgsl;
use crate::render::sky::atmosphere::{
    AtmosphereBindings, AtmosphereUniforms, CloudPattern, KM_PER_METRE, atmosphere_layout_entries,
    view,
};
use crate::render::{bind, buffers};

/// Must match `CLOUD_PANORAMA_SIZE` in `atmosphere_physical.wgsl`. Only the
/// reflection cube reads it now, and that is blurred for all but a mirror.
const CLOUD_PANORAMA_SIZE: [u32; 2] = [512, 256];
/// Must match `CLOUD_SHADOW_SIZE` in `clouds.wgsl`.
const CLOUD_SHADOW_SIZE: u32 = 512;
/// Must match the noise sizes in `clouds.wgsl`.
const CLOUD_BASE_NOISE_SIZE: u32 = 128;
const CLOUD_DETAIL_NOISE_SIZE: u32 = 32;
const CLOUD_SHADOW_EXTENT_KM: [f32; 2] = [1.4, 32.0];
const CLOUD_BASE_SCALE_KM: f32 = 4.5;
const CLOUD_COVERAGE_SCALE_KM: f32 = 14.0;
/// Must match `CLOUD_DETAIL_SCALE_KM` in `clouds.wgsl`.
const CLOUD_DETAIL_SCALE_KM: f32 = 0.8;
const CLOUD_DETAIL_PERIOD: f64 = 27.0;
const CLOUD_MORPH_PER_SECOND: f64 = 1.0 / 10_800.0;
const CLOUD_RISE_PER_SECOND: f64 = 1.0 / 6_000.0;
const CLOUD_VIEW_JUMP_KM: f32 = 2.0;

const CLOUD_SHADER_SOURCE: Wgsl = Wgsl::new(|| {
    wgsl_join!(
        wgsl!("atmosphere_uniforms"),
        wgsl!("fog_grid"),
        wgsl!("atmosphere_physical"),
        wgsl!("clouds"),
    )
});

const VIEW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

pub(crate) struct Clouds {
    #[cfg_attr(not(test), allow(dead_code))]
    base_noise: wgpu::Texture,
    panorama: wgpu::Texture,
    panorama_view: wgpu::TextureView,
    scratch: wgpu::Texture,
    shadow_view: wgpu::TextureView,
    slices_pipeline: wgpu::ComputePipeline,
    slices_bg: wgpu::BindGroup,
    panorama_pipeline: wgpu::ComputePipeline,
    shadow_pipeline: wgpu::ComputePipeline,
    march_bg: wgpu::BindGroup,
    frame: Cell<u32>,
    was_active: Cell<bool>,
    last_march: Cell<Option<f32>>,
    evolution: Cell<(f32, f64)>,
    pub(crate) view: CloudView,
}

pub(crate) struct CloudPipelines {
    noise_bgl: wgpu::BindGroupLayout,
    mip_bgl: wgpu::BindGroupLayout,
    slices_bgl: wgpu::BindGroupLayout,
    march_bgl: wgpu::BindGroupLayout,
    view_march_bgl: wgpu::BindGroupLayout,
    view_resolve_bgl: wgpu::BindGroupLayout,
    base_noise: wgpu::ComputePipeline,
    detail_noise: wgpu::ComputePipeline,
    noise_mip: wgpu::ComputePipeline,
    slices: wgpu::ComputePipeline,
    panorama: wgpu::ComputePipeline,
    shadow: wgpu::ComputePipeline,
    view_march: wgpu::ComputePipeline,
    view_resolve: wgpu::ComputePipeline,
}

impl CloudPipelines {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        const COMPUTE: wgpu::ShaderStages = wgpu::ShaderStages::COMPUTE;
        let shader =
            crate::render::builtin_shaders::module(device, "cloud_shader", CLOUD_SHADER_SOURCE);
        let rgba16 = wgpu::TextureFormat::Rgba16Float;
        let bgl = |label, entries: &[&[wgpu::BindGroupLayoutEntry]]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &entries.concat(),
            })
        };
        let atmosphere = atmosphere_layout_entries(COMPUTE);
        let noise = [
            layout::texture(44, COMPUTE).d3(),
            layout::texture(45, COMPUTE).d3(),
            layout::sampler(46, COMPUTE),
            layout::texture(54, COMPUTE).array(),
        ];
        let view = [
            layout::uniform(60, COMPUTE),
            layout::texture(61, COMPUTE).unfilterable(),
        ];
        let noise_bgl = bgl(
            "cloud_noise_bgl",
            &[&[
                layout::storage_texture(50, COMPUTE, rgba16).d3(),
                layout::storage_texture(51, COMPUTE, rgba16).d3(),
            ]],
        );
        let mip_bgl = bgl(
            "cloud_noise_mip_bgl",
            &[&[
                layout::texture(52, COMPUTE).d3().unfilterable(),
                layout::storage_texture(53, COMPUTE, rgba16).d3(),
            ]],
        );
        let slices_bgl = bgl(
            "cloud_slices_bgl",
            &[
                &atmosphere,
                &[
                    layout::texture(44, COMPUTE).d3(),
                    layout::sampler(46, COMPUTE),
                    layout::storage_texture(55, COMPUTE, rgba16).array(),
                ],
            ],
        );
        let march_bgl = bgl(
            "cloud_march_bgl",
            &[
                &atmosphere,
                &noise,
                &[
                    layout::texture(47, COMPUTE).unfilterable(),
                    layout::storage_texture(48, COMPUTE, rgba16),
                    layout::storage_texture(49, COMPUTE, rgba16),
                ],
            ],
        );
        let view_march_bgl = bgl(
            "cloud_view_march_bgl",
            &[
                &atmosphere,
                &noise,
                &view,
                &[layout::storage_texture(62, COMPUTE, VIEW_FORMAT).array()],
            ],
        );
        let view_resolve_bgl = bgl(
            "cloud_view_resolve_bgl",
            &[
                &atmosphere,
                &view,
                &[
                    layout::texture(63, COMPUTE).unfilterable().array(),
                    layout::texture(64, COMPUTE).array(),
                    layout::storage_texture(65, COMPUTE, VIEW_FORMAT).array(),
                ],
            ],
        );
        let [
            base_noise,
            detail_noise,
            noise_mip,
            slices,
            panorama,
            shadow,
            view_march,
            view_resolve,
        ] = pipeline_cache::build_each(
            [
                (&noise_bgl, "build_base_noise"),
                (&noise_bgl, "build_detail_noise"),
                (&mip_bgl, "downsample_noise"),
                (&slices_bgl, "bake_presence_slices"),
                (&march_bgl, "march_panorama"),
                (&march_bgl, "march_shadow"),
                (&view_march_bgl, "march_view"),
                (&view_resolve_bgl, "resolve_view"),
            ],
            |(bgl, entry)| {
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(entry),
                    bind_group_layouts: &[Some(bgl)],
                    immediate_size: 0,
                });
                compute_pipeline(device, &layout, &shader, entry)
            },
        );
        Self {
            noise_bgl,
            mip_bgl,
            slices_bgl,
            march_bgl,
            view_march_bgl,
            view_resolve_bgl,
            base_noise,
            detail_noise,
            noise_mip,
            slices,
            panorama,
            shadow,
            view_march,
            view_resolve,
        }
    }
}

impl Clouds {
    pub(crate) fn take_over_clock(&self, old: &Clouds) {
        self.evolution.set(old.evolution.get());
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pipelines: CloudPipelines,
        atmosphere: &AtmosphereBindings,
        screen_depth: &wgpu::TextureView,
        width: u32,
        height: u32,
        resolution: u32,
    ) -> Self {
        let volume = |label, size, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: size,
                },
                mip_level_count: size.ilog2() + 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format: wgpu::TextureFormat::Rgba16Float,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let noise_usage = wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC;
        let base_noise = volume("cloud_base_noise", CLOUD_BASE_NOISE_SIZE, noise_usage);
        let detail_noise = volume("cloud_detail_noise", CLOUD_DETAIL_NOISE_SIZE, noise_usage);
        let base_view = base_noise.create_view(&Default::default());
        let detail_view = detail_noise.create_view(&Default::default());
        let level_view = |texture: &wgpu::Texture, level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };

        let flat = |label, width, height, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let [pw, ph] = CLOUD_PANORAMA_SIZE;
        let panorama = flat(
            "cloud_panorama",
            pw,
            ph,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let scratch = flat(
            "cloud_panorama_scratch",
            pw,
            ph,
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        let shadow = flat(
            "cloud_shadow",
            CLOUD_SHADOW_SIZE,
            CLOUD_SHADOW_SIZE,
            wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let panorama_view = panorama.create_view(&Default::default());
        let scratch_view = scratch.create_view(&Default::default());
        let shadow_view = shadow.create_view(&Default::default());
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud_noise_sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let rgba16 = wgpu::TextureFormat::Rgba16Float;

        let noise_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud_noise_bg"),
            layout: &pipelines.noise_bgl,
            entries: &[
                view(50, &level_view(&base_noise, 0)),
                view(51, &level_view(&detail_noise, 0)),
            ],
        });
        let mip_steps: Vec<(wgpu::BindGroup, u32)> = [&base_noise, &detail_noise]
            .into_iter()
            .flat_map(|texture| {
                let size = texture.width();
                (1..texture.mip_level_count()).map(move |level| (texture, size >> level, level))
            })
            .map(|(texture, size, level)| {
                let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("cloud_noise_mip_bg"),
                    layout: &pipelines.mip_bgl,
                    entries: &[
                        view(52, &level_view(texture, level - 1)),
                        view(53, &level_view(texture, level)),
                    ],
                });
                (bg, size)
            })
            .collect();
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("cloud_noise_encoder"),
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_noise"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_noise"),
            });
            pass.set_bind_group(0, &noise_bg, &[]);
            pass.set_pipeline(&pipelines.base_noise);
            let groups = CLOUD_BASE_NOISE_SIZE / 4;
            pass.dispatch_workgroups(groups, groups, groups);
            pass.set_pipeline(&pipelines.detail_noise);
            let groups = CLOUD_DETAIL_NOISE_SIZE / 4;
            pass.dispatch_workgroups(groups, groups, groups);
        }
        for (bg, size) in &mip_steps {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_noise_mip"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_noise_mip"),
            });
            pass.set_pipeline(&pipelines.noise_mip);
            pass.set_bind_group(0, bg, &[]);
            let groups = size.div_ceil(4);
            pass.dispatch_workgroups(groups, groups, groups);
        }
        queue.submit(Some(encoder.finish()));

        let slices_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cloud_presence_slices"),
            size: wgpu::Extent3d {
                width: CLOUD_BASE_NOISE_SIZE,
                height: CLOUD_BASE_NOISE_SIZE,
                depth_or_array_layers: 3,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: rgba16,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let slices_view = slices_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let mut slices_entries = atmosphere.entries().to_vec();
        slices_entries.extend([
            view(44, &base_view),
            bind::sampler(46, &noise_sampler),
            view(55, &slices_view),
        ]);
        let slices_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud_slices_bg"),
            layout: &pipelines.slices_bgl,
            entries: &slices_entries,
        });

        let noise_bindings = [
            view(44, &base_view),
            view(45, &detail_view),
            bind::sampler(46, &noise_sampler),
            view(54, &slices_view),
        ];
        let mut bind_entries = atmosphere.entries().to_vec();
        bind_entries.extend(noise_bindings.clone());
        bind_entries.extend([
            view(47, &panorama_view),
            view(48, &scratch_view),
            view(49, &shadow_view),
        ]);
        let march_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud_march_bg"),
            layout: &pipelines.march_bgl,
            entries: &bind_entries,
        });
        let view = CloudView::new(
            device,
            ViewPipelines {
                march_bgl: pipelines.view_march_bgl,
                resolve_bgl: pipelines.view_resolve_bgl,
                slices: pipelines.slices.clone(),
                march: pipelines.view_march,
                resolve: pipelines.view_resolve,
            },
            atmosphere,
            CloudNoise {
                base: base_view,
                detail: detail_view,
                sampler: noise_sampler,
                slices: slices_view,
            },
            slices_bg.clone(),
            screen_depth,
            width,
            height,
            resolution,
        );
        Self {
            base_noise,
            panorama,
            panorama_view,
            scratch,
            shadow_view,
            slices_pipeline: pipelines.slices,
            slices_bg,
            panorama_pipeline: pipelines.panorama,
            shadow_pipeline: pipelines.shadow,
            march_bg,
            frame: Cell::new(0),
            was_active: Cell::new(false),
            last_march: Cell::new(None),
            evolution: Cell::new((f32::NAN, 0.0)),
            view,
        }
    }

    pub(crate) fn panorama_view(&self) -> &wgpu::TextureView {
        &self.panorama_view
    }

    pub(crate) fn shadow_view(&self) -> &wgpu::TextureView {
        &self.shadow_view
    }

    pub(crate) fn evolved(&self, rate: f32, seconds: f32) -> f64 {
        let (last, evolved) = self.evolution.get();
        let evolved = evolve(evolved, rate, seconds - last);
        self.evolution.set((seconds, evolved));
        evolved
    }

    pub(crate) fn frame_numbers(&self, active: bool) -> [f32; 2] {
        let first = active && !self.was_active.get();
        [self.frame.get() as f32, if first { 1.0 } else { 0.0 }]
    }

    pub(crate) fn run(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        active: bool,
        panorama_block: u32,
    ) {
        const MARCH_INTERVAL: f32 = 1.0 / 60.0;
        let now = self.evolution.get().0;
        let continuing = active && self.was_active.get();
        self.was_active.set(active);
        if !active {
            self.frame.set(0);
            return;
        }
        if continuing
            && self.last_march.get().is_some_and(|at| {
                let since = now - at;
                (0.0..MARCH_INTERVAL * 0.99).contains(&since)
                    || (since >= 0.0
                        && crate::render::gfx::paced::wait(
                            MARCH_INTERVAL,
                            since - MARCH_INTERVAL * 0.99,
                        ))
            })
        {
            return;
        }
        self.last_march.set(Some(now));
        self.frame.set(self.frame.get().wrapping_add(1));
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_march"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_march"),
            });
            pass.set_pipeline(&self.slices_pipeline);
            pass.set_bind_group(0, &self.slices_bg, &[]);
            pass.dispatch_workgroups(
                CLOUD_BASE_NOISE_SIZE.div_ceil(8),
                CLOUD_BASE_NOISE_SIZE.div_ceil(8),
                3,
            );
            pass.set_bind_group(0, &self.march_bg, &[]);
            pass.set_pipeline(&self.panorama_pipeline);
            let [pw, ph] = CLOUD_PANORAMA_SIZE;
            let block = if continuing {
                panorama_block.clamp(2, 4)
            } else {
                1
            };
            pass.dispatch_workgroups((pw / block).div_ceil(8), (ph / block).div_ceil(8), 1);
            pass.set_pipeline(&self.shadow_pipeline);
            pass.dispatch_workgroups(
                CLOUD_SHADOW_SIZE.div_ceil(8),
                CLOUD_SHADOW_SIZE.div_ceil(8),
                1,
            );
        }
        encoder.copy_texture_to_texture(
            self.scratch.as_image_copy(),
            self.panorama.as_image_copy(),
            self.panorama.size(),
        );
    }
}

struct CloudNoise {
    base: wgpu::TextureView,
    detail: wgpu::TextureView,
    sampler: wgpu::Sampler,
    slices: wgpu::TextureView,
}

/// Must match `CloudFrame` in `clouds.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct CloudFrameUniforms {
    ndc_to_ray: [[f32; 4]; 4],
    previous_ray_to_clip: [[f32; 4]; 4],
    movement: [f32; 4],
    rect: [f32; 4],
    depth: [f32; 4],
    frame: [f32; 4],
}

#[derive(Clone, Copy)]
struct PreviousView {
    ray_to_clip: Mat4,
    eye: Vec3,
    crept: f64,
    rect: [f32; 4],
}

pub(crate) struct CloudViewFrame {
    pub ndc_to_ray: Mat4,
    pub field_eye: Vec3,
    pub crept: f64,
    pub rect: [f32; 4],
    pub depth_terms: [f32; 2],
    pub steps: f32,
    pub sequence: bool,
    pub still_cycle: Option<u64>,
    pub keep: bool,
}

pub(crate) struct CloudView {
    uniform: wgpu::Buffer,
    march_bgl: wgpu::BindGroupLayout,
    resolve_bgl: wgpu::BindGroupLayout,
    slices_pipeline: wgpu::ComputePipeline,
    slices_bg: wgpu::BindGroup,
    march_pipeline: wgpu::ComputePipeline,
    resolve_pipeline: wgpu::ComputePipeline,
    atmosphere: AtmosphereBindings,
    noise: CloudNoise,
    fresh: wgpu::Texture,
    history: wgpu::Texture,
    history_view: wgpu::TextureView,
    scratch: wgpu::Texture,
    march_bg: wgpu::BindGroup,
    resolve_bg: wgpu::BindGroup,
    wanted: Cell<bool>,
    active: Cell<bool>,
    full: Cell<bool>,
    frame: Cell<u32>,
    keep: Cell<bool>,
    previous: Cell<Option<PreviousView>>,
    resolution: u32,
    size: [u32; 2],
    made: bool,
}

struct ViewPipelines {
    march_bgl: wgpu::BindGroupLayout,
    resolve_bgl: wgpu::BindGroupLayout,
    slices: wgpu::ComputePipeline,
    march: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
}

impl CloudView {
    fn new(
        device: &wgpu::Device,
        pipelines: ViewPipelines,
        atmosphere: &AtmosphereBindings,
        noise: CloudNoise,
        slices_bg: wgpu::BindGroup,
        screen_depth: &wgpu::TextureView,
        width: u32,
        height: u32,
        resolution: u32,
    ) -> Self {
        let uniform = buffers::uniform(
            device,
            "cloud_view_uniform",
            std::mem::size_of::<CloudFrameUniforms>() as u64,
        );
        let resolution = resolution.clamp(1, 2);
        let targets = ViewTargets::new(device, 1, 1, resolution);
        let (march_bg, resolve_bg) = view_bind_groups(
            device,
            &pipelines.march_bgl,
            &pipelines.resolve_bgl,
            &uniform,
            atmosphere,
            &noise,
            screen_depth,
            &targets,
        );
        Self {
            uniform,
            march_bgl: pipelines.march_bgl,
            resolve_bgl: pipelines.resolve_bgl,
            slices_pipeline: pipelines.slices,
            slices_bg,
            march_pipeline: pipelines.march,
            resolve_pipeline: pipelines.resolve,
            atmosphere: atmosphere.clone(),
            noise,
            fresh: targets.fresh,
            history_view: targets.history_view,
            history: targets.history,
            scratch: targets.scratch,
            march_bg,
            resolve_bg,
            wanted: Cell::new(false),
            active: Cell::new(false),
            full: Cell::new(true),
            keep: Cell::new(true),
            frame: Cell::new(0),
            previous: Cell::new(None),
            resolution,
            size: [width, height],
            made: false,
        }
    }

    pub(crate) fn texture_view(&self) -> &wgpu::TextureView {
        &self.history_view
    }

    pub(crate) fn resolution(&self) -> u32 {
        self.resolution
    }

    pub(crate) fn set_resolution(
        &mut self,
        device: &wgpu::Device,
        screen_depth: &wgpu::TextureView,
        width: u32,
        height: u32,
        resolution: u32,
    ) -> bool {
        let resolution = resolution.clamp(1, 2);
        if resolution == self.resolution {
            return false;
        }
        self.resolution = resolution;
        self.resize(device, screen_depth, width, height);
        self.made
    }

    pub(crate) fn make_wanted(
        &mut self,
        device: &wgpu::Device,
        screen_depth: &wgpu::TextureView,
    ) -> bool {
        if self.made || !self.wanted() {
            return false;
        }
        self.made = true;
        let [width, height] = self.size;
        self.resize(device, screen_depth, width, height);
        true
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        screen_depth: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.size = [width, height];
        let [width, height] = if self.made { self.size } else { [1, 1] };
        let targets = ViewTargets::new(device, width, height, self.resolution);
        let (march_bg, resolve_bg) = view_bind_groups(
            device,
            &self.march_bgl,
            &self.resolve_bgl,
            &self.uniform,
            &self.atmosphere,
            &self.noise,
            screen_depth,
            &targets,
        );
        self.march_bg = march_bg;
        self.resolve_bg = resolve_bg;
        self.fresh = targets.fresh;
        self.history = targets.history;
        self.history_view = targets.history_view;
        self.scratch = targets.scratch;
        self.previous.set(None);
    }

    pub(crate) fn set_wanted(&self, wanted: bool) {
        self.wanted.set(wanted);
    }

    pub(crate) fn wanted(&self) -> bool {
        self.wanted.get()
    }

    pub(crate) fn prepare(&self, queue: &wgpu::Queue, frame: Option<CloudViewFrame>) {
        let Some(frame) = frame else {
            self.active.set(false);
            self.previous.set(None);
            return;
        };
        self.active.set(true);
        self.keep.set(frame.keep);
        let counted = self.frame.get().wrapping_add(1);
        self.frame.set(counted);
        let eye = frame.field_eye * KM_PER_METRE;
        let drifting = self
            .previous
            .get()
            .is_some_and(|previous| previous.eye != eye || previous.crept != frame.crept);
        let still_cycle = frame.still_cycle.filter(|_| !drifting);
        let index = still_cycle.map_or(counted, |at| at as u32);
        let previous = self.previous.get().filter(|previous| {
            frame.sequence
                && previous.rect == frame.rect
                && previous.eye.distance(eye) < CLOUD_VIEW_JUMP_KM
        });
        let pattern = [[0.0, 0.0], [1.0, 1.0], [1.0, 0.0], [0.0, 1.0]][(index % 4) as usize];
        let uniforms = CloudFrameUniforms {
            ndc_to_ray: frame.ndc_to_ray.to_cols_array_2d(),
            previous_ray_to_clip: previous
                .map_or(Mat4::IDENTITY, |previous| previous.ray_to_clip)
                .to_cols_array_2d(),
            movement: previous.map_or([0.0; 4], |previous| {
                let marches = if still_cycle.is_some() {
                    0.0
                } else {
                    let crept = (frame.crept - previous.crept).abs() as f32;
                    let texel = pixel_angle(frame.ndc_to_ray, frame.rect) * self.resolution as f32;
                    steady_marches(crept, texel)
                };
                (eye - previous.eye).extend(marches).to_array()
            }),
            rect: frame.rect,
            depth: [
                frame.depth_terms[0],
                frame.depth_terms[1],
                frame.steps,
                self.resolution as f32,
            ],
            frame: [
                (index % 65_536) as f32,
                pattern[0],
                pattern[1],
                if previous.is_some() { 0.0 } else { 1.0 },
            ],
        };
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&uniforms));
        self.full.set(previous.is_none());
        self.previous.set(Some(PreviousView {
            ray_to_clip: frame.ndc_to_ray.inverse(),
            eye,
            crept: frame.crept,
            rect: frame.rect,
        }));
    }

    pub(crate) fn suspend(&self) {
        self.active.set(false);
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.active.get() {
            return;
        }
        let size = self.history.size();
        let groups = [size.width.div_ceil(8), size.height.div_ceil(8)];
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_view_slices"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_view_slices"),
            });
            pass.set_pipeline(&self.slices_pipeline);
            pass.set_bind_group(0, &self.slices_bg, &[]);
            pass.dispatch_workgroups(
                CLOUD_BASE_NOISE_SIZE.div_ceil(8),
                CLOUD_BASE_NOISE_SIZE.div_ceil(8),
                3,
            );
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_view_march"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_view_march"),
            });
            pass.set_pipeline(&self.march_pipeline);
            pass.set_bind_group(0, &self.march_bg, &[]);
            if self.full.get() {
                pass.dispatch_workgroups(groups[0], groups[1], 1);
            } else {
                pass.dispatch_workgroups(
                    size.width.div_ceil(2).div_ceil(8),
                    size.height.div_ceil(2).div_ceil(8),
                    1,
                );
            }
        }
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud_view_resolve"),
                timestamp_writes: crate::render::gpu_scopes::compute("cloud_view_resolve"),
            });
            pass.set_pipeline(&self.resolve_pipeline);
            pass.set_bind_group(0, &self.resolve_bg, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }
        if self.keep.get() {
            encoder.copy_texture_to_texture(
                self.scratch.as_image_copy(),
                self.history.as_image_copy(),
                size,
            );
        }
    }
}

fn pixel_angle(ndc_to_ray: Mat4, rect: [f32; 4]) -> f32 {
    let ray = |x| {
        ndc_to_ray
            .project_point3(Vec3::new(x, 0.0, 1.0))
            .normalize()
    };
    ray(0.0).distance(ray(2.0 / rect[2].max(1.0)))
}

fn steady_marches(crept: f32, angle: f32) -> f32 {
    2.0 * angle / (4.0 * crept).max(1e-9)
}

struct ViewTargets {
    fresh: wgpu::Texture,
    history: wgpu::Texture,
    history_view: wgpu::TextureView,
    scratch: wgpu::Texture,
}

impl ViewTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32, resolution: u32) -> Self {
        let table = |label, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: width.max(1).div_ceil(resolution),
                    height: height.max(1).div_ceil(resolution),
                    depth_or_array_layers: 2,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: VIEW_FORMAT,
                usage,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let fresh = table(
            "cloud_view_fresh",
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let history = table(
            "cloud_view",
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        let scratch = table(
            "cloud_view_scratch",
            wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        );
        Self {
            history_view: array_view(&history),
            fresh,
            history,
            scratch,
        }
    }
}

fn array_view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

fn view_bind_groups(
    device: &wgpu::Device,
    march_bgl: &wgpu::BindGroupLayout,
    resolve_bgl: &wgpu::BindGroupLayout,
    uniform: &wgpu::Buffer,
    atmosphere: &AtmosphereBindings,
    noise: &CloudNoise,
    screen_depth: &wgpu::TextureView,
    targets: &ViewTargets,
) -> (wgpu::BindGroup, wgpu::BindGroup) {
    let fresh = array_view(&targets.fresh);
    let scratch = array_view(&targets.scratch);
    let common = [bind::buffer(60, uniform), view(61, screen_depth)];
    let mut march = atmosphere.entries().to_vec();
    march.extend([
        view(44, &noise.base),
        view(45, &noise.detail),
        bind::sampler(46, &noise.sampler),
        view(54, &noise.slices),
    ]);
    march.extend(common.clone());
    march.push(view(62, &fresh));
    let mut resolve = atmosphere.entries().to_vec();
    resolve.extend(common);
    resolve.extend([
        view(63, &fresh),
        view(64, &targets.history_view),
        view(65, &scratch),
    ]);
    (
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud_view_march_bg"),
            layout: march_bgl,
            entries: &march,
        }),
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud_view_resolve_bg"),
            layout: resolve_bgl,
            entries: &resolve,
        }),
    )
}

fn compute_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    entry: &str,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry),
        layout: Some(layout),
        module: shader,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: pipeline_cache::current().as_ref(),
    })
}

pub(crate) struct CloudFrame {
    pub active: bool,
    pub altitude: f32,
    pub thickness: f32,
    pub cover: f32,
    pub density: f32,
    pub detail: f32,
    pub seed: i32,
    pub scale: f32,
    pub variation: f32,
    pub evolved: f64,
    pub color: glam::Vec3,
    pub drift: glam::Vec2,
    pub steps: f32,
    pub draw_distance: f32,
}

impl CloudFrame {
    pub(crate) fn field_eye(&self, eye: Vec3) -> Vec3 {
        eye + Vec3::new(self.drift.x, 0.0, self.drift.y)
    }

    pub(crate) fn crept(&self) -> f64 {
        self.evolved
            * CLOUD_MORPH_PER_SECOND
            * f64::from(CLOUD_COVERAGE_SCALE_KM * self.scale.clamp(0.1, 10.0))
    }

    pub(crate) fn apply(
        &self,
        block: &mut AtmosphereUniforms,
        camera: glam::Vec3,
        numbers: [f32; 2],
    ) {
        if !self.active {
            return;
        }
        block.cloud_layer = [
            (self.altitude * KM_PER_METRE).max(0.05),
            (self.thickness * KM_PER_METRE).max(0.05),
            self.cover.clamp(0.0, 1.0),
            self.density.clamp(0.0, 1.0) / 0.7,
        ];
        let scale = self.scale.clamp(0.1, 10.0);
        let shape_scale = CLOUD_BASE_SCALE_KM * scale.sqrt();
        let risen = self.evolved * CLOUD_RISE_PER_SECOND;
        block.cloud_shape = [
            self.detail.clamp(0.0, 1.0),
            1.0,
            1.0 / shape_scale,
            self.steps,
        ];
        let pattern = CloudPattern::of(self.seed);
        block.cloud_pattern = [
            pattern.offset.x,
            pattern.offset.y,
            pattern.turn.cos(),
            pattern.turn.sin(),
        ];
        block.cloud_motion = [
            1.0 / (CLOUD_COVERAGE_SCALE_KM * scale),
            self.variation.clamp(0.0, 1.0),
            (f64::from(pattern.slice) + self.evolved * CLOUD_MORPH_PER_SECOND).fract() as f32,
            risen.fract() as f32,
        ];
        let extent = (self.draw_distance * KM_PER_METRE * 2.2)
            .clamp(CLOUD_SHADOW_EXTENT_KM[0], CLOUD_SHADOW_EXTENT_KM[1]);
        block.cloud_color = self.color.extend(extent).to_array();
        let offset = (self.drift + glam::Vec2::new(camera.x, camera.z)) * KM_PER_METRE;
        let detail_risen = risen * f64::from(shape_scale / CLOUD_DETAIL_SCALE_KM);
        block.cloud_wind = [
            offset.x,
            detail_risen.rem_euclid(CLOUD_DETAIL_PERIOD) as f32,
            offset.y,
            0.3,
        ];
        let texel = extent / CLOUD_SHADOW_SIZE as f32;
        let centre = glam::Vec2::new(camera.x, camera.z) * KM_PER_METRE;
        let snap = (centre / texel).floor() * texel - centre;
        block.cloud_shadow = [snap.x, snap.y, numbers[0], numbers[1]];
    }
}

fn evolve(evolved: f64, rate: f32, elapsed: f32) -> f64 {
    let step = if elapsed.is_finite() {
        elapsed.clamp(0.0, 1.0)
    } else {
        0.0
    };
    evolved + f64::from(step * rate.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::gfx::Gfx;
    use crate::render::sky::volumetric_fog::tests::{evaluate, function};

    #[test]
    fn cloud_light_matches_monte_carlo_slab() {
        let Ok(gfx) = Gfx::new_offscreen(8, 8) else {
            return;
        };
        let clouds = wgsl!("clouds");
        let atmosphere = wgsl!("atmosphere_physical");
        let constants = &clouds[clouds.find("const CLOUD_DIFFUSE_GAIN").expect("declared")
            ..clouds
                .find("/// The light a cloud scatters")
                .expect("documented")];
        let cases: [(f32, f32, f32, bool, f32); 8] = [
            (30.0, 60.0, 30.0, true, 0.246),
            (30.0, 60.0, 30.0, false, 0.0254),
            (60.0, 35.0, 10.0, true, 0.161),
            (60.0, 35.0, 10.0, false, 0.0047),
            (8.0, 60.0, 30.0, true, 0.193),
            (8.0, 60.0, 30.0, false, 0.0867),
            (15.0, 80.0, 50.0, true, 0.251),
            (15.0, 80.0, 50.0, false, 0.0527),
        ];
        let rows = cases
            .iter()
            .map(|(tau, elevation, zenith, top, _)| {
                format!(
                    "vec4<f32>({tau:?}, {elevation:?}, {zenith:?}, {})",
                    if *top { 1.0 } else { 0.0 }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let values = evaluate(
            &gfx,
            &format!(
                "{}\n{}\n{constants}\n{}\n{}",
                function(atmosphere, "atmosphere_mie_phase"),
                function(clouds, "cloud_phase"),
                function(clouds, "cloud_scattering"),
                "fn slab(tau: f32, elevation: f32, zenith: f32, top: bool) -> f32 {
                    let e = radians(elevation);
                    let sun = vec3<f32>(cos(e), 0.0, sin(e));
                    let z = radians(zenith);
                    let out = vec3<f32>(0.0, sin(z), select(-cos(z), cos(z), top));
                    let ray = -out;
                    let phase = cloud_phase(dot(ray, sun));
                    var radiance = 0.0;
                    let step = 0.01;
                    for (var s = step * 0.5; s < 40.0; s += step) {
                        let along = s * abs(ray.z);
                        if along > tau { break; }
                        let depth = select(tau - along, along, top) / sin(e);
                        radiance += cloud_scattering(depth, phase) * exp(-s) * step;
                    }
                    return radiance;
                }",
            ),
            &format!(
                "let cases = array<vec4<f32>, {}>({rows});
                 for (var i = 0; i < {}; i += 1) {{
                     let c = cases[i];
                     out.values[i] = slab(c.x, c.y, c.z, c.w > 0.5);
                 }}",
                cases.len(),
                cases.len()
            ),
            cases.len(),
        );
        for ((tau, elevation, zenith, top, reference), value) in cases.iter().zip(&values) {
            let ratio = value / reference;
            let side = if *top { "top" } else { "base" };
            let band = if *top { 0.7..1.35 } else { 0.5..2.0 };
            assert!(
                band.contains(&ratio),
                "optical depth {tau}, sun {elevation}°, {side} at {zenith}°: {value} against {reference}"
            );
        }
    }

    #[test]
    fn cloud_noise_spans_range() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let Ok(gfx) = Gfx::new_offscreen(64, 64) else {
            eprintln!("skipping: no GPU");
            return;
        };
        let texture = &gfx.clouds.base_noise;
        let size = CLOUD_BASE_NOISE_SIZE;
        let buffer = gfx.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(size * size * size * 8),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 8),
                    rows_per_image: Some(size),
                },
            },
            texture.size(),
        );
        gfx.queue.submit(Some(encoder.finish()));
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let bytes = buffer
            .slice(..)
            .get_mapped_range()
            .expect("buffer readback must be mapped");
        let halves: Vec<f32> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| half::f16::from_le_bytes(*pair).to_f32())
            .collect();
        for channel in 0..4 {
            let mut values: Vec<f32> = halves.iter().skip(channel).step_by(4).copied().collect();
            values.sort_unstable_by(f32::total_cmp);
            let at = |q: f32| values[((values.len() - 1) as f32 * q) as usize];
            eprintln!(
                "channel {channel}: 5% {} 25% {} 50% {} 75% {} 95% {}",
                at(0.05),
                at(0.25),
                at(0.5),
                at(0.75),
                at(0.95)
            );
            assert!(
                at(0.95) - at(0.05) > 60.0 / 255.0,
                "channel {channel} is nearly flat"
            );
            if let Some(expected) = [0.67, 0.477].get(channel) {
                let mean = values.iter().sum::<f32>() / values.len() as f32;
                assert!(
                    (mean - expected).abs() < 0.01,
                    "channel {channel} averages {mean}; update CLOUD_NOISE_MEAN in clouds.wgsl"
                );
            }
        }
    }

    #[test]
    fn seeds_place_different_skies() {
        let a = CloudPattern::of(0);
        let b = CloudPattern::of(1);
        assert_ne!(a.offset, b.offset);
        assert_ne!(a.turn, b.turn);
    }

    #[test]
    fn evolution_ignores_clock_jumps() {
        assert_eq!(evolve(10.0, 2.0, 0.5), 11.0);
        assert_eq!(evolve(10.0, 2.0, 3600.0), 12.0, "a jump counts as a second");
        assert_eq!(evolve(10.0, 2.0, -5.0), 10.0, "a clock reset holds still");
        assert_eq!(
            evolve(10.0, 2.0, f32::NAN),
            10.0,
            "the first frame holds still"
        );
    }

    #[test]
    fn cloud_evolution_preserves_speed_after_days() {
        let start = 3.0 * 86_400.0;
        let evolved = (0..600).fold(start, |evolved, _| evolve(evolved, 1.0, 1.0 / 60.0));
        assert!(
            (evolved - start - 10.0).abs() < 1e-4,
            "600 frames at 60 Hz evolved {}",
            evolved - start
        );
    }

    fn shader_constant(name: &str) -> f32 {
        let source = wgsl!("clouds");
        let line = source
            .lines()
            .find(|line| line.starts_with(&format!("const {name}: f32 = ")))
            .unwrap_or_else(|| panic!("clouds.wgsl declares {name}"));
        line.rsplit(' ')
            .next()
            .and_then(|value| value.trim_end_matches(';').parse().ok())
            .unwrap_or_else(|| panic!("{line} is an f32 constant"))
    }

    #[test]
    fn detail_rise_wraps_on_whole_tiles() {
        assert_eq!(
            shader_constant("CLOUD_DETAIL_SCALE_KM"),
            CLOUD_DETAIL_SCALE_KM
        );
        let finer = f64::from(shader_constant("CLOUD_DETAIL_FINER"));
        for tiles in [CLOUD_DETAIL_PERIOD, CLOUD_DETAIL_PERIOD / finer] {
            assert!((tiles - tiles.round()).abs() < 1e-4, "{tiles} tiles");
        }
    }

    #[test]
    fn pixel_angle_of_90_degree_view() {
        use crate::render::depth::perspective_infinite_reverse_z;
        use crate::render::uniforms::sky_ray_matrix;
        let projection = perspective_infinite_reverse_z(90f32.to_radians(), 1.0, 0.1);
        let ndc_to_ray = Mat4::from_cols_array_2d(&sky_ray_matrix(projection));
        let angle = pixel_angle(ndc_to_ray, [0.0, 0.0, 1000.0, 1000.0]);
        let expected = (2.0f32 / 1000.0).atan();
        assert!((angle - expected).abs() < 1e-6, "{angle} rad");
    }

    #[test]
    fn steady_history_spans_two_texels_of_creep() {
        let marches = steady_marches(0.0025, 0.001) * 10.0;
        assert!((marches - 2.0).abs() < 1e-4, "{marches} marches");
    }

    #[test]
    fn moving_cable_leaves_no_cloud_streaks() {
        use crate::render::depth::perspective_reverse_z;
        use crate::render::geometry::mesh::{Geometry, GpuMesh};
        use crate::render::gui::GuiRenderData;
        use crate::render::particles::particle_batch::ParticleBatcher;
        use crate::render::sky::atmosphere::{AtmosphereFrame, CloudSettings};
        use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
        use crate::render::{buffers, effects};
        use bytemuck::Zeroable;

        if !crate::settings::current().profile().volumetric_clouds {
            eprintln!("skipping: this preset draws no volumetric clouds");
            return;
        }
        let sky_rows = |with_cable: bool| -> Option<Vec<[f32; 4]>> {
            let mut gfx = Gfx::new_offscreen(128, 64).ok()?;
            gfx.set_temporal_accumulation(true);
            gfx.set_atmosphere(AtmosphereFrame {
                physical: true,
                clouds: CloudSettings {
                    enabled: true,
                    cover: 0.5,
                    density: 0.7,
                    color: glam::Vec3::ONE,
                    wind: glam::Vec2::ZERO,
                    altitude: 1400.0,
                    thickness: 1120.0,
                    detail: 0.6,
                    seed: 0,
                    scale: 1.0,
                    variation: 0.5,
                    evolution: 0.0,
                },
                ..AtmosphereFrame::default()
            });
            let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
            let block = Geometry::new(&gfx, &vertices, &indices);
            let particles = ParticleBatcher::new(block.clone());
            let cable = GpuMesh::new(&gfx, block, None, [0.0, 0.0, 0.0, 1.0], [1.0; 2], false, 0);
            let eye = glam::Vec3::new(0.0, 0.56, 0.0);
            let view_proj = perspective_reverse_z(1.0, 2.0, 0.028, 280.0)
                * glam::camera::rh::view::look_to_mat4(
                    eye,
                    glam::Vec3::new(0.0, 0.6, -1.0),
                    glam::Vec3::Y,
                );
            let mut camera = CameraUniforms::zeroed();
            camera.view_proj = view_proj.to_cols_array_2d();
            camera.camera_pos = eye.extend(286.72).to_array();
            camera.ambient = [1.0, 1.0, 1.0, 0.0];
            camera.key_color = [1.0, 1.0, 1.0, 1.0];
            camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
            let sun = glam::Vec3::new(0.3, 0.5, -0.8).normalize();
            let sky = SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                sun_dir: sun.extend(1.0).to_array(),
                ..Default::default()
            };
            for frame in 0..96 {
                let sweep = frame as f32 - 12.0;
                let height = if (0.0..20.0).contains(&sweep) {
                    2.24 - sweep * 0.098
                } else {
                    -14.0
                };
                cable.write_model(
                    &gfx,
                    glam::Mat4::from_translation(glam::Vec3::new(0.0, height, -2.8))
                        * glam::Mat4::from_scale(glam::Vec3::new(56.0, 0.042, 0.042)),
                );
                gfx.write_frame_uniforms(&camera, &sky);
                let meshes: &[&GpuMesh] = if with_cable { &[&cable] } else { &[] };
                gfx.render(
                    meshes.iter().copied(),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame");
            }
            if !gfx.clouds.view.active.get() {
                eprintln!("skipping: the clouds in view were not marched");
                return None;
            }
            let size = gfx.clouds.view.scratch.size();
            let row_bytes = (size.width * 8).next_multiple_of(256);
            let readback = buffers::readback(
                &gfx.device,
                "cloud_view_readback",
                u64::from(row_bytes * size.height),
            );
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                gfx.clouds.view.scratch.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row_bytes),
                        rows_per_image: Some(size.height),
                    },
                },
                wgpu::Extent3d {
                    width: size.width,
                    height: size.height,
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit(Some(encoder.finish()));
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let bytes = readback
                .slice(..)
                .get_mapped_range()
                .expect("mapped readback")
                .to_vec();
            readback.unmap();
            Some(
                bytes
                    .chunks(row_bytes as usize)
                    .map(|row| {
                        let mut sum = [0.0; 4];
                        for texel in row[..size.width as usize * 8].as_chunks::<8>().0 {
                            for (channel, value) in sum.iter_mut().enumerate() {
                                *value += half::f16::from_le_bytes([
                                    texel[channel * 2],
                                    texel[channel * 2 + 1],
                                ])
                                .to_f32();
                            }
                        }
                        sum.map(|value| value / size.width as f32)
                    })
                    .collect(),
            )
        };
        let (Some(crossed), Some(clear)) = (sky_rows(true), sky_rows(false)) else {
            return;
        };
        let covered: f32 = clear.iter().map(|row| 1.0 - row[3]).sum::<f32>() / clear.len() as f32;
        assert!(covered > 0.1, "the view holds clouds: {covered}");
        let worst = crossed
            .iter()
            .zip(&clear)
            .map(|(crossed, clear)| (crossed[3] - clear[3]).abs())
            .fold(0.0_f32, f32::max);
        eprintln!("worst row of cloud cover after the cable: {worst:.4} (cover {covered:.3})");
        assert!(
            worst < 0.01,
            "a row the cable crossed differs by {worst:.4} in cloud cover"
        );
    }

    const BEHIND_CLOUDS: glam::Vec3 = glam::Vec3::new(0.3, 0.5, -0.8);

    fn cloudy_view(
        accumulates: bool,
        wind: glam::Vec2,
        sun: glam::Vec3,
    ) -> Option<(Gfx, impl FnMut(&mut Gfx, f32) -> Vec<u8>)> {
        use crate::render::depth::perspective_reverse_z;
        use crate::render::effects;
        use crate::render::gui::GuiRenderData;
        use crate::render::particles::particle_batch::ParticleBatcher;
        use crate::render::sky::atmosphere::{AtmosphereFrame, CloudSettings};
        use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
        use bytemuck::Zeroable;

        if !crate::settings::current().profile().volumetric_clouds {
            eprintln!("skipping: this preset draws no volumetric clouds");
            return None;
        }
        let gfx = Gfx::new_offscreen(128, 64).ok()?;
        gfx.set_temporal_accumulation(accumulates);
        gfx.set_atmosphere(AtmosphereFrame {
            physical: true,
            clouds: CloudSettings {
                enabled: true,
                cover: 0.5,
                density: 0.7,
                color: glam::Vec3::ONE,
                wind,
                altitude: 1400.0,
                thickness: 1120.0,
                detail: 0.6,
                seed: 0,
                scale: 1.0,
                variation: 0.5,
                evolution: 0.0,
            },
            ..AtmosphereFrame::default()
        });
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let particles = ParticleBatcher::new(crate::render::geometry::mesh::Geometry::new(
            &gfx, &vertices, &indices,
        ));
        let eye = glam::Vec3::new(0.0, 0.56, 0.0);
        let view_proj = perspective_reverse_z(1.0, 2.0, 0.028, 280.0)
            * glam::camera::rh::view::look_to_mat4(
                eye,
                glam::Vec3::new(0.0, 0.6, -1.0),
                glam::Vec3::Y,
            );
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.camera_pos = eye.extend(286.72).to_array();
        camera.ambient = [1.0, 1.0, 1.0, 0.0];
        camera.key_color = [1.0, 1.0, 1.0, 1.0];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        let mut sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            sun_dir: sun.normalize().extend(1.0).to_array(),
            ..Default::default()
        };
        let draw = move |gfx: &mut Gfx, seconds: f32| -> Vec<u8> {
            sky.settings[0] = if gfx.custom_environment.get() {
                2.0
            } else {
                0.0
            };
            sky.settings[3] = seconds;
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.render(
                std::iter::empty(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame")
            .expect("pixels")
        };
        Some((gfx, draw))
    }

    #[test]
    fn high_cloud_opacity_scales_sky_coverage() {
        use crate::render::depth::perspective_reverse_z;
        use crate::render::gui::GuiRenderData;
        use crate::render::particles::particle_batch::ParticleBatcher;
        use crate::render::sky::atmosphere::AtmosphereFrame;
        use crate::render::uniforms::{CameraUniforms, SkyUniforms, sky_ray_matrix};
        use bytemuck::Zeroable;

        const SIDE: u32 = 4;
        let mean_sky = |cover: f32, shown: f32| -> Option<[f32; 3]> {
            let mut gfx = Gfx::new_offscreen(64, 32).ok()?;
            gfx.set_atmosphere(AtmosphereFrame {
                physical: true,
                ..AtmosphereFrame::default()
            });
            let texel = half::f16::from_f32(shown).to_bits();
            let face = vec![texel; (SIDE * SIDE * 4) as usize];
            gfx.set_skybox_environment(SIDE, &vec![face; 6], false);
            let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
            let particles = ParticleBatcher::new(crate::render::geometry::mesh::Geometry::new(
                &gfx, &vertices, &indices,
            ));
            let eye = glam::Vec3::new(0.0, 0.56, 0.0);
            let view_proj = perspective_reverse_z(0.6, 2.0, 0.028, 280.0)
                * glam::camera::rh::view::look_to_mat4(
                    eye,
                    glam::Vec3::new(0.0, 1.0, -1.0),
                    glam::Vec3::Y,
                );
            let mut camera = CameraUniforms::zeroed();
            camera.view_proj = view_proj.to_cols_array_2d();
            camera.camera_pos = eye.extend(286.72).to_array();
            camera.key_color = [1.0, 1.0, 1.0, 1.0];
            camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
            let sky = SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                sun_dir: glam::Vec3::new(0.3, 0.6, 0.8)
                    .normalize()
                    .extend(1.0)
                    .to_array(),
                settings: [-1.0, 0.0, 1.0, 0.0],
                cloud_params: [0.0, 0.0, 0.0, 1.0],
                cloud_motion: [0.0, 0.0, 0.0, cover],
                ..Default::default()
            };
            gfx.write_frame_uniforms(&camera, &sky);
            let pixels = gfx
                .render(
                    std::iter::empty(),
                    None,
                    &particles,
                    &GuiRenderData::default(),
                    eye,
                    view_proj,
                    crate::render::effects::PostProcess::default(),
                    None,
                )
                .expect("offscreen frame")
                .expect("pixels");
            let pixels = pixels.as_chunks::<4>().0;
            Some([0, 1, 2].map(|channel| {
                pixels.iter().map(|p| f32::from(p[channel])).sum::<f32>() / pixels.len() as f32
            }))
        };
        let Some(clear) = mean_sky(0.0, 1.0) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        assert!(clear[2] > clear[0] + 30.0, "not a blue sky: {clear:?}");
        assert_eq!(mean_sky(1.0, 0.0).unwrap(), clear, "a clear picture");
        let [thin, whole] = [0.3, 1.0].map(|cover| mean_sky(cover, 0.9).unwrap());
        assert!(
            thin[0] > clear[0] + 8.0 && whole[0] > thin[0] + 8.0,
            "red under more cloud: {clear:?} {thin:?} {whole:?}"
        );
        assert!(
            whole[2] / whole[0] < clear[2] / clear[0] * 0.7,
            "the cloud is as blue as the sky: {clear:?} {whole:?}"
        );
    }

    #[test]
    fn volumetric_clouds_drift_over_skybox() {
        let Some((mut gfx, mut draw)) = cloudy_view(false, glam::Vec2::ZERO, BEHIND_CLOUDS) else {
            return;
        };
        const SIDE: u32 = 4;
        let red = [0.3, 0.0, 0.0, 1.0].map(|value| half::f16::from_f32(value).to_bits());
        let face = red.repeat((SIDE * SIDE) as usize);
        gfx.set_skybox_environment(SIDE, &vec![face; 6], true);
        let pixels = draw(&mut gfx, 0.0);
        let pixels = pixels.as_chunks::<4>().0;
        let share = |of: &dyn Fn(&[u8; 4]) -> bool| {
            pixels.iter().filter(|p| of(p)).count() as f32 / pixels.len() as f32
        };
        let cloud = share(&|[r, g, b, _]| *g > 60 && *b > 60 && r.abs_diff(*g) < 60);
        let picture = share(&|[r, g, b, _]| *r > 60 && *g < 20 && *b < 20);
        assert!(cloud > 0.1, "cloud over {cloud:.2} of the sky");
        assert!(picture > 0.1, "skybox over {picture:.2} of the sky");
    }

    #[test]
    fn skybox_overhead_lights_clouds() {
        let low_sky = |green: f32| -> Option<f32> {
            let (mut gfx, mut draw) = cloudy_view(false, glam::Vec2::ZERO, BEHIND_CLOUDS)?;
            const SIDE: u32 = 4;
            let face = |green: f32| {
                let texel =
                    [0.0, green, 0.0, 1.0].map(|value| half::f16::from_f32(value).to_bits());
                texel.repeat((SIDE * SIDE) as usize)
            };
            let mut faces = vec![face(0.0); 6];
            faces[2] = face(green);
            gfx.set_skybox_environment(SIDE, &faces, true);
            let pixels = draw(&mut gfx, 0.0);
            let low = &pixels.as_chunks::<4>().0[128 * 36..];
            let excess = |p: &[u8; 4]| f32::from(p[1]) - f32::from(p[0]);
            Some(low.iter().map(excess).sum::<f32>() / low.len() as f32)
        };
        let (Some(dark), Some(green)) = (low_sky(0.0), low_sky(1.0)) else {
            return;
        };
        assert!(
            green > dark + 5.0,
            "{green} under a green sky, {dark} under none"
        );
    }

    #[test]
    fn still_frame_includes_clouds() {
        let Some((mut kept, mut draw)) = cloudy_view(true, glam::Vec2::ZERO, BEHIND_CLOUDS) else {
            return;
        };
        let mean = |rgba: &[u8]| {
            let total: u32 = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]))
                .sum();
            total as f32 / (rgba.len() / 4) as f32
        };
        let drawn_on = mean(&draw(&mut kept, 0.0));
        if !kept.clouds.view.active.get() {
            eprintln!("skipping: the clouds in view were not marched");
            return;
        }
        let Some((mut still, mut draw)) = cloudy_view(false, glam::Vec2::ZERO, BEHIND_CLOUDS)
        else {
            return;
        };
        let once = mean(&draw(&mut still, 0.0));
        assert!(
            drawn_on > 60.0 && (once - drawn_on).abs() <= drawn_on * 0.1,
            "a still's sky averages {once:.1}, a kept view's {drawn_on:.1}"
        );
    }

    /// A still view of clouds, settled and held as Studio holds it, then
    /// drawn on as an edit elsewhere draws it: the clouds do not move.
    /// Their march turns its noise frame on frame, and a turn that did not
    /// come back round with the jitter left every cycle of it a little
    /// different, so taking in more frames stepped the settled clouds.
    #[test]
    fn unheld_frames_keep_settled_clouds() {
        let Some((mut gfx, mut draw)) = cloudy_view(true, glam::Vec2::ZERO, BEHIND_CLOUDS) else {
            return;
        };
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return;
        }
        gfx.set_temporal_hold(false);
        gfx.note_world_change(false);
        draw(&mut gfx, 0.0);
        while gfx.temporal_settling() {
            gfx.note_world_change(false);
            draw(&mut gfx, 0.0);
        }
        gfx.set_temporal_hold(true);
        gfx.note_world_change(false);
        let settled = draw(&mut gfx, 0.0);
        if !gfx.clouds.view.active.get() {
            eprintln!("skipping: the clouds in view were not marched");
            return;
        }

        gfx.set_temporal_hold(false);
        gfx.note_world_change(true);
        let mut frames = vec![draw(&mut gfx, 0.0)];
        while gfx.temporal_settling() {
            gfx.note_world_change(false);
            frames.push(draw(&mut gfx, 0.0));
        }
        gfx.set_temporal_hold(true);
        gfx.note_world_change(false);
        frames.push(draw(&mut gfx, 0.0));

        let pixels = settled.len() / 4;
        let mut stepped = vec![false; pixels];
        let mut furthest = 0_u8;
        for frame in &frames {
            for (index, (was, now)) in settled
                .as_chunks::<4>()
                .0
                .iter()
                .zip(frame.as_chunks::<4>().0)
                .enumerate()
            {
                let step = (0..3)
                    .map(|channel| was[channel].abs_diff(now[channel]))
                    .max()
                    .unwrap_or(0);
                furthest = furthest.max(step);
                stepped[index] |= step > 1;
            }
        }
        let stepped = stepped.iter().filter(|&&stepped| stepped).count();
        let held = frames.last().expect("a held frame");
        let differ = settled
            .as_chunks::<4>()
            .0
            .iter()
            .zip(held.as_chunks::<4>().0)
            .filter(|(was, now)| (0..3).any(|channel| was[channel].abs_diff(now[channel]) > 1))
            .count();
        eprintln!(
            "{} frames: {stepped} of {pixels} pixels stepped by more than a level, by up to \
             {furthest}; {differ} differ once held again",
            frames.len()
        );
        assert!(
            stepped * 1000 <= pixels,
            "the settled clouds move: {stepped} pixels step, by up to {furthest}"
        );
        assert!(
            differ * 1000 <= pixels,
            "the held clouds differ: {differ} pixels"
        );
    }

    #[test]
    fn drifting_clouds_do_not_shimmer() {
        const SETTLE: usize = 96;
        const VISIBLE_STEP: u8 = 6;
        let Some((mut gfx, mut draw)) =
            cloudy_view(true, glam::Vec2::new(0.01, 0.0), BEHIND_CLOUDS)
        else {
            return;
        };
        let mut frames = (0..SETTLE + 64).map(|frame| draw(&mut gfx, frame as f32 / 60.0));
        let first = frames.nth(SETTLE - 1).expect("a settled frame");
        let mut low = first.clone();
        let mut high = first;
        for frame in frames {
            for ((low, high), now) in low.iter_mut().zip(&mut high).zip(frame) {
                *low = now.min(*low);
                *high = now.max(*high);
            }
        }
        if !gfx.clouds.view.active.get() {
            eprintln!("skipping: the clouds in view were not marched");
            return;
        }
        let pixels = low.len() / 4;
        let flickering = low
            .as_chunks::<4>()
            .0
            .iter()
            .zip(high.as_chunks::<4>().0)
            .filter(|(low, high)| (0..3).any(|channel| high[channel] - low[channel] > VISIBLE_STEP))
            .count();
        eprintln!("{flickering} of {pixels} pixels flicker");
        assert!(
            flickering * 20 <= pixels,
            "{flickering} of {pixels} pixels flicker by more than {VISIBLE_STEP} levels"
        );
    }

    #[test]
    fn tall_cloud_shadow_preserves_clear_air() {
        use crate::render::buffers;

        let Some((mut gfx, mut draw)) = cloudy_view(true, glam::Vec2::ZERO, glam::Vec3::Y) else {
            return;
        };
        gfx.set_view_distance(100_000.0);
        draw(&mut gfx, 0.0);
        let shadow = gfx.clouds.shadow_view().texture();
        let size = CLOUD_SHADOW_SIZE as usize;
        let row_bytes = CLOUD_SHADOW_SIZE * 8;
        let readback = buffers::readback(
            &gfx.device,
            "cloud_shadow_readback",
            u64::from(row_bytes * CLOUD_SHADOW_SIZE),
        );
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            shadow.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row_bytes),
                    rows_per_image: None,
                },
            },
            shadow.size(),
        );
        gfx.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
        let columns: Vec<[f32; 2]> = readback
            .slice(..)
            .get_mapped_range()
            .expect("mapped readback")
            .as_chunks::<8>()
            .0
            .iter()
            .map(|texel| {
                [0, 4].map(|at| half::f16::from_le_bytes([texel[at], texel[at + 1]]).to_f32())
            })
            .collect();

        let beside_clear = |x: usize, y: usize| {
            (y - 2..=y + 2).any(|y| (x - 2..=x + 2).any(|x| columns[y * size + x][0] < 0.01))
        };
        let (mut tall, mut walls) = (0, 0);
        for y in 2..size - 2 {
            for x in 2..size - 2 {
                if columns[y * size + x][1] > 0.1 {
                    tall += 1;
                    walls += usize::from(beside_clear(x, y));
                }
            }
        }
        eprintln!("{walls} of {tall} tall columns stand beside clear air");
        assert!(tall > 1000, "the sky holds tall clouds: {tall} columns");
        assert!(
            walls * 300 <= tall,
            "{walls} of {tall} tall columns stand beside clear air"
        );
    }
}
