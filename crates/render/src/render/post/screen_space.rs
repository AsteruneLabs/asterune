use std::cell::{Cell, RefCell};
use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

use crate::render::depth::{DEPTH_CLEAR, DEPTH_FORMAT};
use crate::render::frame::passes::FrameContext;
use crate::render::geometry::bundle::WorldRenderBundle;
use crate::render::geometry::still_meshes::List;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
#[cfg(feature = "render-reflections")]
use crate::render::multisample::scene_multisampled;
use crate::render::multisample::{scene_sampled_shader_for, world_sample_count};
use crate::render::uniforms::CameraUniforms;
use crate::render::{bind, buffers};
use crate::{headset, settings};

const SCREEN_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;

const SCREEN_DEPTH_LEVELS: u32 = 6;

// Must match `shaders/screen_trace.wgsl`.
pub(crate) const SCREEN_DEPTH: u32 = 1;
pub(crate) const SCREEN_OCCLUSION: u32 = 2;
pub(crate) const SCREEN_INDIRECT: u32 = 4;
pub(crate) const SCREEN_CONTACT_SHADOWS: u32 = 8;
pub(crate) const SCREEN_REFLECTIONS: u32 = 16;
pub(crate) const FRAME_SOFT_SHADOWS: u32 = 32;
pub(crate) const FRAME_TRANSMISSION: u32 = 64;
pub(crate) const FRAME_TRIPLANAR: u32 = 128;
pub(crate) const FRAME_CLUSTERED_LIGHTS: u32 = 4096;
pub(crate) const FRAME_SOFT_SUN_SHADOWS: u32 = 16384;
pub(crate) const SCREEN_CLOUDS: u32 = 8192;
#[cfg_attr(not(feature = "render-reflections"), allow(dead_code))]
pub(crate) const SCREEN_PROBES: u32 = 32768;
pub(crate) const SCREEN_GI: u32 = 65536;
pub(crate) const FRAME_POINT_SHADOWS: u32 = 1 << 17;
pub(crate) const FRAME_PROJECTED_SHADOWS: u32 = 1 << 18;
pub(crate) const FRAME_LIGHT_TREE: u32 = 1 << 19;

#[cfg_attr(not(feature = "render-reflections"), allow(dead_code))]
pub(super) const REFLECTION_FADE: [f32; 2] = [0.4, 0.75];

#[cfg_attr(not(feature = "render-reflections"), allow(dead_code))]
pub(super) const REFLECTION_THICKNESS: [f32; 2] = [0.168, 0.01];

pub(super) const SCREEN_LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const SCREEN_LIGHT_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

const OCCLUSION_RADIUS: f32 = 0.84;
const OCCLUSION_THICKNESS: f32 = 0.28;

pub(crate) const SCREEN_SURFACE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Uint;

#[cfg(feature = "render-reflections")]
pub(crate) const SCREEN_REFLECTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const CONTACT_SHADOW_REACH: f32 = 0.42;
const CONTACT_SHADOW_THICKNESS: f32 = 0.098;

fn lighting_size(width: u32, height: u32) -> [u32; 2] {
    [width.max(1).div_ceil(2), height.max(1).div_ceil(2)]
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct ScreenSpaceFrame {
    pub flags: u32,
    pub contact_steps: u32,
    pub occlusion_slices: u32,
    pub occlusion_steps: u32,
    pub reflection_steps: u32,
    pub reflection_refinement: u32,
    pub reflection_scale: u32,
    pub reflection_rays: u32,
    pub reflection_world_fallback: bool,
    pub early_depth: bool,
}

impl ScreenSpaceFrame {
    pub(crate) fn has(self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    pub(crate) fn wants_depth(self) -> bool {
        self.has(SCREEN_DEPTH)
    }

    pub(crate) fn draws_prepass(self) -> bool {
        self.wants_depth() || self.early_depth
    }

    fn uniform(self) -> [f32; 4] {
        [
            self.flags as f32,
            CONTACT_SHADOW_REACH,
            CONTACT_SHADOW_THICKNESS,
            self.contact_steps as f32,
        ]
    }
}

fn projection_depth_terms(view_proj: Mat4) -> Option<[f32; 2]> {
    let z_row = view_proj.row(2);
    let w_row = view_proj.row(3);
    let axis = w_row.truncate();
    let length_squared = axis.length_squared();
    if length_squared < 1e-12 {
        return None;
    }
    let p22 = -z_row.truncate().dot(axis) / length_squared;
    let p32 = z_row.w + p22 * w_row.w;
    (p32.abs() > 1e-9).then_some([p22, p32])
}

/// `screen_lighting.wgsl`'s parameters. Must match `ScreenLightingParams`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct ScreenLightingParams {
    ndc_to_world: [[f32; 4]; 4],
    history_view_proj: [[f32; 4]; 4],
    right: [f32; 4],
    up: [f32; 4],
    shape: [f32; 4],
    gather: [f32; 4],
    history: [f32; 4],
}

pub(crate) struct SceneTargets<'a> {
    pub depth: &'a wgpu::TextureView,
    pub color: &'a wgpu::TextureView,
    pub surface: &'a wgpu::TextureView,
    #[cfg(feature = "render-reflections")]
    pub reflection: &'a wgpu::TextureView,
    #[cfg(feature = "render-reflections")]
    pub adapted: [&'a wgpu::TextureView; 2],
}

struct Cover {
    frame: Cell<[u32; 2]>,
    history: Cell<[u32; 2]>,
}

impl Cover {
    fn new(size: [u32; 2]) -> Self {
        Self {
            frame: Cell::new(size),
            history: Cell::new([0; 2]),
        }
    }

    fn take(&self, [x, y, width, height]: [f32; 4], size: [u32; 2], keeps: bool) -> bool {
        let end = [x + width, y + height].map(|end| end.ceil().max(0.0) as u32);
        let cover =
            std::array::from_fn(|axis| (end[axis] + 32 + size[axis].div_ceil(32)).min(size[axis]));
        self.frame.set(cover);
        let history = self.history.get();
        if keeps {
            self.history.set(cover);
        }
        (0..2).all(|axis| end[axis].min(size[axis]) <= history[axis])
    }
}

pub(crate) struct ScreenSpace {
    pub(crate) depth_view: wgpu::TextureView,
    pub(crate) light_view: wgpu::TextureView,
    pub(crate) gi_light_view: wgpu::TextureView,
    pub(crate) gi_dir_view: wgpu::TextureView,
    gather_pipeline: wgpu::ComputePipeline,
    gather_layout: wgpu::BindGroupLayout,
    gather_bind_group: wgpu::BindGroup,
    accumulate_pipeline: wgpu::ComputePipeline,
    accumulate_layout: wgpu::BindGroupLayout,
    accumulate_bind_groups: [wgpu::BindGroup; 2],
    denoise_pipeline: wgpu::ComputePipeline,
    denoise_layout: wgpu::BindGroupLayout,
    denoise_bind_groups: [wgpu::BindGroup; 2],
    motion_tiles_pipeline: wgpu::ComputePipeline,
    motion_tiles_layout: wgpu::BindGroupLayout,
    motion_tiles_view: wgpu::TextureView,
    motion_tiles_size: [u32; 2],
    motion_cache: RefCell<Option<(wgpu::TextureView, wgpu::BindGroup, wgpu::BindGroup)>>,
    gi_pipeline: wgpu::ComputePipeline,
    gi_camera_layout: wgpu::BindGroupLayout,
    gi_camera_bind_group: Option<wgpu::BindGroup>,
    gi_output_layout: wgpu::BindGroupLayout,
    gi_output_bind_group: wgpu::BindGroup,
    motion_layout: wgpu::BindGroupLayout,
    light_history: LightHistory,
    pub(crate) light_history_valid: Cell<bool>,
    history_view_proj: Cell<Option<Mat4>>,
    history_jitter: Cell<glam::Vec2>,
    params: wgpu::Buffer,
    pub(crate) history_valid: Cell<bool>,
    copy_pipeline: wgpu::ComputePipeline,
    copy4_pipeline: wgpu::ComputePipeline,
    reduce_pipeline: wgpu::ComputePipeline,
    copy_bind_group: wgpu::BindGroup,
    copy_fused: bool,
    reduce_bind_groups: Vec<(wgpu::BindGroup, [u32; 2])>,
    size: [u32; 2],
    light_size: [u32; 2],
    cover: Cover,
    pub(crate) frame: Cell<ScreenSpaceFrame>,
    #[cfg(feature = "render-reflections")]
    pub(crate) reflections: super::reflections::Reflections,
    pub(crate) probes: crate::render::post::screen_probes::ScreenProbes,
}

impl ScreenSpace {
    #[cfg(feature = "render-reflections")]
    pub(crate) fn size(&self) -> [u32; 2] {
        self.size
    }

    #[cfg(feature = "render-reflections")]
    pub(crate) fn covered(&self) -> [u32; 2] {
        self.cover.frame.get()
    }

    fn light_groups(&self) -> [u32; 2] {
        let cover = self.cover.frame.get();
        std::array::from_fn(|axis| {
            (cover[axis] * self.light_size[axis])
                .div_ceil(self.size[axis].max(1))
                .div_ceil(8)
        })
    }

    pub(crate) fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        scene: SceneTargets<'_>,
        width: u32,
        height: u32,
    ) -> Self {
        let (scene_depth, scene_color) = (scene.depth, scene.color);
        let targets = ScreenTargets::new(device, width, height, headset::active());
        let ([shader, gather_shader, motion_tiles_shader, gi_shader], probes, reflections) =
            asterune_platform::thread::scope(|scope| {
                use pipeline_cache::{join, spawn};
                let scene = &scene;
                #[cfg(feature = "render-reflections")]
                let depth_view = &targets.depth_view;
                let probes = spawn(scope, move || {
                    crate::render::post::screen_probes::ScreenProbes::new(
                        device,
                        camera_bgl,
                        scene.surface,
                        width,
                        height,
                    )
                });
                #[cfg(feature = "render-reflections")]
                let reflections = spawn(scope, move || {
                    super::reflections::Reflections::new(
                        device, camera_bgl, scene, depth_view, width, height,
                    )
                });
                #[cfg(not(feature = "render-reflections"))]
                let reflections = spawn(scope, || ());
                let modules = pipeline_cache::shader_modules(
                    device,
                    [
                        (
                            "depth_pyramid_shader",
                            scene_sampled_shader_for(wgsl!("depth_pyramid"), world_sample_count())
                                .into(),
                        ),
                        (
                            "screen_lighting_shader",
                            wgsl_join!(
                                wgsl!("camera_uniforms"),
                                wgsl!("screen_trace"),
                                wgsl!("screen_lighting"),
                            )
                            .into(),
                        ),
                        ("motion_tiles_shader", wgsl!("motion_tiles").into()),
                        (
                            "gi_screen_shader",
                            wgsl_join!(
                                wgsl!("camera_uniforms"),
                                wgsl!("screen_trace"),
                                wgsl!("gi_common"),
                                wgsl!("gi_gather"),
                                wgsl!("gi_screen"),
                            )
                            .into(),
                        ),
                    ],
                );
                (modules, join(probes), join(reflections))
            });
        #[cfg(not(feature = "render-reflections"))]
        let () = reflections;
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let storage =
            |binding, format| layout::storage_texture(binding, wgpu::ShaderStages::COMPUTE, format);
        let gather_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_lighting_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::texture(1, wgpu::ShaderStages::COMPUTE).unfilterable(),
                storage(2, SCREEN_LIGHT_FORMAT),
                storage(3, wgpu::TextureFormat::R32Uint),
            ],
        });
        let gather_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("screen_lighting_gather"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("screen_lighting_layout"),
                        bind_group_layouts: &[Some(camera_bgl), Some(&gather_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &gather_shader,
                entry_point: Some("gather"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let accumulate_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_light_accumulate_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::texture(4, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(5, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(6, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(7, wgpu::ShaderStages::COMPUTE).uint(),
                storage(8, SCREEN_LIGHT_FORMAT),
                storage(9, SCREEN_LIGHT_DEPTH_FORMAT),
            ],
        });
        let motion_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_light_motion_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(1, wgpu::ShaderStages::COMPUTE).unfilterable(),
            ],
        });
        let motion_tiles_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("screen_motion_tiles_bgl"),
                entries: &[
                    layout::texture(0, wgpu::ShaderStages::COMPUTE).unfilterable(),
                    storage(1, SCREEN_LIGHT_FORMAT),
                ],
            });
        let motion_tiles_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("screen_motion_tiles"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("screen_motion_tiles_layout"),
                        bind_group_layouts: &[Some(&motion_tiles_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &motion_tiles_shader,
                entry_point: Some("reduce_motion"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let accumulate_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("screen_light_accumulate"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("screen_light_accumulate_layout"),
                        bind_group_layouts: &[
                            Some(camera_bgl),
                            Some(&accumulate_layout),
                            Some(&motion_layout),
                        ],
                        immediate_size: 0,
                    }),
                ),
                module: &gather_shader,
                entry_point: Some("accumulate"),
                compilation_options: crate::render::builtin_shaders::writes_before_reading(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let denoise_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_light_denoise_bgl"),
            entries: &[
                layout::texture(4, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::texture(5, wgpu::ShaderStages::COMPUTE).uint(),
                layout::texture(7, wgpu::ShaderStages::COMPUTE).uint(),
                storage(8, SCREEN_LIGHT_FORMAT),
            ],
        });
        let denoise_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("screen_light_denoise"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("screen_light_denoise_layout"),
                        bind_group_layouts: &[None, Some(&denoise_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &gather_shader,
                entry_point: Some("denoise"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let gi_camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi_screen_camera_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::sampler(4, wgpu::ShaderStages::COMPUTE),
                layout::texture(39, wgpu::ShaderStages::COMPUTE).unfilterable(),
                layout::uniform(66, wgpu::ShaderStages::COMPUTE),
                layout::texture(67, wgpu::ShaderStages::COMPUTE),
                layout::texture(68, wgpu::ShaderStages::COMPUTE),
                layout::storage(69, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let gi_output_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("gi_screen_output_bgl"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                storage(1, SCREEN_LIGHT_FORMAT),
                storage(2, wgpu::TextureFormat::Rgba8Unorm).array(),
            ],
        });
        let gi_pipeline = || {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("gi_screen_gather"),
                layout: Some(
                    &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                        label: Some("gi_screen_layout"),
                        bind_group_layouts: &[Some(&gi_camera_layout), Some(&gi_output_layout)],
                        immediate_size: 0,
                    }),
                ),
                module: &gi_shader,
                entry_point: Some("gather_gi"),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let [
            copy_pipeline,
            copy4_pipeline,
            reduce_pipeline,
            gather_pipeline,
            motion_tiles_pipeline,
            accumulate_pipeline,
            denoise_pipeline,
            gi_pipeline,
        ] = pipeline_cache::compute_pipelines([
            &|| compute("copy_depth"),
            &|| compute("copy_depth_4"),
            &|| compute("reduce"),
            &gather_pipeline,
            &motion_tiles_pipeline,
            &accumulate_pipeline,
            &denoise_pipeline,
            &gi_pipeline,
        ]);
        let (copy_bind_group, copy_fused, reduce_bind_groups) = targets.pyramid_bind_groups(
            device,
            &copy_pipeline,
            &copy4_pipeline,
            &reduce_pipeline,
            scene_depth,
        );
        let params = buffers::uniform(
            device,
            "screen_lighting_params",
            std::mem::size_of::<ScreenLightingParams>() as u64,
        );
        let (gather_bind_group, accumulate_bind_groups, denoise_bind_groups) = targets
            .lighting_bind_groups(
                device,
                &gather_layout,
                &accumulate_layout,
                &denoise_layout,
                &params,
                scene_color,
            );
        let gi_output_bind_group = targets.gi_output_bind_group(device, &gi_output_layout, &params);
        Self {
            probes,
            #[cfg(feature = "render-reflections")]
            reflections,
            depth_view: targets.depth_view,
            light_view: targets.light_view,
            gi_light_view: targets.gi_light_view,
            gi_dir_view: targets.gi_dir_view,
            gather_pipeline,
            gather_layout,
            gather_bind_group,
            accumulate_pipeline,
            accumulate_layout,
            accumulate_bind_groups,
            denoise_pipeline,
            denoise_layout,
            denoise_bind_groups,
            motion_tiles_pipeline,
            motion_tiles_layout,
            motion_tiles_view: targets.motion_tiles_view,
            motion_tiles_size: targets.motion_tiles_size,
            motion_cache: RefCell::new(None),
            gi_pipeline,
            gi_camera_layout,
            gi_camera_bind_group: None,
            gi_output_layout,
            gi_output_bind_group,
            motion_layout,
            light_history: targets.light_history,
            light_history_valid: Cell::new(false),
            history_view_proj: Cell::new(None),
            history_jitter: Cell::new(glam::Vec2::ZERO),
            params,
            history_valid: Cell::new(false),
            copy_pipeline,
            copy4_pipeline,
            reduce_pipeline,
            copy_bind_group,
            copy_fused,
            reduce_bind_groups,
            size: [width.max(1), height.max(1)],
            light_size: targets.light_size,
            cover: Cover::new([width.max(1), height.max(1)]),
            frame: Cell::new(ScreenSpaceFrame::default()),
        }
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        scene: SceneTargets<'_>,
        width: u32,
        height: u32,
        headset: bool,
    ) {
        let (scene_depth, scene_color) = (scene.depth, scene.color);
        let targets = ScreenTargets::new(device, width, height, headset);
        let (copy_bind_group, copy_fused, reduce_bind_groups) = targets.pyramid_bind_groups(
            device,
            &self.copy_pipeline,
            &self.copy4_pipeline,
            &self.reduce_pipeline,
            scene_depth,
        );
        let (gather_bind_group, accumulate_bind_groups, denoise_bind_groups) = targets
            .lighting_bind_groups(
                device,
                &self.gather_layout,
                &self.accumulate_layout,
                &self.denoise_layout,
                &self.params,
                scene_color,
            );
        self.gi_output_bind_group =
            targets.gi_output_bind_group(device, &self.gi_output_layout, &self.params);
        self.gather_bind_group = gather_bind_group;
        self.accumulate_bind_groups = accumulate_bind_groups;
        self.denoise_bind_groups = denoise_bind_groups;
        self.motion_tiles_view = targets.motion_tiles_view;
        self.motion_tiles_size = targets.motion_tiles_size;
        *self.motion_cache.get_mut() = None;
        #[cfg(feature = "render-reflections")]
        self.reflections
            .resize(device, &scene, &targets.depth_view, width, height);
        self.probes.resize(device, scene.surface, width, height);
        self.history_valid.set(false);
        self.light_history_valid.set(false);
        self.light_history = targets.light_history;
        self.light_view = targets.light_view;
        self.gi_light_view = targets.gi_light_view;
        self.gi_dir_view = targets.gi_dir_view;
        self.depth_view = targets.depth_view;
        self.gi_camera_bind_group = None;
        self.copy_bind_group = copy_bind_group;
        self.copy_fused = copy_fused;
        self.reduce_bind_groups = reduce_bind_groups;
        self.size = [width.max(1), height.max(1)];
        self.light_size = targets.light_size;
        self.cover = Cover::new(self.size);
    }

    pub(crate) fn rebind_gi(
        &mut self,
        device: &wgpu::Device,
        camera_buf: &wgpu::Buffer,
        gi: &crate::render::lighting::dynamic_gi::GiBindings,
        environment_sampler: &wgpu::Sampler,
    ) {
        self.gi_camera_bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_screen_camera_bg"),
            layout: &self.gi_camera_layout,
            entries: &[
                bind::buffer(0, camera_buf),
                bind::sampler(4, environment_sampler),
                bind::view(39, &self.depth_view),
                bind::buffer(66, &gi.uniform),
                bind::view(67, &gi.irradiance),
                bind::view(68, &gi.visibility),
                bind::buffer(69, &gi.states),
            ],
        }));
    }

    fn gather_gi(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(camera_bg) = &self.gi_camera_bind_group else {
            return;
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi_screen_gather"),
            timestamp_writes: crate::render::gpu_scopes::compute("gi_screen_gather"),
        });
        pass.set_pipeline(&self.gi_pipeline);
        pass.set_bind_group(0, camera_bg, &[]);
        pass.set_bind_group(1, &self.gi_output_bind_group, &[]);
        let groups = self.light_groups();
        pass.dispatch_workgroups(groups[0], groups[1], 1);
    }

    fn gather_light(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        camera: &wgpu::BindGroup,
        motion: &wgpu::TextureView,
        keep_history: bool,
    ) {
        let mut cache = self.motion_cache.borrow_mut();
        if cache.as_ref().is_none_or(|(view, _, _)| view != motion) {
            let reduce_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen_motion_tiles_bg"),
                layout: &self.motion_tiles_layout,
                entries: &[
                    bind::view(0, motion),
                    bind::view(1, &self.motion_tiles_view),
                ],
            });
            let sample_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen_light_motion_bg"),
                layout: &self.motion_layout,
                entries: &[
                    bind::view(0, motion),
                    bind::view(1, &self.motion_tiles_view),
                ],
            });
            *cache = Some((motion.clone(), reduce_bg, sample_bg));
        }
        let (_, reduce_bg, motion_bg) = cache.as_ref().expect("populated above");
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("screen_lighting"),
            timestamp_writes: crate::render::gpu_scopes::compute("screen_lighting"),
        });
        let groups = self.light_groups();
        pass.set_pipeline(&self.gather_pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.gather_bind_group, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
        drop(pass);
        let slot = self.light_history.slot.get();
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("screen_lighting_accumulate"),
            timestamp_writes: crate::render::gpu_scopes::compute("screen_lighting_accumulate"),
        });
        pass.set_pipeline(&self.motion_tiles_pipeline);
        pass.set_bind_group(0, reduce_bg, &[]);
        pass.dispatch_workgroups(self.motion_tiles_size[0], self.motion_tiles_size[1], 1);
        pass.set_pipeline(&self.accumulate_pipeline);
        pass.set_bind_group(0, camera, &[]);
        pass.set_bind_group(1, &self.accumulate_bind_groups[slot], &[]);
        pass.set_bind_group(2, motion_bg, &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
        drop(pass);
        let history = &self.light_history;
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("screen_lighting_denoise"),
            timestamp_writes: crate::render::gpu_scopes::compute("screen_lighting_denoise"),
        });
        pass.set_pipeline(&self.denoise_pipeline);
        pass.set_bind_group(1, &self.denoise_bind_groups[slot], &[]);
        pass.dispatch_workgroups(groups[0], groups[1], 1);
        drop(pass);
        if keep_history {
            history.slot.set(1 - slot);
        }
    }

    fn build_pyramid(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("depth_pyramid"),
            timestamp_writes: crate::render::gpu_scopes::compute("depth_pyramid"),
        });
        if self.copy_fused {
            pass.set_pipeline(&self.copy4_pipeline);
            pass.set_bind_group(0, &self.copy_bind_group, &[]);
            pass.dispatch_workgroups(self.size[0].div_ceil(16), self.size[1].div_ceil(16), 1);
        } else {
            pass.set_pipeline(&self.copy_pipeline);
            pass.set_bind_group(0, &self.copy_bind_group, &[]);
            pass.dispatch_workgroups(self.size[0].div_ceil(8), self.size[1].div_ceil(8), 1);
        }
        if !self.reduce_bind_groups.is_empty() {
            pass.set_pipeline(&self.reduce_pipeline);
            for (bind_group, [width, height]) in &self.reduce_bind_groups {
                pass.set_bind_group(0, bind_group, &[]);
                pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
            }
        }
    }
}

