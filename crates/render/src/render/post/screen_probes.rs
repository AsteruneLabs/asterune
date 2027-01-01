#[cfg(feature = "render-reflections")]
use std::cell::{Cell, RefCell};

#[cfg(feature = "render-reflections")]
use bytemuck::{Pod, Zeroable};
#[cfg(feature = "render-reflections")]
use glam::Mat4;

#[cfg(feature = "render-reflections")]
use crate::render::gfx::pipeline_cache;
#[cfg(feature = "render-reflections")]
use crate::render::layout::{self, Shape};
#[cfg(feature = "render-reflections")]
use crate::render::{bind, buffers};

/// Pixels a side a screen probe stands for. Must match `screen_probes.wgsl`
/// and `world.wgsl`.
#[cfg(feature = "render-reflections")]
pub(crate) const SCREEN_PROBE_TILE: u32 = 16;
#[cfg(feature = "render-reflections")]
const SCREEN_PROBE_RAYS: f32 = 64.0;
#[cfg(feature = "render-reflections")]
const SCREEN_PROBE_HISTORY: f32 = 0.9;
#[cfg(feature = "render-reflections")]
const LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
#[cfg(feature = "render-reflections")]
const GEO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[cfg(feature = "render-reflections")]
struct ScreenProbeParams {
    ndc_to_world: [[f32; 4]; 4],
    history_view_proj: [[f32; 4]; 4],
    shape: [f32; 4],
}

#[cfg(feature = "render-reflections")]
struct ProbeTargets {
    size: [u32; 2],
    out_light: wgpu::Texture,
    out_geo: wgpu::Texture,
    filtered: wgpu::Texture,
    light: wgpu::Texture,
    geo: wgpu::Texture,
    history_light: wgpu::Texture,
    history_geo: wgpu::Texture,
    light_view: wgpu::TextureView,
    geo_view: wgpu::TextureView,
}

#[cfg(feature = "render-reflections")]
impl ProbeTargets {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let size = if screen_probes_wanted() {
            [
                width.max(1).div_ceil(SCREEN_PROBE_TILE),
                height.max(1).div_ceil(SCREEN_PROBE_TILE),
            ]
        } else {
            [1, 1]
        };
        let texture = |label: &str, format: wgpu::TextureFormat, storage: bool| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | if storage {
                        wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC
                    } else {
                        wgpu::TextureUsages::COPY_DST
                    },
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let out_light = texture("screen_probe_light_out", LIGHT_FORMAT, true);
        let out_geo = texture("screen_probe_geo_out", GEO_FORMAT, true);
        let filtered = texture("screen_probe_light_filtered", LIGHT_FORMAT, true);
        let light = texture("screen_probe_light", LIGHT_FORMAT, false);
        let geo = texture("screen_probe_geo", GEO_FORMAT, false);
        let history_light = texture("screen_probe_light_history", LIGHT_FORMAT, false);
        let history_geo = texture("screen_probe_geo_history", GEO_FORMAT, false);
        Self {
            size,
            out_light,
            out_geo,
            filtered,
            light_view: light.create_view(&Default::default()),
            geo_view: geo.create_view(&Default::default()),
            light,
            geo,
            history_light,
            history_geo,
        }
    }
}

#[cfg(feature = "render-reflections")]
pub(crate) struct ScreenProbes {
    pipeline: wgpu::ComputePipeline,
    filter_pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    filter_layout: wgpu::BindGroupLayout,
    filter_bind_group: wgpu::BindGroup,
    pub(crate) gi_layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    targets: ProbeTargets,
    bind_group: wgpu::BindGroup,
    pub(crate) gi_group: RefCell<Option<(u32, wgpu::BindGroup)>>,
    pub(crate) valid: Cell<bool>,
    history_view_proj: Cell<Option<Mat4>>,
}

#[cfg(feature = "render-reflections")]
pub(crate) fn screen_probes_wanted() -> bool {
    use std::sync::OnceLock;
    static WANTED: OnceLock<bool> = OnceLock::new();
    *WANTED.get_or_init(|| asterune_env::SCREEN_PROBES.flag())
}

