use std::cell::Cell;

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

const CAUSTIC_SIZE: u32 = 512;
const CAUSTIC_SOURCES: u32 = CAUSTIC_SIZE * 3 / 2;
const SPLAT_SOURCES: u32 = 32;
const CAUSTIC_MIPS: u32 = CAUSTIC_SIZE.ilog2() + 1;
const DRIFT_WRAP: f32 = 64.0;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CausticParams {
    grid: [f32; 4],
    sun: [f32; 4],
}

/// What the shaders that read the tile need: `[current's offset x, z (m),
/// unused, active]`. Must match `caustic_window` in `lighting.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CausticWindow {
    window: [f32; 4],
}

pub(crate) struct Caustics {
    splat: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    downsample: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    mip_groups: Vec<(wgpu::BindGroup, u32)>,
    photons: wgpu::Buffer,
    params: wgpu::Buffer,
    pub(crate) window: wgpu::Buffer,
    pub(crate) view: wgpu::TextureView,
    pub(crate) pending: Cell<Option<(glam::Vec3, glam::Vec3, f32, [f32; 3])>>,
    last_baked: Cell<Option<([u32; 3], f32)>>,
}

impl Caustics {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("caustics"),
            size: wgpu::Extent3d {
                width: CAUSTIC_SIZE,
                height: CAUSTIC_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: CAUSTIC_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let level = |mip: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let shader = crate::render::builtin_shaders::module(device, "caustics", wgsl!("caustics"));
        let compute = wgpu::ShaderStages::COMPUTE;
        let tile_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("caustics"),
            entries: &[
                layout::uniform(0, compute),
                layout::storage_texture(1, compute, FORMAT),
                layout::storage_mut(2, compute),
            ],
        });
        let mip_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("caustics_mips"),
            entries: &[
                layout::texture(3, compute).unfilterable(),
                layout::storage_texture(4, compute, FORMAT),
            ],
        });
        let pipeline = |layout: &wgpu::BindGroupLayout, entry: &str| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("caustics"),
                bind_group_layouts: &[Some(layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let splat = pipeline(&tile_layout, "splat");
        let resolve = pipeline(&tile_layout, "resolve");
        let downsample = pipeline(&mip_layout, "downsample");
        let params = buffers::uniform(
            device,
            "caustic_params",
            std::mem::size_of::<CausticParams>() as u64,
        );
        let window = buffers::uniform(
            device,
            "caustic_window",
            std::mem::size_of::<CausticWindow>() as u64,
        );
        let photons = buffers::storage(
            device,
            "caustic_photons",
            u64::from(CAUSTIC_SIZE * CAUSTIC_SIZE * 4),
        );
        let top = level(0);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("caustics"),
            layout: &tile_layout,
            entries: &[
                bind::buffer(0, &params),
                bind::view(1, &top),
                bind::buffer(2, &photons),
            ],
        });
        let mip_groups = (1..CAUSTIC_MIPS)
            .map(|mip| {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("caustics_mip"),
                    layout: &mip_layout,
                    entries: &[bind::view(3, &level(mip - 1)), bind::view(4, &level(mip))],
                });
                (group, (CAUSTIC_SIZE >> mip).max(1))
            })
            .collect();
        Self {
            splat,
            resolve,
            downsample,
            bind_group,
            mip_groups,
            photons,
            params,
            window,
            view,
            pending: Cell::new(None),
            last_baked: Cell::new(None),
        }
    }

    pub(crate) fn run(&self, queue: &wgpu::Queue, encoder: &mut wgpu::CommandEncoder) {
        let Some((_camera, sun, seconds, flow)) = self.pending.take() else {
            queue.write_buffer(
                &self.window,
                0,
                bytemuck::bytes_of(&CausticWindow { window: [0.0; 4] }),
            );
            return;
        };
        let drift = [
            (flow[0] * seconds).rem_euclid(DRIFT_WRAP),
            (flow[1] * seconds).rem_euclid(DRIFT_WRAP),
        ];
        queue.write_buffer(
            &self.window,
            0,
            bytemuck::bytes_of(&CausticWindow {
                window: [drift[0], drift[1], 0.0, 1.0],
            }),
        );
        const CAUSTIC_INTERVAL: f32 = 1.0 / 60.0;
        let sun_bits = [sun.x.to_bits(), sun.y.to_bits(), sun.z.to_bits()];
        if let Some((last_sun, last_seconds)) = self.last_baked.get()
            && last_sun == sun_bits
            && (1e-6..CAUSTIC_INTERVAL * 0.99).contains(&(seconds - last_seconds))
        {
            return;
        }
        self.last_baked.set(Some((sun_bits, seconds)));
        let params = CausticParams {
            grid: [CAUSTIC_SIZE as f32, CAUSTIC_SOURCES as f32, 1.0, seconds],
            sun: [sun.x, sun.y, sun.z, 0.0],
        };
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        encoder.clear_buffer(&self.photons, 0, None);
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("caustics"),
            timestamp_writes: crate::render::gpu_scopes::compute("caustics"),
        });
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_pipeline(&self.splat);
        pass.dispatch_workgroups(
            CAUSTIC_SOURCES.div_ceil(SPLAT_SOURCES),
            CAUSTIC_SOURCES.div_ceil(SPLAT_SOURCES),
            1,
        );
        pass.set_pipeline(&self.resolve);
        pass.dispatch_workgroups(CAUSTIC_SIZE.div_ceil(8), CAUSTIC_SIZE.div_ceil(8), 1);
        pass.set_pipeline(&self.downsample);
        for (group, size) in &self.mip_groups {
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), 1);
        }
    }
}