struct LightHistory {
    #[cfg(test)]
    light: wgpu::Texture,
    light_history_views: [wgpu::TextureView; 2],
    depth_history_views: [wgpu::TextureView; 2],
    slot: Cell<usize>,
}

struct ScreenTargets {
    depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
    noisy_view: wgpu::TextureView,
    edges_view: wgpu::TextureView,
    light_view: wgpu::TextureView,
    gi_light_view: wgpu::TextureView,
    gi_dir_view: wgpu::TextureView,
    motion_tiles_view: wgpu::TextureView,
    motion_tiles_size: [u32; 2],
    light_history: LightHistory,
    width: u32,
    height: u32,
    light_size: [u32; 2],
}

impl ScreenTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32, headset: bool) -> Self {
        let (width, height) = (width.max(1), height.max(1));
        let light_size = lighting_size(width, height);
        let levels = if headset {
            1
        } else {
            SCREEN_DEPTH_LEVELS.min(width.max(height).ilog2() + 1)
        };
        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screen_depth_pyramid"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCREEN_DEPTH_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth_view = depth_texture.create_view(&Default::default());
        let texture = |label, format, [width, height]: [u32; 2], copies: bool| {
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
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | if copies {
                        wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST
                    } else {
                        wgpu::TextureUsages::empty()
                    },
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let target = |label, format, size| {
            texture(label, format, size, false).create_view(&Default::default())
        };
        let light = texture("screen_light", SCREEN_LIGHT_FORMAT, light_size, true);
        let light_history = [
            texture(
                "screen_light_history_a",
                SCREEN_LIGHT_FORMAT,
                light_size,
                false,
            ),
            texture(
                "screen_light_history_b",
                SCREEN_LIGHT_FORMAT,
                light_size,
                false,
            ),
        ];
        let depth_history = [
            texture(
                "screen_light_depth_a",
                SCREEN_LIGHT_DEPTH_FORMAT,
                light_size,
                false,
            ),
            texture(
                "screen_light_depth_b",
                SCREEN_LIGHT_DEPTH_FORMAT,
                light_size,
                false,
            ),
        ];
        let motion_tiles_size = [width.div_ceil(32), height.div_ceil(32)];
        let motion_tiles_view = target(
            "screen_motion_tiles",
            SCREEN_LIGHT_FORMAT,
            motion_tiles_size,
        );
        let gi_dir_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("screen_gi_dir"),
                size: wgpu::Extent3d {
                    width: light_size[0],
                    height: light_size[1],
                    depth_or_array_layers: 4,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        Self {
            depth_texture,
            depth_view,
            noisy_view: target("screen_light_noisy", SCREEN_LIGHT_FORMAT, light_size),
            edges_view: target(
                "screen_light_edges",
                wgpu::TextureFormat::R32Uint,
                light_size,
            ),
            light_view: light.create_view(&Default::default()),
            gi_light_view: target("screen_gi_light", SCREEN_LIGHT_FORMAT, light_size),
            gi_dir_view,
            motion_tiles_view,
            motion_tiles_size,
            light_history: LightHistory {
                light_history_views: [
                    light_history[0].create_view(&Default::default()),
                    light_history[1].create_view(&Default::default()),
                ],
                depth_history_views: [
                    depth_history[0].create_view(&Default::default()),
                    depth_history[1].create_view(&Default::default()),
                ],
                #[cfg(test)]
                light,
                slot: Cell::new(0),
            },
            width,
            height,
            light_size,
        }
    }

    fn lighting_bind_groups(
        &self,
        device: &wgpu::Device,
        gather_layout: &wgpu::BindGroupLayout,
        accumulate_layout: &wgpu::BindGroupLayout,
        denoise_layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        scene_color: &wgpu::TextureView,
    ) -> (wgpu::BindGroup, [wgpu::BindGroup; 2], [wgpu::BindGroup; 2]) {
        let view = wgpu::BindingResource::TextureView;
        let gather = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen_lighting_bg"),
            layout: gather_layout,
            entries: &[
                bind::buffer(0, params),
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: view(scene_color),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: view(&self.noisy_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: view(&self.edges_view),
                },
            ],
        });
        let history = &self.light_history;
        let accumulate = [0usize, 1].map(|slot| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen_light_accumulate_bg"),
                layout: accumulate_layout,
                entries: &[
                    bind::buffer(0, params),
                    bind::view(4, &self.noisy_view),
                    bind::view(5, &self.edges_view),
                    bind::view(6, &history.light_history_views[1 - slot]),
                    bind::view(7, &history.depth_history_views[1 - slot]),
                    bind::view(8, &history.light_history_views[slot]),
                    bind::view(9, &history.depth_history_views[slot]),
                ],
            })
        });
        let denoise = [0usize, 1].map(|slot| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen_light_denoise_bg"),
                layout: denoise_layout,
                entries: &[
                    bind::view(4, &history.light_history_views[slot]),
                    bind::view(5, &self.edges_view),
                    bind::view(7, &history.depth_history_views[slot]),
                    bind::view(8, &self.light_view),
                ],
            })
        });
        (gather, accumulate, denoise)
    }

    fn gi_output_bind_group(
        &self,
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_screen_output_bg"),
            layout,
            entries: &[
                bind::buffer(0, params),
                bind::view(1, &self.gi_light_view),
                bind::view(2, &self.gi_dir_view),
            ],
        })
    }

    fn level_view(&self, level: u32) -> wgpu::TextureView {
        self.depth_texture
            .create_view(&wgpu::TextureViewDescriptor {
                label: Some("screen_depth_level"),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
    }

    fn pyramid_bind_groups(
        &self,
        device: &wgpu::Device,
        copy: &wgpu::ComputePipeline,
        copy4: &wgpu::ComputePipeline,
        reduce: &wgpu::ComputePipeline,
        scene_depth: &wgpu::TextureView,
    ) -> (wgpu::BindGroup, bool, Vec<(wgpu::BindGroup, [u32; 2])>) {
        let levels = self.depth_texture.mip_level_count();
        let fused = levels >= 4 && self.width.is_multiple_of(8) && self.height.is_multiple_of(8);
        let copy_bind_group = if fused {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("depth_pyramid_copy4_bg"),
                layout: &copy4.get_bind_group_layout(0),
                entries: &[
                    bind::view(0, scene_depth),
                    bind::view(1, &self.level_view(0)),
                    bind::view(4, &self.level_view(1)),
                    bind::view(5, &self.level_view(2)),
                    bind::view(6, &self.level_view(3)),
                ],
            })
        } else {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("depth_pyramid_copy_bg"),
                layout: &copy.get_bind_group_layout(0),
                entries: &[
                    bind::view(0, scene_depth),
                    bind::view(1, &self.level_view(0)),
                ],
            })
        };
        let start_level = if fused { 4 } else { 1 };
        let layout = reduce.get_bind_group_layout(0);
        let reduce_bind_groups = (start_level..levels)
            .map(|level| {
                let size = [(self.width >> level).max(1), (self.height >> level).max(1)];
                let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("depth_pyramid_reduce_bg"),
                    layout: &layout,
                    entries: &[
                        bind::view(2, &self.level_view(level - 1)),
                        bind::view(3, &self.level_view(level)),
                    ],
                });
                (bind_group, size)
            })
            .collect();
        (copy_bind_group, fused, reduce_bind_groups)
    }
}

