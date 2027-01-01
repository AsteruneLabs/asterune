use std::cell::Cell;

use asterune_runtime::world::water::waves::{
    LOOP_SECONDS, OCEAN_CASCADES, OCEAN_SIZE, PATCH_SIZES, Sea, cascade_bands, spreading_exponents,
    spreading_normalization, wave_gravity,
};
use bytemuck::{Pod, Zeroable};

use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

pub(crate) const OCEAN_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const OCEAN_LAYERS: u32 = OCEAN_CASCADES as u32 * 2;
const OCEAN_MIPS: u32 = OCEAN_SIZE.ilog2() + 1;

const FOAM_DEVIATIONS: f32 = 0.92;
const FOAM_DEVIATIONS_PER_FOAM: f32 = 0.25;
const FOAM_GAIN: f32 = 2.5;
const FOAM_LIFETIME: f32 = 2.2;

/// Must match `OceanParams` in `shaders/ocean.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct OceanParams {
    cascades: [[f32; 4]; OCEAN_CASCADES],
    spectrum: [f32; 4],
    wind: [f32; 4],
    time: [f32; 4],
    foam: [f32; 4],
    spread: [f32; 4],
}

pub(crate) fn foam_threshold(choppiness: f32, slope_variance: f32, foam: f32) -> f32 {
    let deviation = choppiness.abs() * slope_variance.max(0.0).sqrt();
    let deviations = (FOAM_DEVIATIONS - FOAM_DEVIATIONS_PER_FOAM * (foam - 1.0)).clamp(0.4, 3.0);
    (1.0 - deviation * deviations).clamp(-1.0, 0.98)
}

pub(crate) struct OceanWaves {
    spectrum_pipeline: wgpu::ComputePipeline,
    rows_pipeline: wgpu::ComputePipeline,
    columns_pipeline: wgpu::ComputePipeline,
    mips_pipeline: wgpu::ComputePipeline,
    bind_group: wgpu::BindGroup,
    mip_bind_groups: Vec<wgpu::BindGroup>,
    params: wgpu::Buffer,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) texture: wgpu::Texture,
    pub(crate) view: wgpu::TextureView,
    pub(crate) pending: Cell<bool>,
    dirty: Cell<bool>,
    respectrum: Cell<bool>,
    last_solve: Cell<Option<f64>>,
    last_params: Cell<OceanParams>,
    normalizations: Cell<Option<(u32, [f32; 2])>>,
}