#[cfg(feature = "render-reflections")]
impl ScreenProbes {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        surface: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_probe_bgl"),
            entries: &[
                layout::uniform(0, compute),
                layout::texture(1, compute).uint(),
                layout::texture(2, compute).unfilterable(),
                layout::texture(3, compute).unfilterable(),
                layout::storage_texture(4, compute, LIGHT_FORMAT),
                layout::storage_texture(5, compute, GEO_FORMAT),
            ],
        });
        let gi_layout = crate::render::lighting::dynamic_gi::gi_reflection_layout(device);
        let shader = crate::render::builtin_shaders::module(
            device,
            "screen_probe_shader",
            [
                wgsl!("camera_uniforms"),
                wgsl!("screen_trace"),
                &crate::render::lighting::dynamic_gi::gi_reflection_source(),
                wgsl!("screen_probes"),
            ]
            .concat(),
        );
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("screen_probe_trace"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("screen_probe_layout"),
                    bind_group_layouts: &[Some(camera_bgl), Some(&layout), Some(&gi_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("trace_probes"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let filter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen_probe_filter_bgl"),
            entries: &[
                layout::texture(6, compute).unfilterable(),
                layout::texture(7, compute).unfilterable(),
                layout::storage_texture(8, compute, LIGHT_FORMAT),
            ],
        });
        let filter_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("screen_probe_filter"),
            layout: Some(
                &device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("screen_probe_filter_layout"),
                    bind_group_layouts: &[Some(camera_bgl), Some(&filter_layout)],
                    immediate_size: 0,
                }),
            ),
            module: &shader,
            entry_point: Some("filter_probes"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let params = buffers::uniform(
            device,
            "screen_probe_params",
            size_of::<ScreenProbeParams>() as u64,
        );
        let targets = ProbeTargets::new(device, width, height);
        let bind_group = Self::bind_group(device, &layout, &params, surface, &targets);
        let filter_bind_group = Self::filter_bind_group(device, &filter_layout, &targets);
        Self {
            pipeline,
            filter_pipeline,
            filter_layout,
            filter_bind_group,
            layout,
            gi_layout,
            params,
            targets,
            bind_group,
            gi_group: RefCell::new(None),
            valid: Cell::new(false),
            history_view_proj: Cell::new(None),
        }
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        params: &wgpu::Buffer,
        surface: &wgpu::TextureView,
        targets: &ProbeTargets,
    ) -> wgpu::BindGroup {
        let history_light = targets.history_light.create_view(&Default::default());
        let history_geo = targets.history_geo.create_view(&Default::default());
        let out_light = targets.out_light.create_view(&Default::default());
        let out_geo = targets.out_geo.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen_probe_bg"),
            layout,
            entries: &[
                bind::buffer(0, params),
                bind::view(1, surface),
                bind::view(2, &history_light),
                bind::view(3, &history_geo),
                bind::view(4, &out_light),
                bind::view(5, &out_geo),
            ],
        })
    }

    fn filter_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        targets: &ProbeTargets,
    ) -> wgpu::BindGroup {
        let traced = targets.out_light.create_view(&Default::default());
        let geo = targets.out_geo.create_view(&Default::default());
        let filtered = targets.filtered.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen_probe_filter_bg"),
            layout,
            entries: &[
                bind::view(6, &traced),
                bind::view(7, &geo),
                bind::view(8, &filtered),
            ],
        })
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        surface: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.targets = ProbeTargets::new(device, width, height);
        self.bind_group =
            Self::bind_group(device, &self.layout, &self.params, surface, &self.targets);
        self.filter_bind_group =
            Self::filter_bind_group(device, &self.filter_layout, &self.targets);
        self.valid.set(false);
        self.history_view_proj.set(None);
    }

    pub(crate) fn light_view(&self) -> &wgpu::TextureView {
        &self.targets.light_view
    }

    pub(crate) fn geo_view(&self) -> &wgpu::TextureView {
        &self.targets.geo_view
    }

    pub(crate) fn trace(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        camera_bg: &wgpu::BindGroup,
        gi_group: &wgpu::BindGroup,
        view_proj: Mat4,
        frame: u32,
    ) {
        let history = self.history_view_proj.get();
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::bytes_of(&ScreenProbeParams {
                ndc_to_world: view_proj.inverse().to_cols_array_2d(),
                history_view_proj: history.unwrap_or(view_proj).to_cols_array_2d(),
                shape: [
                    (frame % 65_536) as f32,
                    SCREEN_PROBE_RAYS,
                    if history.is_some() { 1.0 } else { 0.0 },
                    SCREEN_PROBE_HISTORY,
                ],
            }),
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("screen_probe_trace"),
                timestamp_writes: crate::render::gpu_scopes::compute("screen_probe_trace"),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, camera_bg, &[]);
            pass.set_bind_group(1, &self.bind_group, &[]);
            pass.set_bind_group(2, gi_group, &[]);
            let [width, height] = self.targets.size;
            pass.dispatch_workgroups(width, height, 1);
            pass.set_pipeline(&self.filter_pipeline);
            pass.set_bind_group(1, &self.filter_bind_group, &[]);
            pass.dispatch_workgroups(width.div_ceil(8), height.div_ceil(8), 1);
        }
        let extent = wgpu::Extent3d {
            width: self.targets.size[0],
            height: self.targets.size[1],
            depth_or_array_layers: 1,
        };
        let targets = &self.targets;
        for (from, to) in [
            (&targets.out_light, &targets.history_light),
            (&targets.out_geo, &targets.history_geo),
            (&targets.filtered, &targets.light),
            (&targets.out_geo, &targets.geo),
        ] {
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), extent);
        }
        self.history_view_proj.set(Some(view_proj));
        self.valid.set(true);
    }

    pub(crate) fn forget(&self) {
        self.valid.set(false);
        self.history_view_proj.set(None);
    }
}

#[cfg(not(feature = "render-reflections"))]
pub(crate) struct ScreenProbes {
    light_view: wgpu::TextureView,
    geo_view: wgpu::TextureView,
}

#[cfg(not(feature = "render-reflections"))]
impl ScreenProbes {
    pub(crate) fn new(
        device: &wgpu::Device,
        _camera_bgl: &wgpu::BindGroupLayout,
        _surface: &wgpu::TextureView,
        _width: u32,
        _height: u32,
    ) -> Self {
        let view = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        Self {
            light_view: view(
                "screen_probe_light_stand_in",
                wgpu::TextureFormat::Rgba16Float,
            ),
            geo_view: view(
                "screen_probe_geo_stand_in",
                wgpu::TextureFormat::Rgba32Float,
            ),
        }
    }

    pub fn resize(
        &mut self,
        _device: &wgpu::Device,
        _surface: &wgpu::TextureView,
        _width: u32,
        _height: u32,
    ) {
    }

    pub(crate) fn light_view(&self) -> &wgpu::TextureView {
        &self.light_view
    }

    pub(crate) fn geo_view(&self) -> &wgpu::TextureView {
        &self.geo_view
    }
}
