use std::cell::Cell;

use bytemuck::{Pod, Zeroable};

use crate::render::frame::passes::FrameContext;
use crate::render::gfx::gpu_timer::GpuPassTimings;
use crate::render::gfx::{Gfx, pipeline_cache};
use crate::render::layout::{self, Shape};
use crate::render::multisample::scene_multisampled;
use crate::render::post::on_demand::OnDemand;
use crate::render::post::tonemap::HDR_FORMAT;
use crate::render::{bind, buffers};
use crate::settings;
use crate::settings::MIN_RENDER_SCALE;

const DYNAMIC_RESOLUTION_BUDGET_MS: f32 = 14.0;

fn dynamic_resolution_budget_ms() -> f32 {
    static BUDGET: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        asterune_env::DYNAMIC_RESOLUTION_BUDGET_MS
            .parse::<f32>()
            .filter(|budget| *budget > 0.0)
            .unwrap_or(DYNAMIC_RESOLUTION_BUDGET_MS)
    })
}
const DYNAMIC_RESOLUTION_HEADROOM: f32 = 0.85;
const DYNAMIC_RESOLUTION_STEP_DOWN: f32 = 0.05;
const DYNAMIC_RESOLUTION_STEP_UP: f32 = 0.02;

pub(crate) struct RenderScale {
    pub(crate) current: Cell<f32>,
    dynamic: Cell<f32>,
    last_sample: Cell<Option<GpuPassTimings>>,
}

impl Default for RenderScale {
    fn default() -> Self {
        Self {
            current: Cell::new(1.0),
            dynamic: Cell::new(1.0),
            last_sample: Cell::new(None),
        }
    }
}

impl RenderScale {
    pub(crate) fn get(&self) -> f32 {
        self.current.get()
    }

    fn update(&self, preset: f32, dynamic: bool, gpu: Option<GpuPassTimings>) -> f32 {
        let preset = preset.clamp(MIN_RENDER_SCALE, 1.0);
        let mut scale = self.dynamic.get().min(preset);
        if !dynamic {
            scale = preset;
        } else if let Some(timings) = gpu.filter(|timings| Some(*timings) != self.last_sample.get())
        {
            self.last_sample.set(Some(timings));
            scale = dynamic_step(
                scale,
                timings.total_ms(),
                preset,
                dynamic_resolution_budget_ms(),
            );
        }
        self.dynamic.set(scale);
        self.current.set(scale);
        scale
    }
}

fn dynamic_step(scale: f32, gpu_ms: f32, ceiling: f32, budget_ms: f32) -> f32 {
    let floor = MIN_RENDER_SCALE;
    if gpu_ms > budget_ms {
        let wanted = scale * (budget_ms / gpu_ms).sqrt();
        wanted
            .max(scale - DYNAMIC_RESOLUTION_STEP_DOWN)
            .clamp(floor, ceiling)
    } else if gpu_ms < budget_ms * DYNAMIC_RESOLUTION_HEADROOM {
        (scale + DYNAMIC_RESOLUTION_STEP_UP).clamp(floor, ceiling)
    } else {
        scale.clamp(floor, ceiling)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SpatialUpscaleUniforms {
    display: [f32; 4],
    render: [f32; 4],
}

pub(crate) struct SpatialUpscale {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    output: OnDemand<wgpu::TextureView>,
    bind_group: wgpu::BindGroup,
}

impl SpatialUpscale {
    pub(crate) fn new(
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("spatial_upscale_bgl"),
            entries: &[
                layout::texture(0, wgpu::ShaderStages::FRAGMENT).unfilterable(),
                layout::uniform(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let shader = crate::render::builtin_shaders::module(
            device,
            "spatial_upscale",
            wgsl!("post/upscale"),
        );
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("spatial_upscale"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("spatial_upscale"),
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
                targets: &[Some(HDR_FORMAT.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: pipeline_cache::current().as_ref(),
        });
        let uniform = buffers::uniform(
            device,
            "spatial_upscale",
            std::mem::size_of::<SpatialUpscaleUniforms>() as u64,
        );
        let bind_group = Self::bind_group(device, &layout, &uniform, scene);
        Self {
            pipeline,
            layout,
            uniform,
            output: OnDemand::new(width, height),
            bind_group,
        }
    }

    fn bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        scene: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spatial_upscale"),
            layout,
            entries: &[bind::view(0, scene), bind::buffer(1, uniform)],
        })
    }

    fn output(&self, device: &wgpu::Device) -> &wgpu::TextureView {
        self.output.get_or_make(|width, height| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("spatial_upscale_output"),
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
        })
    }

    pub(crate) fn source(
        &self,
        device: &wgpu::Device,
        view: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("spatial_upscale_source"),
            layout: &self.layout,
            entries: &[bind::view(0, view), bind::buffer(1, &self.uniform)],
        })
    }

    pub fn resize(
        &mut self,
        device: &wgpu::Device,
        scene: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) {
        self.output.resize(width, height);
        self.bind_group = Self::bind_group(device, &self.layout, &self.uniform, scene);
    }
}