impl Gfx {
    fn plan_screen_space(&self, perspective: bool) -> ScreenSpaceFrame {
        let quality = settings::current().profile();
        if !perspective || !self.screen_space_enabled.get() {
            return ScreenSpaceFrame::default();
        }
        let mut flags = 0;
        if quality.contact_shadow_steps > 0 {
            flags |= SCREEN_CONTACT_SHADOWS;
        }
        if quality.ambient_occlusion {
            flags |= SCREEN_OCCLUSION;
            if quality.screen_space_indirect && self.temporal.accumulates.get() {
                flags |= SCREEN_INDIRECT;
            }
        }
        let ray_traced = self.ray_traced_reflections(quality.ray_traced_reflections);
        #[cfg(feature = "render-reflections")]
        if (quality.reflection_steps > 0 || ray_traced) && !scene_multisampled() {
            flags |= SCREEN_REFLECTIONS;
        }
        #[cfg(feature = "render-atmosphere")]
        if self.clouds.view.wanted() {
            flags |= SCREEN_CLOUDS;
        }
        let effects_read_depth = self
            .custom_effects
            .borrow()
            .as_ref()
            .is_some_and(|effects| effects.wants_depth())
            || self.graph.borrow().reads_depth();
        if flags != 0 || effects_read_depth {
            flags |= SCREEN_DEPTH;
        }
        ScreenSpaceFrame {
            flags,
            contact_steps: quality.contact_shadow_steps,
            occlusion_slices: quality.occlusion_slices,
            occlusion_steps: quality.occlusion_steps,
            reflection_steps: quality.reflection_steps,
            reflection_refinement: quality.reflection_refinement,
            reflection_scale: if quality.reflection_half_resolution {
                2
            } else {
                1
            },
            reflection_rays: asterune_env::REFLECTION_RAYS
                .parse::<u32>()
                .unwrap_or(quality.reflection_rays)
                .clamp(1, 4),
            reflection_world_fallback: quality.reflection_world_fallback || ray_traced,
            early_depth: quality.depth_prepass,
        }
    }

    pub(crate) fn write_screen_space_terms(&self, camera: &mut CameraUniforms) {
        let view_proj = Mat4::from_cols_array_2d(&camera.view_proj);
        let terms = projection_depth_terms(view_proj);
        let frame = self.plan_screen_space(terms.is_some());
        self.screen_space.frame.set(frame);
        let screen = &self.screen_space;
        if !screen.cover.take(
            self.world_rect(),
            screen.size,
            self.temporal.keeps_history(),
        ) {
            screen.light_history_valid.set(false);
            #[cfg(feature = "render-reflections")]
            screen.reflections.history_valid.set(false);
        }
        #[cfg(feature = "render-reflections")]
        self.plan_planar_reflection(
            view_proj,
            glam::Vec3::from_slice(&camera.camera_pos[..3]),
            camera.lighting_params[0] > 0.5,
        );
        let [p22, p32] = terms.unwrap_or([0.0, 0.0]);
        camera.projection = [
            p22,
            p32,
            if terms.is_some() { 1.0 } else { 0.0 },
            if self.temporal.enabled() {
                (self.temporal.frame.get() % 65_536) as f32
            } else {
                0.0
            },
        ];
        let [x, y, width, height] = self.world_rect();
        let target = [self.config.width as f32, self.config.height as f32];
        camera.viewport = [
            x / target[0],
            y / target[1],
            width / target[0],
            height / target[1],
        ];
        camera.screen_space = frame.uniform();
        let profile = settings::current().profile();
        let mut flags = frame.flags;
        if profile.soft_local_shadows {
            flags |= FRAME_SOFT_SHADOWS;
        }
        if profile.soft_sun_shadows {
            flags |= FRAME_SOFT_SUN_SHADOWS;
        }
        if profile.triplanar_terrain {
            flags |= FRAME_TRIPLANAR;
        }
        if profile.transmission_taps > 0 && terms.is_some() {
            flags |= FRAME_TRANSMISSION | (profile.transmission_taps.min(15) << 8);
        }
        #[cfg(feature = "render-reflections")]
        if self.screen_space.probes.valid.get()
            && !self.secondary_view.get()
            && crate::render::post::screen_probes::screen_probes_wanted()
        {
            flags |= SCREEN_PROBES;
        }
        let dynamic_gi_on = crate::render::lighting::dynamic_gi::dynamic_gi_wanted(
            profile.dynamic_gi && profile.gi_rays > 0,
            camera.lighting_params[0] > 0.5,
            self.dynamic_gi.place.get().enabled,
        );
        let screen_gi = dynamic_gi_on
            && frame.wants_depth()
            && !crate::render::multisample::world_multisampled()
            && camera.local_meta[3] as u32 == 0;
        if screen_gi {
            flags |= SCREEN_GI;
        }
        camera.screen_space[0] = flags as f32;
        if frame.has(SCREEN_OCCLUSION) || screen_gi {
            let unjittered = self.temporal.view_proj.get();
            let right = unjittered.row(0).truncate();
            let up = unjittered.row(1).truncate();
            let jitter_shift = self.screen_space.history_jitter.get()
                - self.temporal.ndc_jitter(self.world_rect());
            let params = ScreenLightingParams {
                ndc_to_world: view_proj.inverse().to_cols_array_2d(),
                history_view_proj: self
                    .screen_space
                    .history_view_proj
                    .get()
                    .unwrap_or(view_proj)
                    .to_cols_array_2d(),
                right: right.normalize_or_zero().extend(right.length()).to_array(),
                up: up.normalize_or_zero().extend(up.length()).to_array(),
                shape: [
                    frame.occlusion_slices as f32,
                    frame.occlusion_steps as f32,
                    OCCLUSION_RADIUS,
                    OCCLUSION_THICKNESS,
                ],
                gather: [
                    if frame.has(SCREEN_INDIRECT) { 1.0 } else { 0.0 },
                    if self.screen_space.history_valid.get() {
                        1.0
                    } else {
                        0.0
                    },
                    1.0,
                    if self.temporal.accumulates.get() {
                        (self.temporal.sequence.get() % 65_536) as f32
                    } else {
                        0.0
                    },
                ],
                history: [
                    if self.temporal.accumulates.get()
                        && self.screen_space.light_history_valid.get()
                    {
                        1.0
                    } else {
                        0.0
                    },
                    jitter_shift.x,
                    jitter_shift.y,
                    if self.temporal.camera_still.get() {
                        1.0
                    } else {
                        0.0
                    },
                ],
            };
            self.queue
                .write_buffer(&self.screen_space.params, 0, bytemuck::bytes_of(&params));
        }
        #[cfg(feature = "render-reflections")]
        self.write_reflection_params(camera, frame);
    }