impl OceanWaves {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ocean_waves"),
            size: wgpu::Extent3d {
                width: OCEAN_SIZE,
                height: OCEAN_SIZE,
                depth_or_array_layers: OCEAN_LAYERS,
            },
            mip_level_count: OCEAN_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: OCEAN_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let level_view = |level: u32| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("ocean_waves_level"),
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("ocean_waves"),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let shader = crate::render::builtin_shaders::module(device, "ocean", wgsl!("ocean"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ocean"),
            entries: &[
                layout::uniform(0, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(1, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(2, wgpu::ShaderStages::COMPUTE),
                layout::storage_texture(3, wgpu::ShaderStages::COMPUTE, OCEAN_FORMAT).array(),
                layout::storage_mut(4, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(5, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ocean"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("ocean"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let spectrum_pipeline = compute("cs_spectrum");
        let rows_pipeline = compute("cs_rows");
        let columns_pipeline = compute("cs_columns");
        let params = buffers::uniform(
            device,
            "ocean_params",
            std::mem::size_of::<OceanParams>() as u64,
        );
        let texels = u64::from(OCEAN_SIZE * OCEAN_SIZE) * OCEAN_CASCADES as u64;
        let rows = buffers::storage(device, "ocean_rows", texels * 32);
        let foam = buffers::storage(device, "ocean_foam", texels * 4);
        let initial = buffers::storage(device, "ocean_spectrum", texels * 16);
        let frequencies = buffers::storage(device, "ocean_frequencies", texels * 4);
        let level_zero = level_view(0);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ocean"),
            layout: &layout,
            entries: &[
                bind::buffer(0, &params),
                bind::buffer(1, &rows),
                bind::buffer(2, &foam),
                bind::view(3, &level_zero),
                bind::buffer(4, &initial),
                bind::buffer(5, &frequencies),
            ],
        });

        let mips_shader =
            crate::render::builtin_shaders::module(device, "ocean_mips", wgsl!("ocean_mips"));
        let mips_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ocean_mips"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::COMPUTE)
                    .array()
                    .unfilterable(),
                layout::storage_texture(1, wgpu::ShaderStages::COMPUTE, OCEAN_FORMAT).array(),
            ],
        });
        let mips_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ocean_mips"),
            bind_group_layouts: &[Some(&mips_layout)],
            immediate_size: 0,
        });
        let mips_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("ocean_mips"),
            layout: Some(&mips_pipeline_layout),
            module: &mips_shader,
            entry_point: Some("cs_main"),
            compilation_options: Default::default(),
            cache: pipeline_cache::current().as_ref(),
        });
        let mip_bind_groups = (1..OCEAN_MIPS)
            .map(|level| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ocean_mips"),
                    layout: &mips_layout,
                    entries: &[
                        bind::view(0, &level_view(level - 1)),
                        bind::view(1, &level_view(level)),
                    ],
                })
            })
            .collect();
        Self {
            spectrum_pipeline,
            rows_pipeline,
            columns_pipeline,
            mips_pipeline,
            bind_group,
            mip_bind_groups,
            params,
            texture,
            view,
            pending: Cell::new(false),
            dirty: Cell::new(false),
            respectrum: Cell::new(true),
            last_solve: Cell::new(None),
            last_params: Cell::new(OceanParams::zeroed()),
            normalizations: Cell::new(None),
        }
    }

    pub(crate) fn update(&self, queue: &wgpu::Queue, sea: &Sea) {
        let look = &sea.made.look;
        let shape = &sea.made.shape;
        let choppiness = sea.made.choppiness();
        let (swell_spread, chop_spread) = spreading_exponents(look.wave_spread);
        let spread = look.wave_spread.to_bits();
        let normalizations = match self.normalizations.get() {
            Some((of, known)) if of == spread => known,
            _ => {
                let made = [swell_spread, chop_spread].map(spreading_normalization);
                self.normalizations.set(Some((spread, made)));
                made
            }
        };
        let bands = cascade_bands();
        let cascades = std::array::from_fn(|cascade| {
            let [low, high] = bands[cascade];
            [PATCH_SIZES[cascade], low, high, choppiness]
        });
        let since = self.last_solve.get().map(|at| sea.seconds - at);
        let solve_dt = since.unwrap_or(0.0).clamp(0.0, 0.25) as f32;
        let params = OceanParams {
            cascades,
            spectrum: [
                shape.swell_peak,
                shape.swell_scale,
                shape.chop_peak,
                shape.chop_scale,
            ],
            wind: [sea.wind.x, sea.wind.y, swell_spread, chop_spread],
            time: [
                sea.seconds.rem_euclid(f64::from(LOOP_SECONDS)) as f32,
                LOOP_SECONDS,
                wave_gravity(look),
                0.0,
            ],
            foam: [
                foam_threshold(choppiness, sea.made.variances.iter().sum(), look.foam),
                FOAM_GAIN,
                if solve_dt > 0.0 {
                    (-solve_dt * 1.1 / FOAM_LIFETIME).exp()
                } else {
                    self.last_params.get().foam[2]
                },
                0.0,
            ],
            spread: [normalizations[0], normalizations[1], 0.0, 0.0],
        };
        if bytemuck::bytes_of(&params) != bytemuck::bytes_of(&self.last_params.get()) {
            let last = self.last_params.get();
            let shape = |p: &OceanParams| {
                (
                    p.cascades.map(|[size, low, high, _]| [size, low, high]),
                    p.spectrum,
                    p.wind,
                    [p.time[1], p.time[2]],
                    p.spread,
                )
            };
            let spectrum_changed = shape(&params) != shape(&last);
            if spectrum_changed {
                self.respectrum.set(true);
            }
            const OCEAN_INTERVAL: f64 = 1.0 / 60.0;
            let paced_skip = !spectrum_changed
                && !self.respectrum.get()
                && since.is_some_and(|since| (1e-6..OCEAN_INTERVAL * 0.99).contains(&since));
            if !paced_skip {
                queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
                self.last_params.set(params);
                self.last_solve.set(Some(sea.seconds));
                self.dirty.set(true);
            }
        }
    }

    pub(crate) fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        if !self.pending.replace(false) || !self.dirty.replace(false) {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("ocean_waves"),
            timestamp_writes: crate::render::gpu_scopes::compute("ocean_waves"),
        });
        pass.set_bind_group(0, &self.bind_group, &[]);
        if self.respectrum.replace(false) {
            pass.set_pipeline(&self.spectrum_pipeline);
            let groups = OCEAN_SIZE.div_ceil(8);
            pass.dispatch_workgroups(groups, groups, OCEAN_CASCADES as u32);
        }
        pass.set_pipeline(&self.rows_pipeline);
        pass.dispatch_workgroups(OCEAN_SIZE, OCEAN_CASCADES as u32, 1);
        pass.set_pipeline(&self.columns_pipeline);
        pass.dispatch_workgroups(OCEAN_SIZE, OCEAN_CASCADES as u32, 1);
        pass.set_pipeline(&self.mips_pipeline);
        for (level, bind_group) in (1..OCEAN_MIPS).zip(&self.mip_bind_groups) {
            let size = (OCEAN_SIZE >> level).max(1);
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(size.div_ceil(8), size.div_ceil(8), OCEAN_LAYERS);
        }
    }
}
