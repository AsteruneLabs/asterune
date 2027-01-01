use crate::render::gfx::pipeline_cache;
use crate::render::layout::{self, Shape};
use crate::render::sky::atmosphere::view;
use crate::render::{bind, buffers};

pub(crate) struct AutoExposure {
    histogram_pipeline: wgpu::ComputePipeline,
    average_pipeline: wgpu::ComputePipeline,
    adapt_pipeline: wgpu::RenderPipeline,
    meter_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    histogram: wgpu::Buffer,
    result: wgpu::Buffer,
    meter_group: wgpu::BindGroup,
    adapt_group: wgpu::BindGroup,
    size: (u32, u32),
    _adapted: [wgpu::Texture; 2],
    adapted_views: [wgpu::TextureView; 2],
    current: std::cell::Cell<usize>,
    primed: std::cell::Cell<bool>,
}

const HISTOGRAM_LOG_RANGE: (f32, f32) = (-14.0, 20.0);

const HISTOGRAM_FILTER: (f32, f32) = (0.1, 0.1);

const ADAPTED_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Float;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ExposureUniform {
    params: [f32; 4],
    histogram: [f32; 4],
    rect: [f32; 4],
    style: [f32; 4],
}

impl AutoExposure {
    pub(crate) fn new(
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let compute = wgpu::ShaderStages::COMPUTE;

        let texture = |binding, visibility| layout::texture(binding, visibility).unfilterable();
        let meter_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure_meter_bgl"),
            entries: &[
                texture(0, compute),
                layout::uniform(1, compute),
                layout::storage_mut(2, wgpu::ShaderStages::COMPUTE),
                layout::storage_mut(3, wgpu::ShaderStages::COMPUTE),
            ],
        });
        let adapt_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("exposure_adapt_bgl"),
            entries: &[layout::storage(4, wgpu::ShaderStages::FRAGMENT)],
        });
        let uniform = buffers::uniform(
            device,
            "exposure_uniform",
            std::mem::size_of::<ExposureUniform>() as u64,
        );
        let histogram = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("exposure_histogram"),
            size: 64 * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let result = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("exposure_result"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "exposure_shader",
            wgsl!("post/exposure"),
        );
        let compute_pipeline = |entry: &str| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("exposure_meter_layout"),
                bind_group_layouts: &[Some(&meter_layout)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: pipeline_cache::current().as_ref(),
            })
        };
        let adapt_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("exposure_adapt_layout"),
                bind_group_layouts: &[Some(&adapt_layout)],
                immediate_size: 0,
            });
        let adapt_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("exposure_adapt_pipeline"),
            layout: Some(&adapt_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_adapt"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: ADAPTED_FORMAT,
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
        let adapted: [wgpu::Texture; 2] = std::array::from_fn(|_| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("exposure_adapted"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: ADAPTED_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        });
        let adapted_views: [wgpu::TextureView; 2] =
            std::array::from_fn(|index| adapted[index].create_view(&Default::default()));
        let adapt_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("exposure_adapt_bg"),
            layout: &adapt_layout,
            entries: &[bind::buffer(4, &result)],
        });
        let meter_group = Self::meter_group(
            device,
            &meter_layout,
            scene_view,
            &uniform,
            &histogram,
            &result,
        );
        Self {
            histogram_pipeline: compute_pipeline("compute_histogram"),
            average_pipeline: compute_pipeline("compute_average"),
            adapt_pipeline,
            meter_layout,
            uniform,
            histogram,
            result,
            meter_group,
            adapt_group,
            size: (width.max(1), height.max(1)),
            _adapted: adapted,
            adapted_views,
            current: std::cell::Cell::new(0),
            primed: std::cell::Cell::new(false),
        }
    }

    fn meter_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        scene_view: &wgpu::TextureView,
        uniform: &wgpu::Buffer,
        histogram: &wgpu::Buffer,
        result: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("exposure_meter_bg"),
            layout,
            entries: &[
                view(0, scene_view),
                bind::buffer(1, uniform),
                bind::buffer(2, histogram),
                bind::buffer(3, result),
            ],
        })
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        scene_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.meter_group = Self::meter_group(
            device,
            &self.meter_layout,
            scene_view,
            &self.uniform,
            &self.histogram,
            &self.result,
        );
        self.size = (width.max(1), height.max(1));
        self.primed.set(false);
    }

    pub(crate) fn take_over(&self, old: &AutoExposure, encoder: &mut wgpu::CommandEncoder) {
        for (from, to) in old._adapted.iter().zip(&self._adapted) {
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), from.size());
        }
        encoder.copy_buffer_to_buffer(&old.result, 0, &self.result, 0, old.result.size());
        self.current.set(old.current.get());
        self.primed.set(old.primed.get());
    }

    pub(crate) fn adapted_views(&self) -> [&wgpu::TextureView; 2] {
        [&self.adapted_views[0], &self.adapted_views[1]]
    }

    pub(crate) fn adapted_index(&self) -> usize {
        self.current.get()
    }

    pub(crate) fn is_primed(&self) -> bool {
        self.primed.get()
    }

    pub(crate) fn measure(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        min_exposure: f32,
        max_exposure: f32,
        adaptation_speed: f32,
        dt: f32,
        rect: [f32; 4],
        realistic: bool,
    ) {
        let rect = [
            rect[0].max(0.0).floor(),
            rect[1].max(0.0).floor(),
            rect[2].clamp(1.0, self.size.0 as f32).round(),
            rect[3].clamp(1.0, self.size.1 as f32).round(),
        ];
        queue.write_buffer(
            &self.uniform,
            0,
            bytemuck::bytes_of(&ExposureUniform {
                params: [
                    min_exposure.min(max_exposure),
                    max_exposure.max(min_exposure),
                    adaptation_speed,
                    dt.clamp(0.0, 0.1),
                ],
                histogram: [
                    HISTOGRAM_LOG_RANGE.0,
                    HISTOGRAM_LOG_RANGE.1,
                    HISTOGRAM_FILTER.0,
                    HISTOGRAM_FILTER.1,
                ],
                rect,
                style: [if realistic { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0],
            }),
        );
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("exposure_meter_pass"),
                timestamp_writes: crate::render::gpu_scopes::compute("exposure_meter_pass"),
            });
            pass.set_bind_group(0, &self.meter_group, &[]);
            pass.set_pipeline(&self.histogram_pipeline);
            pass.dispatch_workgroups(
                (rect[2] as u32).div_ceil(16),
                (rect[3] as u32).div_ceil(16),
                1,
            );
            pass.set_pipeline(&self.average_pipeline);
            pass.dispatch_workgroups(1, 1, 1);
        }
        let target = 1 - self.current.get();
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("exposure_adapt_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &self.adapted_views[target],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: crate::render::gpu_scopes::render("exposure_adapt_pass"),
                ..Default::default()
            });
            pass.set_pipeline(&self.adapt_pipeline);
            pass.set_bind_group(0, &self.adapt_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.current.set(target);
        self.primed.set(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::post::color_lut::half_bits;
    use crate::render::post::tonemap::HDR_FORMAT;

    fn meter(luminance: impl Fn(u32, u32) -> f32) -> Option<(f32, f32)> {
        meter_rect(luminance, [0.0, 0.0, 64.0, 64.0])
    }

    fn meter_rect(luminance: impl Fn(u32, u32) -> f32, rect: [f32; 4]) -> Option<(f32, f32)> {
        meter_styled(luminance, rect, false)
    }

    fn meter_styled(
        luminance: impl Fn(u32, u32) -> f32,
        rect: [f32; 4],
        realistic: bool,
    ) -> Option<(f32, f32)> {
        let _lease = crate::render::gpu_lease::GpuLease::acquire();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        let size = 64;
        let scene = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let mut texels = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let value = half_bits(luminance(x, y));
                texels.extend([value, value, value, half_bits(1.0)]);
            }
        }
        queue.write_texture(
            scene.as_image_copy(),
            bytemuck::cast_slice(&texels),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 8),
                rows_per_image: Some(size),
            },
            scene.size(),
        );
        let view = scene.create_view(&Default::default());
        let exposure = AutoExposure::new(&device, &view, size, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        exposure.measure(
            &queue,
            &mut encoder,
            -12.0,
            12.0,
            100.0,
            0.1,
            rect,
            realistic,
        );
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_buffer_to_buffer(&exposure.result, 0, &readback, 0, 16);
        queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        let values: Vec<f32> = bytemuck::cast_slice(
            &readback
                .slice(..)
                .get_mapped_range()
                .expect("buffer readback must be mapped"),
        )
        .to_vec();
        assert_eq!(values[2], 1.0, "the frame had something to meter");
        Some((values[0], values[1]))
    }

    const BIN: f32 = 0.6;

    #[test]
    fn exposure_meters_uniform_frame() {
        let Some((wanted, measured)) = meter(|_, _| 1.0) else {
            eprintln!("skipping: no GPU");
            return;
        };
        assert!(measured.abs() < BIN, "{measured}");
        assert!(
            (wanted - (0.18f32.log2() - measured)).abs() < 0.05,
            "{wanted} {measured}"
        );
    }

    #[test]
    fn exposure_convergence_is_frame_rate_independent() {
        let Ok(gfx) = crate::render::Gfx::new_offscreen(16, 16) else {
            eprintln!("skipping: no GPU");
            return;
        };
        let grey = gfx.upload_texture(&[255, 255, 255, 255], 1);
        let settled = |frames: u32| {
            let exposure = AutoExposure::new(&gfx.device, &grey, 1, 1);
            let mut encoder = gfx.device.create_command_encoder(&Default::default());
            for _ in 0..frames {
                let dt = 10.0 / frames as f32;
                let rect = [0.0, 0.0, 1.0, 1.0];
                exposure.measure(&gfx.queue, &mut encoder, -12.0, 12.0, 1.0, dt, rect, true);
            }
            let row = crate::render::buffers::readback(&gfx.device, "adapted", 256);
            let adapted = &exposure._adapted[exposure.adapted_index()];
            encoder.copy_texture_to_buffer(
                adapted.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &row,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(256),
                        rows_per_image: None,
                    },
                },
                adapted.size(),
            );
            gfx.queue.submit(Some(encoder.finish()));
            row.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gfx.device.poll(wgpu::PollType::wait_indefinitely());
            let bytes = row.slice(..).get_mapped_range().unwrap();
            half::f16::from_le_bytes([bytes[0], bytes[1]]).to_f32()
        };
        let (slow, fast) = (settled(100), settled(4000));
        assert!(slow.abs() > 0.5, "adapted away from the start: {slow}");
        assert!(
            (slow - fast).abs() < 0.01,
            "{slow} at 10 FPS, {fast} at 400"
        );
    }

    fn both_styles(luminance: f32) -> Option<(f32, f32, f32)> {
        let full = [0.0, 0.0, 64.0, 64.0];
        let (classic, measured) = meter_styled(|_, _| luminance, full, false)?;
        let (realistic, _) = meter_styled(|_, _| luminance, full, true)?;
        Some((classic, realistic, measured))
    }

    #[test]
    fn interior_exposure_targets_one_stop_above_middle_gray() {
        let Some((classic, realistic, measured)) = both_styles(0.125) else {
            eprintln!("skipping: no GPU");
            return;
        };
        let plain = 0.18f32.log2() - measured;
        assert!(
            (realistic - (plain + 1.0)).abs() < 0.05,
            "{realistic} {plain}"
        );
        assert!(
            classic < plain,
            "the classic curve darkens: {classic} {plain}"
        );
    }

    #[test]
    fn realistic_exposure_keeps_night_dark() {
        let Some((classic, realistic, _)) = both_styles(0.0005) else {
            eprintln!("skipping: no GPU");
            return;
        };
        assert!((realistic - classic).abs() < 0.05, "{realistic} {classic}");
    }

    #[test]
    fn exposure_ignores_bright_edge() {
        let Some((_, measured)) = meter(|_, y| if y < 4 { 4000.0 } else { 1.0 }) else {
            return;
        };
        assert!(measured.abs() < BIN, "{measured}");
    }

    #[test]
    fn exposure_meter_uses_current_world_frame_only() {
        let Some((_, measured)) = meter_rect(
            |x, y| if x < 32 && y < 32 { 1.0 } else { 0.001 },
            [0.0, 0.0, 32.0, 32.0],
        ) else {
            return;
        };
        assert!(measured.abs() < BIN, "{measured}");
    }

    #[test]
    fn exposure_night_bias() {
        let Some((wanted, measured)) = meter(|_, _| 2f32.powi(-8)) else {
            return;
        };
        assert!((measured + 8.0).abs() < BIN, "{measured}");
        let grey = 0.18f32.log2() - measured;
        assert!(
            wanted < grey - 1.3 && wanted > grey - 2.0,
            "{wanted} against {grey}"
        );
    }
}