    pub(crate) fn ray_traced_reflections(&self, preset: bool) -> bool {
        #[cfg(feature = "render-reflections")]
        {
            self.ray_tracing.is_some()
                && self.screen_space.reflections.ray_traced_available()
                && super::reflections::ray_traced_reflections_wanted(preset)
        }
        #[cfg(not(feature = "render-reflections"))]
        {
            let _ = preset;
            false
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_screen_space(&self, enabled: bool) {
        self.screen_space_enabled.set(enabled);
    }

    pub(crate) fn prepass(&mut self, frame: &mut FrameContext<'_>) {
        #[cfg(feature = "render-terrain")]
        if let Some(terrain) = frame.terrain {
            self.list_terrain_relief(&mut frame.encoder, terrain, frame.view_projection);
        }
        if !self.screen_space.frame.get().draws_prepass() {
            return;
        }
        let environment = self.active_environment.get();
        let opaque = &frame.draws.opaque;
        let cache_index = usize::from(self.secondary_view.get()) * 2 + environment;
        let cached = &mut self.prepass_bundles[cache_index];
        if !cached.matches(opaque) {
            let mut bundle =
                self.device
                    .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: Some("dynamic_prepass_bundle"),
                        color_formats: &[],
                        depth_stencil: Some(wgpu::RenderBundleDepthStencil {
                            format: DEPTH_FORMAT,
                            depth_read_only: false,
                            stencil_read_only: true,
                        }),
                        sample_count: world_sample_count(),
                        multiview: None,
                    });
            bundle.set_bind_group(0, &self.camera_bgs[environment], &[]);
            let mut masked: Option<bool> = None;
            for mesh in opaque {
                let needs_mask = mesh.draw_needs().alpha_mask;
                if masked != Some(needs_mask) {
                    bundle.set_pipeline(if needs_mask {
                        &self.pipelines.prepass
                    } else {
                        &self.pipelines.prepass_solid
                    });
                    masked = Some(needs_mask);
                }
                bundle.set_bind_group(1, mesh.bind_group(), &[]);
                bundle.set_vertex_buffer(0, Some(mesh.geometry.vbuf.slice(..)));
                bundle.set_index_buffer(mesh.geometry.ibuf.slice(..), wgpu::IndexFormat::Uint32);
                bundle.draw_indexed(0..mesh.geometry.index_count, 0, 0..1);
            }
            cached.meshes.clear();
            cached.meshes.extend(
                opaque
                    .iter()
                    .map(|mesh| (mesh.id, Rc::clone(&mesh.geometry))),
            );
            cached.bundle = Some(bundle.finish(&wgpu::RenderBundleDescriptor {
                label: Some("dynamic_prepass_bundle"),
            }));
        }
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth_prepass"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.targets.world_depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: if self.has_hidden_area() {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(DEPTH_CLEAR)
                        },
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: crate::render::gpu_scopes::render("depth_prepass"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        pass.execute_bundles(self.prepass_bundles[cache_index].bundle.iter());
        self.dynamic_opaque.draw(self, &mut pass, true);
        if frame.still_culled {
            self.still_meshes
                .borrow()
                .draw_depth(self, &mut pass, List::Early);
        } else {
            self.opaque_multi.borrow().draw(self, &mut pass, true);
        }
        self.draw_fading(&mut pass, &frame.draws.fading, environment, &|_| {
            self.pipelines.fade_prepass.clone()
        });
        let culled = frame
            .part_bundle
            .and_then(WorldRenderBundle::gpu)
            .filter(|_| frame.gpu_culled);
        if let Some(terrain) = frame.terrain {
            self.draw_terrain_prepass(
                &mut pass,
                terrain,
                environment,
                frame.view_projection,
                frame.camera,
                frame.draw_distance,
            );
        }
        if let Some(meshes) = self.entity_meshes.as_ref().filter(|m| !m.is_empty()) {
            pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
            meshes.draw(&mut pass, None, false, &self.static_model_bg, |needs| {
                Some(if needs.alpha_mask {
                    self.pipelines.static_prepass.clone()
                } else {
                    self.pipelines.static_prepass_solid.clone()
                })
            });
        }
        if let Some(bundle) = frame.part_bundle {
            match culled {
                Some(world) => self.draw_gpu_culled(
                    &mut pass,
                    world,
                    &self.pipelines.static_prepass_solid,
                    environment,
                    0..1,
                ),
                None => {
                    pass.set_pipeline(&self.pipelines.static_prepass_solid);
                    pass.set_bind_group(0, &self.camera_bgs[environment], &[]);
                    pass.set_bind_group(1, &self.static_model_bg, &[]);
                    bundle.encode_cells(&mut pass, &frame.draws.static_cells);
                }
            }
        }
        drop(pass);
        self.prepass_drawn.set(true);
        if culled.is_none() && !frame.still_culled {
            return;
        }
        #[cfg(feature = "render-shadows")]
        let world_rect = self.world_rect();
        let Some(cull) = self.gpu_cull.as_mut() else {
            return;
        };
        cull.build_pyramid(
            &self.device,
            &mut frame.encoder,
            &self.targets.world_depth_view,
            [self.config.width, self.config.height],
        );
        #[cfg(feature = "render-shadows")]
        if frame.quality.shadows
            && let Some(pyramid) = cull.pyramid_binding()
        {
            cull.sight.look(
                &self.queue,
                &mut frame.encoder,
                pyramid,
                [self.config.width, self.config.height],
                world_rect,
                frame.view_projection,
                [&self.point_shadows.lamps(), &self.projected_shadows.lamps()],
                &self.projected_shadows.matrices(),
            );
        }
        if let Some(world) = culled {
            cull.cull_late(&self.queue, &mut frame.encoder, world);
        }
        if frame.still_culled {
            self.still_meshes
                .borrow()
                .cull_late(cull, &mut frame.encoder);
        }
        let mut pass = frame
            .encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("depth_prepass_late"),
                color_attachments: &[],
                depth_stencil_attachment: Some(self.world_depth_attachment()),
                timestamp_writes: crate::render::gpu_scopes::render("depth_prepass_late"),
                ..Default::default()
            });
        self.apply_world_viewport(&mut pass);
        if let Some(world) = culled {
            self.draw_gpu_culled(
                &mut pass,
                world,
                &self.pipelines.static_prepass_solid,
                environment,
                1..2,
            );
        }
        if frame.still_culled {
            self.still_meshes
                .borrow()
                .draw_depth(self, &mut pass, List::Late);
        }
    }

    pub(crate) fn depth_pyramid_pass(&self, frame: &mut FrameContext<'_>) {
        if self.screen_space.frame.get().wants_depth() {
            self.screen_space.build_pyramid(&mut frame.encoder);
        }
    }

    pub(crate) fn screen_lighting_pass(&self, frame: &mut FrameContext<'_>) {
        let keep_history = self.temporal.keeps_history();
        let gathers = self.screen_space.frame.get().has(SCREEN_OCCLUSION);
        if gathers {
            self.screen_space.gather_light(
                &self.device,
                &mut frame.encoder,
                &self.camera_bgs[self.active_environment.get()],
                &self.temporal.motion,
                keep_history,
            );
        }
        if (self.frame_camera.get().screen_space[0] as u32 & SCREEN_GI) != 0 {
            self.screen_space.gather_gi(&mut frame.encoder);
        }
        if keep_history {
            self.screen_space.light_history_valid.set(gathers);
            let jittered = Mat4::from_cols_array_2d(&self.frame_camera.get().view_proj);
            self.screen_space.history_view_proj.set(Some(jittered));
            self.screen_space
                .history_jitter
                .set(self.temporal.ndc_jitter(self.world_rect()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_extends_beyond_view_within_target() {
        let size = [2560, 1600];
        let cover = Cover::new(size);
        cover.take([0.0, 0.0, 1280.0, 800.0], size, true);
        assert_eq!(cover.frame.get(), [1392, 882]);
        cover.take([300.0, 40.0, 2260.0, 1000.5], size, true);
        assert_eq!(cover.frame.get(), [2560, 1123]);
    }

    #[test]
    fn history_accepts_small_view_growth_only() {
        let size = [2560, 1600];
        let view = |scale: f32| [0.0, 0.0, 2560.0 * scale, 1600.0 * scale];
        let cover = Cover::new(size);
        assert!(!cover.take(view(0.5), size, true), "nothing is written yet");
        assert!(cover.take(view(0.52), size, true));
        cover.take([0.0, 0.0, 64.0, 64.0], size, false);
        assert!(cover.take(view(0.54), size, true));
        assert!(!cover.take(view(1.0), size, true));
    }

    #[test]
    fn lighting_resolution_preserves_odd_edges() {
        assert_eq!(lighting_size(2417, 2689), [1209, 1345]);
        assert_eq!(lighting_size(0, 1), [1, 1]);
    }
    use crate::render::depth::{orthographic_reverse_z, perspective_reverse_z};
    use crate::render::effects;
    use crate::render::geometry::mesh::{Geometry, GpuMesh};
    use crate::render::gui::GuiRenderData;
    use crate::render::particles::particle_batch::ParticleBatcher;
    use crate::render::pipelines::SKYBOX_SIZE;
    use crate::render::uniforms::{SkyUniforms, sky_ray_matrix};

    #[test]
    fn depth_terms_linearize_depth() {
        let projection = perspective_reverse_z(1.0, 1.5, 0.05, 2_000.0);
        let view = glam::camera::rh::view::look_at_mat4(
            glam::Vec3::new(40.0, 12.0, -7.0),
            glam::Vec3::new(-3.0, 2.0, 18.0),
            glam::Vec3::Y,
        );
        let [p22, p32] = projection_depth_terms(projection * view).expect("a perspective camera");
        for distance in [0.05_f32, 1.0, 37.0, 400.0, 1_999.0] {
            let clip = projection * glam::Vec4::new(0.0, 0.0, -distance, 1.0);
            let depth = clip.z / clip.w;
            let recovered = p32 / (depth + p22);
            assert!(
                (recovered - distance).abs() <= distance * 1e-3,
                "{distance} came back as {recovered}"
            );
        }
    }

    #[test]
    fn ssao_darkens_crease() {
        draw_crease(false);
    }

    #[test]
    fn half_resolution_ssao_darkens_crease() {
        draw_crease(true);
    }

    fn draw_crease(headset: bool) {
        let Ok(mut gfx) = Gfx::new_offscreen(128, 128) else {
            eprintln!("skipping the crease: no compatible GPU adapter");
            return;
        };
        if !crate::settings::current().profile().ambient_occlusion {
            eprintln!("skipping the crease: this preset draws no occlusion");
            return;
        }
        gfx.set_offscreen_readback(true);
        gfx.screen_space.resize(
            &gfx.device,
            SceneTargets {
                depth: &gfx.targets.world_depth_view,
                color: &gfx.targets.hdr_view,
                surface: &gfx.targets.surface_view,
                #[cfg(feature = "render-reflections")]
                reflection: &gfx.targets.reflection_view,
                #[cfg(feature = "render-reflections")]
                adapted: gfx.auto_exposure.adapted_views(),
            },
            128,
            128,
            headset,
        );
        gfx.rebuild_world_bind_groups();
        let white = vec![255_u8; (SKYBOX_SIZE * SKYBOX_SIZE * 4) as usize];
        gfx.set_skybox(Some(&std::array::from_fn(|_| white.clone())));
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let block = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(block.clone());
        let grey = [0.5, 0.5, 0.5, 1.0];
        let mut floor = GpuMesh::new(&gfx, block.clone(), None, grey, [1.0; 2], false, 0);
        floor.set_material(1, "");
        floor.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0))
                * glam::Mat4::from_scale(glam::Vec3::new(40.0, 1.0, 40.0)),
        );
        let mut wall = GpuMesh::new(&gfx, block, None, grey, [1.0; 2], false, 0);
        wall.set_material(1, "");
        wall.write_model(
            &gfx,
            glam::Mat4::from_translation(glam::Vec3::new(0.0, 5.0, -6.0))
                * glam::Mat4::from_scale(glam::Vec3::new(40.0, 10.0, 1.0)),
        );
        let eye = glam::Vec3::new(0.0, 7.0, 9.0);
        let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 200.0)
            * glam::camera::rh::view::look_at_mat4(
                eye,
                glam::Vec3::new(0.0, 0.0, -4.0),
                glam::Vec3::Y,
            );
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.camera_pos = eye.extend(1024.0).to_array();
        camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, 0.5];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        camera.local_meta = [0.0, 0.0, 1.0, 0.0];
        let sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            settings: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let pixel = |world: glam::Vec3| {
            let clip = view_proj * world.extend(1.0);
            let ndc = clip.truncate() / clip.w;
            (
                ((ndc.x * 0.5 + 0.5) * 128.0) as usize,
                ((0.5 - ndc.y * 0.5) * 128.0) as usize,
            )
        };
        gfx.set_place_gi(crate::render::lighting::dynamic_gi::PlaceGi {
            enabled: Some(false),
            ..Default::default()
        });
        let mut read = |screen_space: bool| {
            gfx.set_screen_space(screen_space);
            let mut pixels = Vec::new();
            for _ in 0..4 {
                gfx.write_frame_uniforms(&camera, &sky);
                pixels = gfx
                    .render(
                        [&floor, &wall].into_iter(),
                        None,
                        &particles,
                        &GuiRenderData::default(),
                        eye,
                        view_proj,
                        effects::PostProcess::default(),
                        None,
                    )
                    .expect("offscreen frame")
                    .expect("pixels");
            }
            let at = |world: glam::Vec3| {
                let (cx, cy) = pixel(world);
                let mut sum = 0.0;
                for y in cy - 1..=cy + 1 {
                    for x in cx - 1..=cx + 1 {
                        sum += f32::from(pixels[(y * 128 + x) * 4 + 1]);
                    }
                }
                sum / 9.0
            };
            (
                at(glam::Vec3::new(0.0, 0.0, -5.2)),
                at(glam::Vec3::new(0.0, 0.0, 3.0)),
            )
        };
        let (crease, open) = read(true);
        let (flat_crease, flat_open) = read(false);
        eprintln!(
            "crease {crease:.1} / open {open:.1}; without screen space {flat_crease:.1} / {flat_open:.1}"
        );
        assert!(
            (flat_crease - flat_open).abs() <= 3.0,
            "without screen space the floor should read the same everywhere"
        );
        assert!(
            crease < open * 0.93,
            "the foot of the wall should be darker than open floor: {crease} against {open}"
        );
    }

    #[test]
    fn static_occlusion_is_temporally_stable() {
        check_crease_stability(false);
    }

    #[test]
    fn occlusion_tracks_moving_crease() {
        check_crease_stability(true);
    }

    fn check_crease_stability(tracking: bool) {
        let Ok(mut gfx) = Gfx::new_offscreen(128, 128) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        if !crate::settings::current().profile().ambient_occlusion {
            eprintln!("skipping: this preset draws no occlusion");
            return;
        }
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return;
        }
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let block = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(block.clone());
        let grey = [0.5, 0.5, 0.5, 1.0];
        let mut floor = GpuMesh::new(&gfx, block.clone(), None, grey, [1.0; 2], false, 0);
        floor.set_material(1, "");
        let floor_model = Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0))
            * Mat4::from_scale(glam::Vec3::new(40.0, 1.0, 40.0));
        let mut wall = GpuMesh::new(&gfx, block, None, grey, [1.0; 2], false, 0);
        wall.set_material(1, "");
        let wall_model = Mat4::from_translation(glam::Vec3::new(0.0, 5.0, -6.0))
            * Mat4::from_scale(glam::Vec3::new(40.0, 10.0, 1.0));
        let [width, height] = gfx.screen_space.light_size;
        let readback = buffers::readback(
            &gfx.device,
            "screen_light_readback",
            u64::from(width * height * 8),
        );
        let visibility = |gfx: &mut Gfx, frame: u32| {
            let shift = if tracking {
                glam::Vec3::new(0.6, 0.0, 0.8) * frame as f32
            } else {
                glam::Vec3::ZERO
            };
            let translation = Mat4::from_translation(shift);
            floor.write_model(gfx, translation * floor_model);
            wall.write_model(gfx, translation * wall_model);
            let drift = if tracking { 0.0 } else { 0.01 * frame as f32 };
            let eye = glam::Vec3::new(drift, 7.0, 9.0) + shift;
            let target = glam::Vec3::new(0.0, 0.0, -4.0) + shift;
            let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 200.0)
                * glam::camera::rh::view::look_at_mat4(eye, target, glam::Vec3::Y);
            let mut camera = CameraUniforms::zeroed();
            camera.view_proj = view_proj.to_cols_array_2d();
            camera.camera_pos = eye.extend(1024.0).to_array();
            camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
            camera.key_color = [0.0, 0.0, 0.0, 0.5];
            camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
            camera.local_meta = [0.0, 0.0, 1.0, 0.0];
            let sky = SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                settings: [1.0, 0.0, 0.0, 0.0],
                ..Default::default()
            };
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.render(
                [&floor, &wall].into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                gfx.screen_space.light_history.light.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 8),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit(Some(encoder.finish()));
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let alphas: Vec<f32> = readback
                .slice(..)
                .get_mapped_range()
                .expect("mapped readback")
                .as_chunks::<8>()
                .0
                .iter()
                .map(|texel| half::f16::from_le_bytes([texel[6], texel[7]]).to_f32())
                .collect();
            readback.unmap();
            alphas
        };
        for frame in 0..30 {
            visibility(&mut gfx, frame);
        }
        let frames: Vec<Vec<f32>> = (30..40).map(|frame| visibility(&mut gfx, frame)).collect();
        let occluded = frames[0].iter().filter(|alpha| **alpha < 0.95).count();
        assert!(occluded > 50, "the crease is occluded: {occluded} texels");
        let mut change = 0.0;
        let mut count = 0;
        for pair in frames.windows(2) {
            for (before, after) in pair[0].iter().zip(&pair[1]) {
                if *before < 0.95 {
                    change += (after - before).abs();
                    count += 1;
                }
            }
        }
        let change = change / count as f32;
        eprintln!("mean change of occluded texels' visibility a frame: {change:.4}");
        assert!(
            change < 0.007,
            "occlusion changes {change:.4} per frame, tracking {tracking}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[derive(Clone, Copy, Default)]
    struct Shot {
        shift: f32,
        slide: f32,
        floor_shift: glam::Vec3,
        swapped: bool,
        polished: bool,
        fresh: bool,
        rays: Option<u32>,
        lit: bool,
        share: Option<u32>,
        reflectance: Option<f32>,
        reset_phase: bool,
        skip_readback: bool,
    }

    #[cfg(feature = "render-reflections")]
    impl Shot {
        fn warm(self) -> Self {
            Self {
                skip_readback: true,
                ..self
            }
        }
    }

    #[cfg(feature = "render-reflections")]
    fn shifted(shift: f32) -> Shot {
        Shot {
            shift,
            ..Default::default()
        }
    }

    #[cfg(feature = "render-reflections")]
    fn slid(slide: f32) -> Shot {
        Shot {
            slide,
            ..Default::default()
        }
    }

    #[cfg(feature = "render-reflections")]
    #[derive(Clone, Copy, PartialEq)]
    enum Reflector {
        Floor,
        Dome,
        Strips(f32),
        Lamp(glam::Vec3),
        LitStrips(glam::Vec3),
    }

    #[cfg(feature = "render-reflections")]
    fn reflected_bars(
        reflectance: f32,
        count: usize,
        picture: bool,
    ) -> Option<impl FnMut(Shot) -> Vec<f32>> {
        reflecting(Reflector::Floor, reflectance, count, picture)
    }

    #[cfg(feature = "render-reflections")]
    fn reflecting(
        reflector: Reflector,
        reflectance: f32,
        count: usize,
        picture: bool,
    ) -> Option<impl FnMut(Shot) -> Vec<f32>> {
        reflecting_at(128, reflector, reflectance, count, picture)
    }

    #[cfg(feature = "render-reflections")]
    fn reflecting_at(
        side: u32,
        reflector: Reflector,
        reflectance: f32,
        count: usize,
        picture: bool,
    ) -> Option<impl FnMut(Shot) -> Vec<f32>> {
        let Ok(mut gfx) = Gfx::new_offscreen(side, side) else {
            eprintln!("skipping: no compatible GPU adapter");
            return None;
        };
        if crate::settings::current().profile().reflection_steps == 0 || scene_multisampled() {
            eprintln!("skipping: this preset traces no screen reflections");
            return None;
        }
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return None;
        }
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let block = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(block.clone());
        let mut floor = GpuMesh::new(
            &gfx,
            block.clone(),
            None,
            if picture {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                [0.3, 0.3, 0.3, 1.0]
            },
            [1.0; 2],
            false,
            0,
        );
        floor.set_material(1, "");
        floor.set_reflectance(
            if matches!(reflector, Reflector::Floor | Reflector::Lamp(_)) {
                reflectance
            } else {
                0.0
            },
        );
        let mut strips = Vec::new();
        let strip_roughness = match reflector {
            Reflector::Strips(rough) => Some(rough),
            Reflector::LitStrips(_) => Some(0.7),
            _ => None,
        };
        if let Some(rough) = strip_roughness {
            let variant = |name: &str, roughness: f32| {
                crate::render::materials::material_variants::MaterialVariantDescription {
                    name: name.to_owned(),
                    base_material: 1,
                    material_asset: String::new(),
                    metres_per_tile: 0.0,
                    roughness,
                    metalness: 1.0,
                    channels: Default::default(),
                    surface_shader: String::new(),
                    shader_params: Vec::new(),
                }
            };
            for index in 0..64 {
                let mut strip = GpuMesh::new(
                    &gfx,
                    block.clone(),
                    None,
                    [0.9, 0.9, 0.9, 1.0],
                    [1.0; 2],
                    false,
                    0,
                );
                strip.set_material(1, "");
                strip.set_material_variant(
                    if index % 2 == 0 {
                        "StripSmooth"
                    } else {
                        "StripRough"
                    },
                    1,
                );
                strip.write_model(
                    &gfx,
                    glam::Mat4::from_translation(glam::Vec3::new(
                        0.25 * index as f32 - 7.875,
                        0.01,
                        0.0,
                    )) * glam::Mat4::from_scale(glam::Vec3::new(0.25, 0.02, 40.0)),
                );
                strips.push(strip);
            }
            gfx.set_material_variants(
                vec![variant("StripSmooth", 0.5), variant("StripRough", rough)],
                Vec::new(),
            );
        }
        let floor_model = glam::Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0))
            * glam::Mat4::from_scale(glam::Vec3::new(40.0, 1.0, 40.0));
        floor.write_model(&gfx, floor_model);
        let mut dome = None;
        if reflector == Reflector::Dome {
            let (vertices, indices) = crate::mesh::sphere(512, 256);
            let mut mesh = GpuMesh::new(
                &gfx,
                Geometry::new(&gfx, &vertices, &indices),
                None,
                [0.0, 0.0, 0.0, 1.0],
                [1.0; 2],
                false,
                0,
            );
            mesh.set_material(1, "");
            mesh.set_reflectance(reflectance);
            mesh.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(0.0, -19.6, 0.0))
                    * glam::Mat4::from_scale(glam::Vec3::splat(40.0)),
            );
            dome = Some(mesh);
        }
        let width = 16.0 / count as f32;
        let place_bar = move |index: usize, swapped: bool| {
            let slot = (index + usize::from(swapped)) as f32;
            glam::Mat4::from_translation(glam::Vec3::new(width * (slot + 0.5) - 8.0, 4.0, -6.0))
                * glam::Mat4::from_scale(glam::Vec3::new(width, 8.0, 1.0))
        };
        let shade = move |index: usize, lit: bool| {
            if lit || index.is_multiple_of(2) {
                [4.0, 4.0, 4.0, 1.0]
            } else {
                [0.02, 0.02, 0.02, 1.0]
            }
        };
        let mut bars = Vec::new();
        for index in 0..count {
            let shade = shade(index, false);
            let mut bar = GpuMesh::new(&gfx, block.clone(), None, shade, [1.0; 2], false, 0);
            bar.set_material(2, "");
            bar.write_model(&gfx, place_bar(index, false));
            bars.push(bar);
        }
        let lamp = if let Reflector::Lamp(at) | Reflector::LitStrips(at) = reflector {
            let mut lamp = GpuMesh::new(
                &gfx,
                block.clone(),
                None,
                [16.0, 16.0, 16.0, 1.0],
                [1.0; 2],
                false,
                0,
            );
            lamp.set_material(2, "");
            lamp.write_model(&gfx, glam::Mat4::from_translation(at));
            Some(lamp)
        } else {
            None
        };
        let size = gfx.screen_space.size;
        let readback = buffers::readback(
            &gfx.device,
            "reflection_readback",
            u64::from(size[0] * size[1] * 8),
        );
        let mut swapped = false;
        let mut polished = false;
        let mut lit = false;
        let mut floor_shift = glam::Vec3::ZERO;
        let mut current_reflectance = reflectance;
        Some(move |shot: Shot| {
            let eye = glam::Vec3::new(shot.slide, 3.0, 9.0);
            let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 200.0)
                * glam::camera::rh::view::look_at_mat4(
                    eye,
                    glam::Vec3::new(shot.slide, 0.0, -2.0),
                    glam::Vec3::Y,
                );
            let ndc_shift = 2.0 * shot.shift / size[0] as f32;
            let view_proj = Mat4::from_translation(glam::Vec3::X * ndc_shift) * view_proj;
            if shot.reset_phase {
                gfx.reset_temporal_history();
                gfx.temporal.frame.set(0);
                gfx.temporal.sequence.set(0);
                gfx.screen_space.reflections.history_valid.set(false);
            }
            if shot.fresh {
                gfx.screen_space.reflections.history_valid.set(false);
            }
            gfx.screen_space.reflections.rays.set(shot.rays);
            gfx.screen_space
                .reflections
                .chosen_ray_share
                .set(shot.share);
            let target_reflectance = if shot.polished {
                1.0
            } else {
                shot.reflectance.unwrap_or(reflectance)
            };
            if shot.polished != polished || target_reflectance != current_reflectance {
                polished = shot.polished;
                current_reflectance = target_reflectance;
                floor.set_reflectance(current_reflectance);
                floor.write_model(&gfx, floor_model);
            }
            if shot.floor_shift != floor_shift {
                floor_shift = shot.floor_shift;
                floor.write_model(
                    &gfx,
                    glam::Mat4::from_translation(floor_shift) * floor_model,
                );
            }
            if shot.swapped != swapped {
                swapped = shot.swapped;
                for (index, bar) in bars.iter_mut().enumerate() {
                    bar.write_model(&gfx, place_bar(index, swapped));
                }
            }
            if shot.lit != lit {
                lit = shot.lit;
                for (index, bar) in bars.iter_mut().enumerate() {
                    bar.set_color(shade(index, lit));
                    bar.write_model(&gfx, place_bar(index, swapped));
                }
            }
            let mut camera = CameraUniforms::zeroed();
            camera.view_proj = view_proj.to_cols_array_2d();
            camera.camera_pos = eye.extend(1024.0).to_array();
            camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
            camera.key_color = [1.0, 1.0, 1.0, 0.5];
            camera.sun_dir = [0.3, 0.8, 0.5, 0.0];
            camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
            camera.local_meta = [0.0, 0.0, 1.0, 0.0];
            let sky = SkyUniforms {
                ndc_to_ray: sky_ray_matrix(view_proj),
                settings: [1.0, 0.0, 0.0, 0.0],
                ..Default::default()
            };
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.render(
                std::iter::once(&floor)
                    .chain(&dome)
                    .chain(&strips)
                    .chain(&bars)
                    .chain(&lamp),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
            if shot.skip_readback {
                return Vec::new();
            }
            let source = if picture {
                &gfx.targets.hdr_texture
            } else {
                gfx.screen_space.reflections.last_resolved()
            };
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                source.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size[0] * 8),
                        rows_per_image: Some(size[1]),
                    },
                },
                wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit(Some(encoder.finish()));
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let light: Vec<f32> = readback
                .slice(..)
                .get_mapped_range()
                .expect("mapped readback")
                .as_chunks::<8>()
                .0
                .iter()
                .map(|texel| {
                    let channel =
                        |at: usize| half::f16::from_le_bytes([texel[at], texel[at + 1]]).to_f32();
                    channel(0) + channel(2) + channel(4)
                })
                .collect();
            readback.unmap();
            light
        })
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn polished_reflections_track_camera_motion() {
        check_reflection_motion(0.9, 0.02, 0.055);
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn glossy_reflections_track_camera_motion() {
        check_reflection_motion(0.5, 0.035, 0.12);
    }

    #[cfg(feature = "render-reflections")]
    fn check_reflection_motion(reflectance: f32, still: f32, moving: f32) {
        let Some(mut frame) = reflected_bars(reflectance, 8, false) else {
            return;
        };
        for _ in 0..32 {
            frame(shifted(0.0).warm());
        }
        let period = crate::render::post::temporal::JITTER.len();
        for (step, limit) in [(0, still), (2, moving)] {
            let frames: Vec<_> = (0..2 * period)
                .map(|i| frame(shifted((step * i) as f32)))
                .collect();
            let mut change = 0.0;
            let mut total = 0.0;
            let mut contrast = 0.0;
            for i in 0..period {
                for y in 65..100 {
                    for x in 28..92 {
                        let index = y * 128 + x + step * i;
                        let value = frames[i][index];
                        change += (frames[i + period][index + step * period] - value).abs();
                        contrast += (frames[i][index - 6] - value).abs();
                        total += value;
                    }
                }
            }
            let variation = change / total;
            let contrast = contrast / total;
            eprintln!("{step} px/frame, variation {variation:.4}, contrast {contrast:.4}");
            assert!(
                contrast > 0.45,
                "reflected bars lost contrast: {contrast:.4}"
            );
            assert!(
                variation < limit,
                "reflection varied by {variation:.4} at {step} px/frame"
            );
        }
    }

    #[cfg(feature = "render-reflections")]
    fn moving_reflection_noise(count: usize) -> Option<(f32, f32)> {
        let mut frame = reflected_bars(0.5, count, true)?;
        let period = crate::render::post::temporal::JITTER.len();
        for _ in 0..5 * period {
            frame(shifted(0.0).warm());
        }
        let settled = (0..period).fold(vec![0.0; 128 * 128], |sum, _| {
            let picture = frame(shifted(0.0));
            sum.iter()
                .zip(&picture)
                .map(|(a, b)| a + b / period as f32)
                .collect()
        });
        let shift = |i: usize| 2.0 * i as f32 - 30.0;
        let mut pass = |settle: usize| {
            for _ in 0..settle {
                frame(shifted(shift(0)).warm());
            }
            (0..4 * period)
                .map(|i| frame(shifted(shift(i))))
                .skip(2 * period)
                .collect::<Vec<_>>()
        };
        let first = pass(4 * period);
        let second = pass(5 * period);
        let (mut noise, mut error, mut total) = (0.0, 0.0, 0.0);
        for (k, (a, b)) in first.iter().zip(&second).enumerate() {
            let moved = shift(2 * period + k) as usize;
            for y in 65..100 {
                for x in 28..92 {
                    let at = y * 128 + x + moved;
                    let reference = settled[y * 128 + x];
                    noise += (a[at] - b[at]).abs() / std::f32::consts::SQRT_2;
                    error += (0.5 * (a[at] + b[at]) - reference).abs();
                    total += reference;
                }
            }
        }
        Some((noise / total, error / total))
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn moving_glossy_reflection_filters_noise_not_edges() {
        let Some((fine_noise, fine_error)) = moving_reflection_noise(32) else {
            return;
        };
        let Some((noise, error)) = moving_reflection_noise(8) else {
            return;
        };
        eprintln!(
            "moving glossy floor, fine bars: noise {fine_noise:.4}, error {fine_error:.4}; \
             coarse bars: noise {noise:.4}, error {error:.4}"
        );
        assert!(
            fine_noise < 0.03,
            "the soft reflection's noise is {fine_noise:.4}"
        );
        assert!(error < 0.12, "the barred reflection is off by {error:.4}");
    }

    #[cfg(feature = "render-reflections")]
    fn sliding_reflection(
        reflector: Reflector,
        reflectance: f32,
        picture: bool,
        speed: f32,
        inside: impl Fn(usize, usize) -> bool,
    ) -> Option<(f32, f32, f32)> {
        let mut frame = reflecting(reflector, reflectance, 8, picture)?;
        let period = crate::render::post::temporal::JITTER.len();
        let at = |i: usize| speed * (i as f32 - 3.0 * period as f32);
        let mut settled = |slide: f32| {
            for _ in 0..5 * period {
                frame(slid(slide).warm());
            }
            (0..period).fold(vec![0.0; 128 * 128], |sum, _| {
                let image = frame(slid(slide));
                sum.iter()
                    .zip(&image)
                    .map(|(a, b)| a + b / period as f32)
                    .collect::<Vec<f32>>()
            })
        };
        let checks = [2 * period, 2 * period + 3, 3 * period, 3 * period + 5];
        let references: Vec<_> = checks.iter().map(|&k| settled(at(k))).collect();
        let mut pass = |settle: usize| {
            for _ in 0..settle {
                frame(slid(at(0)).warm());
            }
            (0..4 * period)
                .map(|i| frame(slid(at(i))))
                .collect::<Vec<_>>()
        };
        let first = pass(4 * period);
        let second = pass(5 * period);
        let pixels = || {
            (8..120)
                .flat_map(|y| (8..120).map(move |x| (x, y)))
                .filter(|&(x, y)| inside(x, y))
        };
        let (mut noise, mut level) = (0.0, 0.0);
        for k in 2 * period..4 * period {
            for (x, y) in pixels() {
                let at = y * 128 + x;
                noise += (first[k][at] - second[k][at]).abs() / std::f32::consts::SQRT_2;
                level += 0.5 * (first[k][at] + second[k][at]);
            }
        }
        let (mut error, mut contrast, mut settled_contrast, mut total) = (0.0, 0.0, 0.0, 0.0);
        for (reference, &k) in references.iter().zip(&checks) {
            for (x, y) in pixels() {
                let at = y * 128 + x;
                let mean = 0.5 * (first[k][at] + second[k][at]);
                error += (mean - reference[at]).abs();
                contrast += (mean - 0.5 * (first[k][at - 6] + second[k][at - 6])).abs();
                settled_contrast += (reference[at] - reference[at - 6]).abs();
                total += reference[at];
            }
        }
        Some((
            noise / level.max(1e-6),
            error / total.max(1e-6),
            contrast / settled_contrast.max(1e-6),
        ))
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn sliding_glossy_floor_keeps_reflection_history() {
        let Some((noise, error, contrast)) =
            sliding_reflection(Reflector::Floor, 0.5, true, 0.1, |_, y| {
                (65..100).contains(&y)
            })
        else {
            return;
        };
        eprintln!(
            "sliding glossy floor: noise {noise:.4}, error {error:.4}, contrast {contrast:.3}"
        );
        assert!(noise < 0.04, "sliding glossy floor's noise is {noise:.4}");
        assert!(
            error < 0.15,
            "sliding glossy floor's reflection is off by {error:.4}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn sliding_polished_floor_keeps_reflected_edges() {
        let Some((noise, error, contrast)) =
            sliding_reflection(Reflector::Floor, 0.9, true, 0.1, |_, y| {
                (65..100).contains(&y)
            })
        else {
            return;
        };
        eprintln!(
            "sliding polished floor: noise {noise:.4}, error {error:.4}, contrast {contrast:.3}"
        );
        assert!(
            contrast > 0.9,
            "the bars' reflected edges kept {contrast:.3} of their contrast"
        );
        assert!(
            error < 0.08,
            "sliding polished floor's reflection is off by {error:.4}"
        );
    }

    #[cfg(feature = "render-reflections")]
    fn arriving_floor_errors(reflectance: f32, steps: &[glam::Vec3]) -> Option<Vec<f32>> {
        let mut frame = reflecting(Reflector::Floor, reflectance, 8, true)?;
        let period = crate::render::post::temporal::JITTER.len();
        let mut mean = |step: glam::Vec3| {
            let mut sum = vec![0.0; 128 * 128];
            for i in 0..6 * period {
                let picture = frame(Shot {
                    floor_shift: step * (i as f32 - 5.5 * period as f32 + 0.5),
                    skip_readback: i < 5 * period,
                    ..Default::default()
                });
                if i >= 5 * period {
                    for (sum, light) in sum.iter_mut().zip(&picture) {
                        *sum += light / period as f32;
                    }
                }
            }
            sum
        };
        let still = mean(glam::Vec3::ZERO);
        let mut errors = Vec::with_capacity(steps.len());
        for &step in steps {
            let moving = mean(step);
            let (mut error, mut total) = (0.0, 0.0);
            for y in 70..95 {
                for x in 28..100 {
                    let at = y * 128 + x;
                    error += (moving[at] - still[at]).abs();
                    total += still[at];
                }
            }
            errors.push(error / total);
        }
        Some(errors)
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn moving_floor_matches_settled_reflection() {
        for (reflectance, cases) in [
            (
                0.9,
                &[(glam::Vec3::X * 0.15, 0.03), (glam::Vec3::Y * 0.03, 0.06)][..],
            ),
            (
                0.5,
                &[(glam::Vec3::X * 0.15, 0.03), (glam::Vec3::Y * 0.03, 0.09)][..],
            ),
        ] {
            let steps: Vec<glam::Vec3> = cases.iter().map(|(step, _)| *step).collect();
            let Some(errors) = arriving_floor_errors(reflectance, &steps) else {
                return;
            };
            for (&(step, limit), error) in cases.iter().zip(errors) {
                eprintln!("reflectance {reflectance}, {step} a frame: off by {error:.4}");
                assert!(
                    error < limit,
                    "reflection off by {error:.4} at reflectance {reflectance}, moving {step}"
                );
            }
        }
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn sliding_glossy_dome_keeps_reflection_history() {
        let Some((noise, error, _)) =
            sliding_reflection(Reflector::Dome, 0.5, true, 0.1, |x, y| {
                let (dx, dy) = ((x as f32 - 75.0) / 46.0, (y as f32 - 78.0) / 14.0);
                dx * dx + dy * dy < 1.0
            })
        else {
            return;
        };
        eprintln!("sliding glossy dome: noise {noise:.4}, error {error:.4}");
        assert!(noise < 0.04, "sliding glossy dome's noise is {noise:.4}");
        assert!(
            error < 0.18,
            "sliding glossy dome's reflection is off by {error:.4}"
        );
    }

    /// Strips alternately 0.5 and 0.7 rough, each a few pixels wide: the
    /// rougher ones fade the traced reflection nearly out, but it must
    /// stay as steady on the smoother ones as on a floor of those alone.
    /// When the fade was in the rays (traced to 0.6), the smoother strips
    /// were islands with few rays to share that lost their history at
    /// every edge, and a normal-mapped metal plate glittered.
    #[cfg(feature = "render-reflections")]
    #[test]
    fn rough_strips_keep_smooth_strips_steady() {
        let floor = |_: usize, y: usize| (65..100).contains(&y);
        let Some((uniform, _, _)) =
            sliding_reflection(Reflector::Strips(0.5), 0.0, true, 0.1, floor)
        else {
            return;
        };
        let Some((striped, _, _)) =
            sliding_reflection(Reflector::Strips(0.7), 0.0, true, 0.1, floor)
        else {
            return;
        };
        eprintln!("sliding strips: noise {striped:.4}, all smooth {uniform:.4}");
        assert!(
            striped < 1.3 * uniform,
            "striped floor's noise is {striped:.4}, all smooth {uniform:.4}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn glossy_floor_resists_lamp_flicker() {
        let Some(mut frame) = reflecting(
            Reflector::Lamp(glam::Vec3::new(3.0, 0.5, 0.0)),
            0.5,
            0,
            false,
        ) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        for _ in 0..40 * period {
            frame(Shot::default().warm());
        }
        let frames: Vec<Vec<f32>> = (0..8 * period).map(|_| frame(Shot::default())).collect();
        let mean: Vec<f32> = (0..128 * 128)
            .map(|at| frames.iter().map(|image| image[at]).sum::<f32>() / frames.len() as f32)
            .collect();
        let peak = mean.iter().copied().fold(0.0, f32::max);
        assert!(peak > 1.0, "the floor barely reflects the cube: {peak:.3}");
        let mut worst = 0.0f32;
        let mut dark = 0;
        for at in (0..128 * 128).filter(|&at| mean[at] < 0.01 * peak) {
            dark += 1;
            let mut values: Vec<f32> = frames.iter().map(|image| image[at]).collect();
            values.sort_by(f32::total_cmp);
            let median = values[values.len() / 2];
            worst = worst.max((values[values.len() - 1] - median) / peak);
        }
        assert!(dark > 8000, "only {dark} pixels of dark floor");
        eprintln!("dark floor's largest spike: {worst:.4} of the reflection's peak {peak:.2}");
        assert!(
            worst < 0.015,
            "the dark floor sparkled to {worst:.4} of the reflection"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn static_glossy_strips_preserve_lamp_halo() {
        let Some(mut frame) = reflecting(
            Reflector::LitStrips(glam::Vec3::new(2.0, 0.3, -1.0)),
            0.0,
            0,
            false,
        ) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let mut settled = |rays: Option<u32>| {
            frame(Shot {
                rays,
                fresh: true,
                skip_readback: true,
                ..Default::default()
            });
            let shot = Shot {
                rays,
                ..Default::default()
            };
            for _ in 0..40 * period {
                frame(shot.warm());
            }
            let frames = 16 * period;
            (0..frames).fold(vec![0.0; 128 * 128], |sum, _| {
                sum.iter()
                    .zip(frame(shot))
                    .map(|(a, b)| a + b / frames as f32)
                    .collect::<Vec<f32>>()
            })
        };
        let one = settled(None);
        let eight = settled(Some(8));
        let peak = eight.iter().copied().fold(0.0, f32::max);
        let halo: Vec<usize> = (0..128 * 128)
            .filter(|&at| (0.002 * peak..0.05 * peak).contains(&eight[at]))
            .collect();
        assert!(halo.len() > 2000, "only {} pixels of halo", halo.len());
        let share = halo.iter().map(|&at| one[at]).sum::<f32>()
            / halo.iter().map(|&at| eight[at]).sum::<f32>();
        eprintln!("lamp's halo with one ray a texel: {share:.3} of eight's");
        assert!(
            (share - 1.0).abs() < 0.1,
            "one ray a texel kept {share:.3} of the lamp's halo"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn panning_glossy_strips_resist_lamp_flicker() {
        let Some(mut frame) = reflecting(
            Reflector::LitStrips(glam::Vec3::new(2.0, 0.3, -1.0)),
            0.0,
            0,
            false,
        ) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let mut pass = |settle: usize| {
            for _ in 0..settle {
                frame(shifted(0.0).warm());
            }
            (0..4 * period)
                .map(|i| frame(shifted(i as f32)))
                .collect::<Vec<_>>()
        };
        let first = pass(40 * period);
        let second = pass(41 * period);
        let (mut noise, mut level) = (0.0, 0.0);
        for k in 2 * period..4 * period {
            for at in (65..120).flat_map(|y| (8..120).map(move |x| y * 128 + x)) {
                noise += (first[k][at] - second[k][at]).abs();
                level += 0.5 * (first[k][at] + second[k][at]);
            }
        }
        let noise = noise / level.max(1e-6);
        eprintln!("panning past a lamp: noise {noise:.4}");
        assert!(
            noise < 0.064,
            "panning past a lamp, the strips' noise is {noise:.4}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn fresh_glossy_reflections_reject_isolated_hits() {
        let Some(mut frame) = reflecting(
            Reflector::Lamp(glam::Vec3::new(3.0, 0.5, 0.0)),
            0.5,
            0,
            false,
        ) else {
            return;
        };
        let mut peak = 0.0f32;
        let mut isolated = 0.0f32;
        for _ in 0..32 {
            let pixels = frame(Shot {
                fresh: true,
                ..Default::default()
            });
            for y in 66..126 {
                for x in 2..126 {
                    let at = y * 128 + x;
                    let value = pixels[at];
                    peak = peak.max(value);
                    let surround = [at - 2, at + 2, at - 256, at + 256]
                        .map(|i| pixels[i])
                        .into_iter()
                        .fold(0.0, f32::max);
                    if surround < 0.1 * value {
                        isolated = isolated.max(value);
                    }
                }
            }
        }
        assert!(peak > 1.0, "missing lamp reflection");
        assert!(
            isolated < 0.1 * peak,
            "isolated flash {isolated}, lamp peak {peak}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn fresh_glossy_reflection_filters_both_axes() {
        let Some(mut frame) = reflected_bars(0.5, 8, true) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let fresh = Shot {
            fresh: true,
            ..Default::default()
        };
        let pictures: Vec<Vec<f32>> = (0..2 * period).map(|_| frame(fresh)).collect();
        let noise = |i: usize, at: usize| f64::from(pictures[i][at] - pictures[i + period][at]);
        let gap = 4;
        let [mut light, mut power, mut across, mut down] = [0.0; 4];
        let mut count = 0.0;
        for i in 0..period {
            for at in (64..120).flat_map(|y| (4..120).map(move |x| y * 128 + x)) {
                let here = noise(i, at);
                light += f64::from(pictures[i][at]);
                power += here * here;
                across += here * noise(i, at + gap);
                down += here * noise(i, at + gap * 128);
                count += 1.0;
            }
        }
        let relative = (power / count / 2.0).sqrt() / (light / count);
        let [across, down] = [across / power, down / power];
        eprintln!(
            "fresh noise {relative:.3} of the light; {gap} px apart, correlated {across:.2} across, {down:.2} down"
        );
        assert!(
            relative < 0.16,
            "a fresh reflection keeps {relative:.3} of its light as noise"
        );
        assert!(
            down > 0.95 * across,
            "fresh noise is filtered across ({across:.2}) more than down the floor ({down:.2})"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn glossy_reflection_follows_change() {
        let Some(mut frame) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let swapped = Shot {
            swapped: true,
            ..Default::default()
        };
        let mut settle = |shot: Shot| {
            for _ in 0..40 * period {
                frame(shot.warm());
            }
            (0..period).fold(vec![0.0; 128 * 128], |sum, _| {
                let image = frame(shot);
                sum.iter()
                    .zip(&image)
                    .map(|(a, b)| a + b / period as f32)
                    .collect::<Vec<f32>>()
            })
        };
        let before = settle(swapped);
        let after = settle(Shot::default());
        let changed: Vec<usize> = (65..100)
            .flat_map(|y| (28..92).map(move |x| y * 128 + x))
            .filter(|&at| (before[at] - after[at]).abs() > 0.25 * after[at].max(before[at]))
            .collect();
        assert!(
            changed.len() > 200,
            "the swap changed only {} pixels",
            changed.len()
        );
        let _ = settle(swapped);
        let (remaining, off): (Vec<f32>, Vec<f32>) = (0..16)
            .map(|_| {
                let image = frame(Shot::default());
                let (mut left, mut off, mut whole) = (0.0, 0.0, 0.0);
                for &at in &changed {
                    let change = before[at] - after[at];
                    left += (image[at] - after[at]) * change.signum();
                    off += (image[at] - after[at]).abs();
                    whole += change.abs();
                }
                (left / whole, off / whole)
            })
            .unzip();
        let shares = |values: &[f32]| values.iter().map(|r| format!("{r:.2}")).collect::<Vec<_>>();
        eprintln!(
            "share of the change still to come, frame by frame: {:?}",
            shares(&remaining)
        );
        eprintln!("off the new picture, frame by frame: {:?}", shares(&off));
        assert!(
            remaining[1] < 0.7,
            "after two frames, {:.2} of the change is still to come",
            remaining[1]
        );
        assert!(
            remaining[7] < 0.5,
            "8 frames on, {:.2} of the change is still to come",
            remaining[7]
        );
        assert!(
            remaining[15] < 0.37,
            "16 frames on, {:.2} of the change is still to come",
            remaining[15]
        );
        assert!(
            off[15] < 0.5,
            "16 frames on, the reflection is {:.2} of the change off",
            off[15]
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn reflection_scale_switch_keeps_reflection() {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        struct Restore;
        impl Drop for Restore {
            fn drop(&mut self) {
                crate::settings::store("reflectionQuality", serde_json::Value::from("auto"));
            }
        }
        let _restore = Restore;
        let quality = |name: &str| {
            crate::settings::store("reflectionQuality", serde_json::Value::from(name));
        };
        let period = crate::render::post::temporal::JITTER.len();
        let settled = |frame: &mut dyn FnMut(Shot) -> Vec<f32>, name: &str| {
            quality(name);
            for _ in 0..40 * period {
                frame(Shot::default().warm());
            }
            (0..period).fold(vec![0.0; 128 * 128], |sum, _| {
                let image = frame(Shot::default());
                sum.iter()
                    .zip(&image)
                    .map(|(a, b)| a + b / period as f32)
                    .collect::<Vec<f32>>()
            })
        };
        let apart = |a: &[f32], b: &[f32]| {
            let (mut off, mut total) = (0.0, 0.0);
            for (a, b) in a.iter().zip(b) {
                off += (a - b).abs();
                total += a;
            }
            off / total.max(1e-6)
        };
        quality("ultra");
        let Some(mut fresh) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let full = settled(&mut fresh, "ultra");
        drop(fresh);
        quality("high");
        let Some(mut frame) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let half = settled(&mut frame, "high");
        let full_switched = settled(&mut frame, "ultra");
        let half_again = settled(&mut frame, "high");
        let level: f32 = full.iter().sum();
        assert!(level > 100.0, "the floor reflects little: {level:.1}");
        let (to_full, back) = (apart(&full, &full_switched), apart(&half, &half_again));
        eprintln!(
            "settled reflection off by {to_full:.4} switched to full scale, {back:.4} back at half"
        );
        assert!(
            to_full < 0.05,
            "switched to full scale the reflection is off by {to_full:.4}"
        );
        assert!(back < 0.05, "back at half scale it is off by {back:.4}");
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn reflection_level_ignores_ray_count() {
        let Some(mut frame) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let mut level = |rays: u32| {
            let shot = Shot {
                rays: Some(rays),
                ..Default::default()
            };
            frame(Shot {
                fresh: true,
                skip_readback: true,
                ..shot
            });
            for _ in 0..40 * period {
                frame(shot.warm());
            }
            (0..period)
                .map(|_| frame(shot).iter().sum::<f32>())
                .sum::<f32>()
                / period as f32
        };
        let one = level(1);
        assert!(one > 100.0, "the floor reflects little: {one:.1}");
        for rays in [2, 4] {
            let more = level(rays);
            eprintln!("settled reflection {one:.0} with 1 ray, {more:.0} with {rays}");
            assert!(
                (more / one - 1.0).abs() < 0.05,
                "{rays} rays settle at {more:.0}, 1 ray at {one:.0}"
            );
        }
    }

    #[cfg(feature = "render-reflections")]
    fn shared_ray_light_on(
        frame: &mut impl FnMut(Shot) -> Vec<f32>,
        side: u32,
        share: u32,
    ) -> [Vec<f32>; 3] {
        let side = side as usize;
        let cell = side / 64;
        let cells = |picture: &[f32]| {
            let mut sums = vec![0.0_f32; 64 * 64];
            for (at, light) in picture.iter().enumerate() {
                sums[at / side / cell * 64 + at % side / cell] += light / (cell * cell) as f32;
            }
            sums
        };
        let period = crate::render::post::temporal::JITTER.len();
        let shot = |shift| Shot {
            shift,
            share: Some(share),
            ..Default::default()
        };
        let end = 12.0 * cell as f32;
        let mut settle = |shift: f32, reset_phase: bool| {
            if reset_phase {
                frame(Shot {
                    reset_phase: true,
                    ..shot(shift).warm()
                });
            }
            for _ in 0..12 * period {
                frame(shot(shift).warm());
            }
            let mut mean = vec![0.0; 64 * 64];
            for _ in 0..2 * period {
                for (mean, light) in mean.iter_mut().zip(cells(&frame(shot(shift)))) {
                    *mean += light / (2 * period) as f32;
                }
            }
            mean
        };
        let arrived = settle(end, true);
        let still = settle(0.0, false);
        for i in 0..12 {
            frame(shot(end / 12.0 * i as f32).warm());
        }
        let moved = cells(&frame(shot(end)));
        [still, arrived, moved]
    }

    #[cfg(feature = "render-reflections")]
    fn shared_ray_light(side: u32, reflectance: f32, share: u32) -> Option<[Vec<f32>; 3]> {
        let mut frame = reflecting_at(side, Reflector::Floor, reflectance, 8, true)?;
        Some(shared_ray_light_on(&mut frame, side, share))
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn shared_glossy_rays_beat_half_resolution() {
        let Some([still, arrived, _]) = shared_ray_light(512, 0.5, 1) else {
            return;
        };
        let score = |light: &[Vec<f32>; 3]| {
            let apart = |picture: &[f32], truth: &[f32]| {
                let (mut off, mut total) = (0.0, 0.0);
                for y in 33..50 {
                    for x in 14..46 {
                        off += (picture[y * 64 + x] - truth[y * 64 + x]).abs();
                        total += truth[y * 64 + x];
                    }
                }
                off / total
            };
            let level = light[0].iter().sum::<f32>() / still.iter().sum::<f32>();
            [apart(&light[0], &still), apart(&light[2], &arrived), level]
        };
        let half = score(&shared_ray_light(128, 0.5, 1).expect("a device, as before"));
        let mut frame_256 =
            reflecting_at(256, Reflector::Floor, 0.5, 8, true).expect("a device, as before");
        for share in [2, 4] {
            let shared = score(&shared_ray_light_on(&mut frame_256, 256, share));
            eprintln!(
                "still, moved, level: 1 in {share} rays {shared:?}, half the resolution {half:?}"
            );
            assert!(shared[0] < half[0] * 0.75 && shared[1] < half[1] * 0.75);
            assert!((shared[2] - 1.0).abs() < 0.03, "no light is lost");
        }
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn smooth_glossy_texels_cast_every_frame_when_rays_are_shared() {
        let Some(mut frame) = reflecting_at(256, Reflector::Floor, 0.9, 8, true) else {
            return;
        };
        let every = shared_ray_light_on(&mut frame, 256, 1);
        let shared = shared_ray_light_on(&mut frame, 256, 4);
        let apart = |a: &[f32], b: &[f32]| {
            let off: f32 = a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum();
            off / a.iter().sum::<f32>()
        };
        let [still, moved] = [0, 2].map(|at| apart(&every[at], &shared[at]));
        eprintln!("shared rays differ by {still:.4} of the light, {moved:.4} moving");
        assert!(
            still < 0.01 && moved < 0.01,
            "{still:.4}, {moved:.4} moving"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn glossy_reflection_keeps_bright_light() {
        let Some(mut frame) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        let mut level = |shot: Shot| {
            frame(Shot {
                fresh: true,
                skip_readback: true,
                ..shot
            });
            for _ in 0..40 * period {
                frame(shot.warm());
            }
            (0..period)
                .map(|_| frame(shot).iter().sum::<f32>())
                .sum::<f32>()
                / period as f32
        };
        let bars = level(Shot::default());
        let wall = level(Shot {
            lit: true,
            ..Default::default()
        });
        let share = bars / wall;
        eprintln!("bars reflect {share:.3} of the lit wall's light");
        assert!(
            (0.45..0.55).contains(&share),
            "bars reflect {share:.3} of the lit wall's light"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn settled_metal_reflections_resist_pulsing() {
        let Some(mut frame) = reflecting(Reflector::Strips(0.7), 0.0, 8, true) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        for _ in 0..40 * period {
            frame(Shot::default().warm());
        }

        let mut patches = [[0.0f32; 32]; 40];
        for cycle in &mut patches {
            for _ in 0..period {
                let image = frame(Shot::default());
                for (i, patch) in cycle.iter_mut().enumerate() {
                    let left = 32 + (i % 8) * 8;
                    let top = 68 + (i / 8) * 8;
                    for y in top..top + 8 {
                        let start = y * 128 + left;
                        *patch +=
                            image[start..start + 8].iter().sum::<f32>() / (64 * period) as f32;
                    }
                }
            }
        }
        let mut light = 0.0;
        let mut pulse = 0.0;
        for i in 0..patches[0].len() {
            let values = patches.iter().map(|cycle| cycle[i]);
            light += values.clone().sum::<f32>() / patches.len() as f32;
            pulse += values.clone().fold(0.0, f32::max) - values.fold(f32::MAX, f32::min);
        }
        assert!(light > 1.0, "the metal strips barely reflect the bars");
        assert!(
            pulse < 0.015 * light,
            "patch brightness varied by {:.2}%",
            100.0 * pulse / light
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn glossy_reflections_are_temporally_stable() {
        let Some(mut frame) = reflected_bars(0.5, 8, false) else {
            return;
        };
        let mut change = |keep: bool| {
            let shot = Shot {
                fresh: !keep,
                ..Default::default()
            };
            for _ in 0..320 {
                frame(shot.warm());
            }
            let period = crate::render::post::temporal::JITTER.len();
            let frames: Vec<_> = (0..2 * period).map(|_| frame(shot)).collect();
            let mut total = 0.0;
            let mut level = 0.0;
            for (a, b) in frames.iter().zip(&frames[period..]) {
                for (before, after) in a.iter().zip(b) {
                    total += (after - before).abs();
                    level += before;
                }
            }
            total / level.max(1e-6)
        };
        let traced = change(false);
        let kept = change(true);
        eprintln!(
            "reflected light's change per jitter cycle: {kept:.4} kept, {traced:.4} as traced"
        );
        assert!(
            traced > 0.02,
            "the glossy floor's rays should be noisy: {traced:.4}"
        );
        assert!(
            kept < traced * 0.04,
            "reflection variation per jitter cycle: {kept:.4} with history, {traced:.4} without"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn fine_reflections_resist_jitter() {
        let Some(mut frame) = reflected_bars(0.9, 16, false) else {
            return;
        };
        for (reflectance, min_contrast) in [(0.9, 1.0), (0.75, 0.8), (0.65, 0.5)] {
            let base = Shot {
                reflectance: Some(reflectance),
                ..Default::default()
            };
            frame(Shot {
                fresh: true,
                ..base.warm()
            });
            for _ in 0..96 {
                frame(base.warm());
            }
            for step in [0, 1] {
                let images: Vec<_> = (0..32)
                    .map(|i| {
                        frame(Shot {
                            shift: (step * i) as f32,
                            ..base
                        })
                    })
                    .collect();
                let (mut change, mut contrast, mut total) = (0.0, 0.0, 0.0);
                for i in 9..32 {
                    for y in 65..100 {
                        for x in 28..92 {
                            let at = y * 128 + x + step * i;
                            let value = images[i][at];
                            change += (value - images[i - 1][at - step]).abs();
                            contrast += (value - images[i][at - 4]).abs();
                            total += value;
                        }
                    }
                }
                let change = change / total;
                let contrast = contrast / total;
                eprintln!(
                    "{reflectance} at {step} px/frame, change {change:.4}, contrast {contrast:.4}"
                );
                assert!(change < 0.04, "reflected bars flickered by {change:.4}");
                assert!(contrast > min_contrast, "reflected contrast {contrast:.4}");
            }
        }
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn mirror_rejects_glossy_history() {
        let Some(mut frame) = reflected_bars(0.5, 16, false) else {
            return;
        };
        for _ in 0..64 {
            frame(Shot::default().warm());
        }
        let glossy = frame(Shot::default());
        let mirror = Shot {
            polished: true,
            ..Default::default()
        };
        let switched = frame(mirror);
        for _ in 1..32 {
            frame(mirror.warm());
        }
        let reference = frame(Shot {
            fresh: true,
            ..mirror
        });
        let mut changed = 0.0;
        let mut retained = 0.0;
        for at in (65..100).flat_map(|y| (28..92).map(move |x| y * 128 + x)) {
            changed += (glossy[at] - reference[at]).abs();
            retained += (switched[at] - reference[at]).abs();
        }
        assert!(changed > 100.0, "the material change has little effect");
        assert!(
            retained < 0.05 * changed,
            "glossy history left {:.2} of the change",
            retained / changed
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn moving_reflector_tracks_history() {
        let Ok(mut gfx) = Gfx::new_offscreen(128, 128) else {
            eprintln!("skipping: no compatible GPU adapter");
            return;
        };
        if crate::settings::current().profile().reflection_steps == 0 || scene_multisampled() {
            eprintln!("skipping: this preset traces no screen reflections");
            return;
        }
        gfx.set_temporal_accumulation(true);
        if !gfx.temporal.enabled() {
            eprintln!("skipping: this process does not resolve temporally");
            return;
        }
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let block = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(block.clone());
        let mut plate = GpuMesh::new(
            &gfx,
            block.clone(),
            None,
            [0.3, 0.3, 0.3, 1.0],
            [1.0; 2],
            false,
            0,
        );
        plate.set_material(1, "");
        plate.set_reflectance(0.5);
        let mut bars = Vec::new();
        for index in 0..8 {
            let shade = if index % 2 == 0 {
                [4.0, 4.0, 4.0, 1.0]
            } else {
                [0.02, 0.02, 0.02, 1.0]
            };
            let mut bar = GpuMesh::new(&gfx, block.clone(), None, shade, [1.0; 2], false, 0);
            bar.set_material(2, "");
            bar.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(
                    2.0 * (index as f32 + 0.5) - 8.0,
                    4.0,
                    -6.0,
                )) * glam::Mat4::from_scale(glam::Vec3::new(2.0, 8.0, 1.0)),
            );
            bars.push(bar);
        }
        let eye = glam::Vec3::new(0.0, 3.0, 9.0);
        let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 200.0)
            * glam::camera::rh::view::look_at_mat4(
                eye,
                glam::Vec3::new(0.0, 0.0, -2.0),
                glam::Vec3::Y,
            );
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.camera_pos = eye.extend(1024.0).to_array();
        camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
        camera.key_color = [1.0, 1.0, 1.0, 0.5];
        camera.sun_dir = [0.3, 0.8, 0.5, 0.0];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        camera.local_meta = [0.0, 0.0, 1.0, 0.0];
        let sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            settings: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let readback = buffers::readback(&gfx.device, "moving_reflector_readback", 128 * 128 * 8);
        let mut draw = |y: f32, fresh: bool| {
            plate.write_model(
                &gfx,
                glam::Mat4::from_translation(glam::Vec3::new(0.0, y - 0.5, 0.0))
                    * glam::Mat4::from_scale(glam::Vec3::new(12.0, 1.0, 8.0)),
            );
            if fresh {
                gfx.screen_space.reflections.history_valid.set(false);
            }
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.render(
                std::iter::once(&plate).chain(&bars),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                gfx.screen_space.reflections.last_resolved().as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(128 * 8),
                        rows_per_image: Some(128),
                    },
                },
                wgpu::Extent3d {
                    width: 128,
                    height: 128,
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit(Some(encoder.finish()));
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let light: Vec<f32> = readback
                .slice(..)
                .get_mapped_range()
                .expect("mapped readback")
                .as_chunks::<8>()
                .0
                .iter()
                .map(|texel| {
                    let ch = |at| half::f16::from_le_bytes([texel[at], texel[at + 1]]).to_f32();
                    ch(0) + ch(2) + ch(4)
                })
                .collect();
            readback.unmap();
            light
        };
        let period = crate::render::post::temporal::JITTER.len();
        let steps = 4 * period;
        let y_at = |i: usize| -1.2 + 0.08 * i as f32;
        let mut measure = |fresh: bool| {
            let mut run = |warmup: usize| {
                for _ in 0..warmup {
                    draw(y_at(0), fresh);
                }
                (0..steps).map(|i| draw(y_at(i), fresh)).collect::<Vec<_>>()
            };
            let first = run(2 * period);
            let second = run(3 * period);
            let (mut noise, mut level) = (0.0, 0.0);
            for k in 2 * period..steps {
                let y = y_at(k);
                let clip = view_proj * glam::Vec4::new(0.0, y, 0.0, 1.0);
                let cy = ((0.5 - 0.5 * (clip.y / clip.w)) * 128.0) as usize;
                for row in cy.saturating_sub(4)..(cy + 4).min(120) {
                    for x in 32..96 {
                        let at = row * 128 + x;
                        noise += (first[k][at] - second[k][at]).abs() / std::f32::consts::SQRT_2;
                        level += 0.5 * (first[k][at] + second[k][at]);
                    }
                }
            }
            noise / level.max(1e-6)
        };
        let fresh_noise = measure(true);
        let kept_noise = measure(false);
        eprintln!("moving reflector noise: {kept_noise:.4} kept vs {fresh_noise:.4} fresh");
        assert!(
            kept_noise < fresh_noise * 0.4,
            "moving reflector lost temporal history: {kept_noise:.4} vs fresh {fresh_noise:.4}"
        );
    }

    #[cfg(feature = "render-reflections")]
    #[test]
    fn contact_reflection_stays_sharp() {
        let Some(mut frame) = reflecting_at(256, Reflector::Floor, 0.5, 16, true) else {
            return;
        };
        let period = crate::render::post::temporal::JITTER.len();
        for _ in 0..16 * period {
            frame(Shot::default().warm());
        }
        let image = (0..period).fold(vec![0.0_f32; 256 * 256], |sum, _| {
            let f = frame(Shot::default());
            sum.iter()
                .zip(&f)
                .map(|(a, b)| a + b / period as f32)
                .collect()
        });
        let band_contrast = |rows: std::ops::Range<usize>| {
            let (mut diff, mut total) = (0.0_f32, 0.0_f32);
            for y in rows {
                for x in 72..184 {
                    let at = y * 256 + x;
                    diff += (image[at] - image[at - 8]).abs();
                    total += image[at];
                }
            }
            diff / total.max(1e-6)
        };
        let contact = band_contrast(118..126);
        let far = band_contrast(175..195);
        eprintln!("glossy bar contrast: contact {contact:.3} vs far {far:.3}");
        assert!(
            contact > far * 1.4 && contact > 0.45,
            "contact reflection blurred: contact {contact:.3}, far {far:.3}"
        );
    }

    fn floor_and_wall(
        glow: Option<[f32; 4]>,
    ) -> Option<([usize; 2], impl FnMut(bool) -> Vec<[f32; 4]>)> {
        let Ok(mut gfx) = Gfx::new_offscreen(128, 128) else {
            eprintln!("skipping: no compatible GPU adapter");
            return None;
        };
        if !crate::settings::current().profile().ambient_occlusion {
            eprintln!("skipping: this preset draws no occlusion");
            return None;
        }
        gfx.set_temporal_accumulation(glow.is_some());
        let (vertices, indices) = crate::mesh::cuboid(glam::Vec3::ONE);
        let block = Geometry::new(&gfx, &vertices, &indices);
        let particles = ParticleBatcher::new(block.clone());
        let mut floor = GpuMesh::new(
            &gfx,
            block.clone(),
            None,
            [0.5, 0.5, 0.5, 1.0],
            [1.0; 2],
            false,
            0,
        );
        floor.set_material(1, "");
        floor.write_model(
            &gfx,
            Mat4::from_translation(glam::Vec3::new(0.0, -0.5, 0.0))
                * Mat4::from_scale(glam::Vec3::new(40.0, 1.0, 40.0)),
        );
        let wall_color = glow.unwrap_or([0.5, 0.5, 0.5, 1.0]);
        let mut wall = GpuMesh::new(&gfx, block, None, wall_color, [1.0; 2], false, 0);
        wall.set_material(if glow.is_some() { 2 } else { 1 }, "");
        wall.write_model(
            &gfx,
            Mat4::from_translation(glam::Vec3::new(0.0, 5.0, -6.0))
                * Mat4::from_scale(glam::Vec3::new(40.0, 10.0, 1.0)),
        );
        let eye = glam::Vec3::new(0.0, 7.0, 9.0);
        let view_proj = perspective_reverse_z(1.0, 1.0, 0.1, 200.0)
            * glam::camera::rh::view::look_at_mat4(
                eye,
                glam::Vec3::new(0.0, 0.0, -4.0),
                glam::Vec3::Y,
            );
        let mut camera = CameraUniforms::zeroed();
        camera.view_proj = view_proj.to_cols_array_2d();
        camera.camera_pos = eye.extend(1024.0).to_array();
        camera.lighting_params = [1.0, 0.0, 1.0, 1.0];
        camera.key_color = [0.0, 0.0, 0.0, 0.5];
        camera.fog_params = [1.0e6, 1.0e6, 0.0, 0.0];
        camera.local_meta = [0.0, 0.0, 1.0, 0.0];
        let sky = SkyUniforms {
            ndc_to_ray: sky_ray_matrix(view_proj),
            settings: [1.0, 0.0, 0.0, 0.0],
            ..Default::default()
        };
        let [width, height] = gfx.screen_space.light_size;
        let readback = buffers::readback(
            &gfx.device,
            "screen_light_readback",
            u64::from(width * height * 8),
        );
        let draw = move |fresh: bool| {
            if fresh {
                gfx.screen_space.light_history_valid.set(false);
            }
            gfx.write_frame_uniforms(&camera, &sky);
            gfx.render(
                [&floor, &wall].into_iter(),
                None,
                &particles,
                &GuiRenderData::default(),
                eye,
                view_proj,
                effects::PostProcess::default(),
                None,
            )
            .expect("offscreen frame");
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                gfx.screen_space.light_history.light.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(width * 8),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            gfx.queue.submit(Some(encoder.finish()));
            readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let light = readback
                .slice(..)
                .get_mapped_range()
                .expect("mapped readback")
                .as_chunks::<8>()
                .0
                .iter()
                .map(|texel| {
                    [0, 2, 4, 6]
                        .map(|at| half::f16::from_le_bytes([texel[at], texel[at + 1]]).to_f32())
                })
                .collect();
            readback.unmap();
            light
        };
        Some(([width as usize, height as usize], draw))
    }

    #[test]
    fn disoccluded_occlusion_smooths_spatial_noise() {
        let Some(([w, h], mut draw)) = floor_and_wall(None) else {
            return;
        };
        let mut roughness = 0.0_f32;
        let mut min_crease = 1.0_f32;
        let mut open_mean = 0.0_f32;
        let frames = 8;
        for _ in 0..frames {
            let light = draw(true);
            let visible = |x: usize, y: usize| light[y * w + x][3];
            let mut sum_diff = 0.0_f32;
            let mut count = 0_usize;
            for y in (h / 3)..(h * 3 / 4) {
                for x in (w / 4)..(w * 3 / 4 - 1) {
                    let (a, b) = (visible(x, y), visible(x + 1, y));
                    if a < 0.98 && b < 0.98 {
                        sum_diff += (a - b).abs();
                        count += 1;
                    }
                    min_crease = min_crease.min(a);
                }
            }
            roughness += sum_diff / count.max(1) as f32 / frames as f32;
            open_mean += (w / 4..w * 3 / 4)
                .map(|x| visible(x, h * 4 / 5))
                .sum::<f32>()
                / (w / 2 * frames) as f32;
        }
        eprintln!(
            "fresh AO spatial roughness {roughness:.4}, crease min {min_crease:.3}, open {open_mean:.3}"
        );
        assert!(
            min_crease < open_mean * 0.85,
            "fresh AO crease washed out: {min_crease:.3} vs open {open_mean:.3}"
        );
        assert!(
            roughness < 0.005,
            "fresh AO spatial roughness too high: {roughness:.4}"
        );
    }

    #[test]
    fn saturated_and_white_bounces_share_retention() {
        if !crate::settings::current().profile().screen_space_indirect {
            eprintln!("skipping: this preset gathers no indirect light");
            return;
        }
        let blue_bounce = |wall: [f32; 4]| {
            let ([w, h], mut draw) = floor_and_wall(Some(wall))?;
            for _ in 0..16 {
                draw(false);
            }
            let light = draw(false);
            let floor = (h / 2..h * 3 / 4).flat_map(|y| (w / 4..w * 3 / 4).map(move |x| y * w + x));
            Some(floor.map(|at| light[at][2]).sum::<f32>())
        };
        let Some(white) = blue_bounce([200.0, 200.0, 200.0, 1.0]) else {
            return;
        };
        let blue = blue_bounce([0.0, 0.0, 200.0, 1.0]).expect("a device, as before");
        eprintln!("blue bounced: {blue:.2} by a blue wall, {white:.2} by a white one");
        assert!(white > 0.0, "the wall bounces no light");
        assert!(blue < 1.1 * white, "{blue:.2} by blue, {white:.2} by white");
    }

    #[test]
    fn orthographic_has_no_depth_terms() {
        let projection = orthographic_reverse_z(-10.0, 10.0, -10.0, 10.0, 0.1, 500.0);
        assert!(projection_depth_terms(projection).is_none());
    }

    #[test]
    fn screen_space_gi_and_motion_tile_shaders_validate() {
        let gi_screen = wgsl_join!(
            wgsl!("camera_uniforms"),
            wgsl!("screen_trace"),
            wgsl!("gi_common"),
            wgsl!("gi_gather"),
            wgsl!("gi_screen"),
        );
        let motion_tiles = wgsl!("motion_tiles");
        for source in [gi_screen, motion_tiles] {
            let source: &str = source;
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|error| panic!("{}", error.emit_to_string(source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|error| panic!("{error:?}"));
        }
    }
}