impl Gfx {
    pub(crate) fn update_render_scale(&self) {
        let settings = settings::current();
        let scaled = self.temporal.accumulates.get() || scene_multisampled();
        // Tests compare pixels: how busy the machine is must not size them.
        let dynamic = if cfg!(any(test, feature = "test-support")) {
            settings.asked_dynamic_resolution() == Some(true)
        } else {
            settings.dynamic_resolution()
        };
        let dynamic = scaled && dynamic;
        if let Some(timer) = &self.gpu_timer {
            timer.sample_every_frame(dynamic);
        }
        if let Some(scopes) = &self.gpu_scopes {
            scopes.sample_every_frame(dynamic);
        }
        let scale = if scaled {
            self.render_scale
                .update(settings.render_scale(), dynamic, self.gpu_pass_timings())
        } else {
            self.render_scale.update(1.0, false, None)
        };
        self.temporal.upscale.set(scale);
    }

    pub fn render_scale(&self) -> f32 {
        self.render_scale.get()
    }

    pub(super) fn spatial_upscale_pass(&self, frame: &mut FrameContext<'_>) {
        self.spatial_upscale_from(frame, None);
    }

    pub(super) fn spatial_upscale_from(
        &self,
        frame: &mut FrameContext<'_>,
        source: Option<&wgpu::BindGroup>,
    ) {
        if self.render_scale.get() >= 0.999 {
            return;
        }
        let upscale = &self.spatial_upscale;
        let output = upscale.output(&self.device);
        self.queue.write_buffer(
            &upscale.uniform,
            0,
            bytemuck::bytes_of(&SpatialUpscaleUniforms {
                display: self.rect_uv(self.display_rect()),
                render: self.rect_uv(self.world_rect()),
            }),
        );
        {
            let mut pass = frame
                .encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("spatial_upscale"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        depth_slice: None,
                        view: output,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    timestamp_writes: crate::render::gpu_scopes::render("spatial_upscale"),
                    ..Default::default()
                });
            pass.set_pipeline(&upscale.pipeline);
            pass.set_bind_group(0, source.unwrap_or(&upscale.bind_group), &[]);
            pass.draw(0..3, 0..1);
        }
        frame.lens_output = output.clone();
        frame.upscaled = true;
    }

    #[cfg(any(test, feature = "render-post"))]
    pub(crate) fn world_uv_mapping(&self) -> [f32; 4] {
        let display = self.rect_uv(self.display_rect());
        let render = self.rect_uv(self.world_rect());
        let scale = [
            render[2] / display[2].max(1e-6),
            render[3] / display[3].max(1e-6),
        ];
        [
            scale[0],
            scale[1],
            render[0] - display[0] * scale[0],
            render[1] - display[1] * scale[1],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dynamic_resolution_adjusts_to_budget() {
        const B: f32 = DYNAMIC_RESOLUTION_BUDGET_MS;
        let over = dynamic_step(1.0, 28.0, 1.0, B);
        assert!(
            (1.0 - DYNAMIC_RESOLUTION_STEP_DOWN..1.0).contains(&over),
            "{over}"
        );
        let under = dynamic_step(0.7, 5.0, 1.0, B);
        assert!((under - 0.72).abs() < 1e-5, "{under}");
        assert_eq!(
            dynamic_step(0.8, DYNAMIC_RESOLUTION_BUDGET_MS * 0.95, 1.0, B),
            0.8
        );
        assert_eq!(dynamic_step(0.75, 1.0, 0.75, B), 0.75);
        assert_eq!(
            dynamic_step(0.5, 100.0, 1.0, B),
            crate::settings::MIN_RENDER_SCALE
        );
    }

    #[test]
    fn render_scale_follows_setting() {
        let scale = RenderScale::default();
        assert_eq!(scale.update(0.67, false, None), 0.67);
        assert_eq!(scale.update(2.0, false, None), 1.0);
        assert_eq!(
            scale.update(0.1, false, None),
            crate::settings::MIN_RENDER_SCALE
        );
    }

    #[test]
    fn world_uv_mapping_matches_rect() {
        let Ok(gfx) = Gfx::new_offscreen(200, 100) else {
            return;
        };
        gfx.render_scale.current.set(0.5);
        let [sx, sy, ox, oy] = gfx.world_uv_mapping();
        assert!((sx - 0.5).abs() < 1e-5 && (sy - 0.5).abs() < 1e-5);
        assert!(ox.abs() < 1e-5 && oy.abs() < 1e-5);
        assert_eq!(gfx.world_rect(), [0.0, 0.0, 100.0, 50.0]);
        assert_eq!(gfx.display_rect(), [0.0, 0.0, 200.0, 100.0]);
    }
}
