use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::{bind, buffers};

const GRID_W: u32 = 128;
const GRID_H: u32 = 72;
const BINS: u32 = 24;
const GRID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalExposureSettings {
    pub highlight_contrast: f32,
    pub shadow_contrast: f32,
    pub detail: f32,
    pub blurred_blend: f32,
}

impl LocalExposureSettings {
    pub(crate) const OFF: Self = Self {
        highlight_contrast: 1.0,
        shadow_contrast: 1.0,
        detail: 1.0,
        blurred_blend: 0.6,
    };

    pub(crate) const REALISTIC_DEFAULT: Self = Self {
        highlight_contrast: 0.8,
        shadow_contrast: 0.8,
        detail: 1.0,
        blurred_blend: 0.6,
    };

    pub(crate) fn active(&self) -> bool {
        (self.highlight_contrast - 1.0).abs() > 1e-3
            || (self.shadow_contrast - 1.0).abs() > 1e-3
            || (self.detail - 1.0).abs() > 1e-3
    }

    pub(crate) fn with_env(self) -> Self {
        static FORCED: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
        let numbers = FORCED.get_or_init(|| {
            asterune_env::LOCAL_EXPOSURE
                .string()
                .map(|text| {
                    text.split(',')
                        .filter_map(|part| part.trim().parse().ok())
                        .collect()
                })
                .unwrap_or_default()
        });
        let mut settings = self;
        if let Some(&highlight) = numbers.first() {
            settings.highlight_contrast = highlight;
            settings.shadow_contrast = numbers.get(1).copied().unwrap_or(highlight);
        }
        if let Some(&detail) = numbers.get(2) {
            settings.detail = detail;
        }
        settings
    }
}

impl Default for LocalExposureSettings {
    fn default() -> Self {
        Self::OFF
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LocalExposureUniform {
    shape: [f32; 4],
    flags: [f32; 4],
}

pub(crate) fn grid_shape(width: u32, height: u32) -> (u32, u32, u32) {
    let cell = 32u32
        .max(width.div_ceil(GRID_W))
        .max(height.div_ceil(GRID_H));
    (
        cell,
        width.div_ceil(cell).min(GRID_W),
        height.div_ceil(cell).min(GRID_H),
    )
}

pub(crate) struct LocalExposure {
    build: wgpu::ComputePipeline,
    blur: [wgpu::ComputePipeline; 3],
    wide: [wgpu::ComputePipeline; 2],
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    grid_a: wgpu::Buffer,
    grid_b: wgpu::Buffer,
    means_a: wgpu::Buffer,
    means_b: wgpu::Buffer,
    grid_view: wgpu::TextureView,
    blurred_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    bind_groups: Option<[wgpu::BindGroup; 2]>,
}

impl LocalExposure {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("local_exposure_bgl"),
            entries: &[
                layout::texture(0, compute).unfilterable(),
                layout::texture(1, compute).unfilterable(),
                layout::uniform(2, compute),
                layout::storage_mut(3, compute),
                layout::storage_mut(4, compute),
                layout::storage_texture(5, compute, GRID_FORMAT).d3(),
                layout::storage_mut(6, compute),
                layout::storage_mut(7, compute),
                layout::storage_texture(8, compute, GRID_FORMAT),
            ],
        });
        let cells = u64::from(GRID_W * GRID_H);
        let texture = |label: &str, depth: u32, dimension: wgpu::TextureDimension| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: GRID_W,
                        height: GRID_H,
                        depth_or_array_layers: depth,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension,
                    format: GRID_FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
                .create_view(&Default::default())
        };
        let module = crate::render::builtin_shaders::module(
            device,
            "local_exposure",
            wgsl!("post/local_exposure"),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("local_exposure_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        Self {
            build: pipeline("build"),
            blur: [pipeline("blur_x"), pipeline("blur_y"), pipeline("blur_z")],
            wide: [pipeline("wide_x"), pipeline("wide_y")],
            layout,
            uniform: buffers::uniform(
                device,
                "local_exposure_uniform",
                size_of::<LocalExposureUniform>() as u64,
            ),
            grid_a: buffers::storage(device, "local_exposure_grid_a", cells * u64::from(BINS) * 8),
            grid_b: buffers::storage(device, "local_exposure_grid_b", cells * u64::from(BINS) * 8),
            means_a: buffers::storage(device, "local_exposure_means_a", cells * 8),
            means_b: buffers::storage(device, "local_exposure_means_b", cells * 8),
            grid_view: texture("local_exposure_grid", BINS, wgpu::TextureDimension::D3),
            blurred_view: texture("local_exposure_blurred", 1, wgpu::TextureDimension::D2),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("local_exposure_sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            bind_groups: None,
        }
    }

    pub(crate) fn layout_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
        let fragment = wgpu::ShaderStages::FRAGMENT;
        [
            layout::texture(6, fragment).d3(),
            layout::texture(7, fragment),
            layout::sampler(8, fragment),
        ]
    }

    pub(crate) fn entries(&self) -> [wgpu::BindGroupEntry<'_>; 3] {
        [
            bind::view(6, &self.grid_view),
            bind::view(7, &self.blurred_view),
            bind::sampler(8, &self.sampler),
        ]
    }

    pub(crate) fn rebind(
        &mut self,
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        adapted_views: [&wgpu::TextureView; 2],
    ) {
        self.bind_groups = Some(adapted_views.map(|adapted| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("local_exposure_bg"),
                layout: &self.layout,
                entries: &[
                    bind::view(0, scene_view),
                    bind::view(1, adapted),
                    bind::buffer(2, &self.uniform),
                    bind::buffer(3, &self.grid_a),
                    bind::buffer(4, &self.grid_b),
                    bind::view(5, &self.grid_view),
                    bind::buffer(6, &self.means_a),
                    bind::buffer(7, &self.means_b),
                    bind::view(8, &self.blurred_view),
                ],
            })
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn build(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        width: u32,
        height: u32,
        exposure: f32,
        automatic: bool,
        adapted_index: usize,
    ) {
        let Some(bind_groups) = &self.bind_groups else {
            return;
        };
        let (cell, columns, rows) = grid_shape(width, height);
        let sigma = (columns as f32 / 12.0).max(1.0);
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&LocalExposureUniform {
                shape: [cell as f32, columns as f32, rows as f32, exposure.max(0.0)],
                flags: [
                    if automatic { 1.0 } else { 0.0 },
                    (sigma * 3.0).ceil().min(24.0),
                    sigma,
                    0.0,
                ],
            }),
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("local_exposure_build"),
                timestamp_writes: crate::render::gpu_scopes::compute("local_exposure_build"),
            });
            pass.set_bind_group(0, &bind_groups[adapted_index], &[]);
            pass.set_pipeline(&self.build);
            pass.dispatch_workgroups(columns, rows, 1);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("local_exposure"),
            timestamp_writes: crate::render::gpu_scopes::compute("local_exposure"),
        });
        pass.set_bind_group(0, &bind_groups[adapted_index], &[]);
        for pipeline in &self.blur {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(columns, rows, 1);
        }
        for pipeline in &self.wide {
            pass.set_pipeline(pipeline);
            pass.dispatch_workgroups(columns.div_ceil(8), rows.div_ceil(8), 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_covers_all_images_within_cells() {
        for (width, height) in [
            (1, 1),
            (1280, 720),
            (1600, 900),
            (3840, 2160),
            (7680, 4320),
            (5000, 300),
        ] {
            let (cell, columns, rows) = grid_shape(width, height);
            assert!(cell >= 32);
            assert!(columns <= GRID_W && rows <= GRID_H);
            assert!(
                columns * cell >= width && rows * cell >= height,
                "{width}x{height}"
            );
        }
    }

    #[test]
    fn unit_contrast_scales_disable_adjustment() {
        assert!(!LocalExposureSettings::OFF.active());
        assert!(
            LocalExposureSettings {
                shadow_contrast: 0.8,
                ..LocalExposureSettings::OFF
            }
            .active()
        );
    }
}
