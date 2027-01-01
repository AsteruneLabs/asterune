use asterune_platform::time::{Duration, Instant};
use std::cell::Cell;
#[cfg(not(target_family = "wasm"))]
use std::sync::Mutex;

use anyhow::{Context, Result, anyhow};

use crate::render::gfx::Gfx;
#[cfg(not(target_family = "wasm"))]
use crate::render::gfx::device::backend_choices;
use crate::render::gfx::device::{
    configure_surface, frame_latency_for, instance_flags, note_adapter, on_first_backend,
    open_device, present_mode_for, surface_configuration,
};
use crate::render::gfx::device_health::DeviceHealth;
use crate::render::gpu_lease;
use crate::render::gui::GuiPipeline;
use crate::render::gui::GuiRenderData;
use crate::render::gui::gfx_bridge::image_boxes;
use crate::render::gui_images::GuiImages;
use crate::render::window_edge::{WindowEdgeLayer, WindowShape};

#[cfg_attr(target_family = "wasm", derive(Clone))]
pub(super) struct Opened {
    pub(super) instance: wgpu::Instance,
    pub(super) adapter: wgpu::Adapter,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
}

impl Opened {
    pub(super) fn take_for(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Send + Sync + 'static,
    ) -> Option<(Self, wgpu::Surface<'static>)> {
        let opened = Self::take()?;
        surface_on(&opened.instance, &opened.adapter, window)
            .inspect_err(|error| tracing::info!("Opening another graphics device: {error:#}"))
            .ok()
            .map(|surface| (opened, surface))
    }
}

#[cfg(not(target_family = "wasm"))]
impl Opened {
    fn take() -> Option<Self> {
        let early = EARLY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()?;
        early.join().ok().flatten()
    }
}

#[cfg(target_family = "wasm")]
thread_local! {
    static PAGE_DEVICE: std::cell::RefCell<Option<Opened>> = const { std::cell::RefCell::new(None) };
}

#[cfg(target_family = "wasm")]
impl Opened {
    fn take() -> Option<Self> {
        PAGE_DEVICE.with_borrow(Clone::clone)
    }
}

#[cfg(any(target_family = "wasm", test))]
fn enough_for_the_world(limits: &wgpu::Limits) -> Result<()> {
    const TEXTURES: u32 = 47;
    const BUFFERS: u32 = 10;
    let (textures, buffers) = (
        limits.max_sampled_textures_per_shader_stage,
        limits.max_storage_buffers_per_shader_stage,
    );
    anyhow::ensure!(
        textures >= TEXTURES && buffers >= BUFFERS,
        "this device's graphics are not capable enough: a shader can use {textures} textures \
         and {buffers} buffers here, and needs {TEXTURES} and {BUFFERS}"
    );
    Ok(())
}

#[cfg(target_family = "wasm")]
pub async fn open_page_device() -> Result<()> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::BROWSER_WEBGPU,
        flags: instance_flags(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        })
        .await
        .context("this browser offers no WebGPU graphics device")?;
    enough_for_the_world(&adapter.limits())?;
    let (device, queue) = crate::render::gfx::device::request_device(&adapter).await?;
    PAGE_DEVICE.set(Some(Opened {
        instance,
        adapter,
        device,
        queue,
    }));
    Ok(())
}

fn surface_on(
    instance: &wgpu::Instance,
    adapter: &wgpu::Adapter,
    window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Send + Sync + 'static,
) -> Result<wgpu::Surface<'static>> {
    let surface = instance
        .create_surface(window)
        .context("failed to create the window's surface")?;
    anyhow::ensure!(
        adapter.is_surface_supported(&surface),
        "the graphics device cannot show this window"
    );
    Ok(surface)
}

#[cfg(not(target_family = "wasm"))]
static EARLY: Mutex<Option<asterune_platform::thread::JoinHandle<Option<Opened>>>> =
    Mutex::new(None);

#[cfg(not(target_family = "wasm"))]
pub fn open_device_early() {
    let opening = asterune_platform::thread::Builder::new()
        .name("open-device".to_owned())
        .spawn(|| {
            let backends = *backend_choices().first()?;
            if backends.intersects(wgpu::Backends::GL) {
                return None;
            }
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends,
                flags: instance_flags(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter =
                pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    apply_limit_buckets: false,
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: None,
                    force_fallback_adapter: false,
                }))
                .ok()?;
            let (device, queue) = open_device(&adapter).ok()?;
            Some(Opened {
                instance,
                adapter,
                device,
                queue,
            })
        });
    *EARLY
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = opening.ok();
}

pub struct FullRenderer {
    pub(super) instance: wgpu::Instance,
    pub(super) adapter: wgpu::Adapter,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) config: wgpu::SurfaceConfiguration,
    pub(super) device_health: DeviceHealth,
}

pub struct UiGfx {
    pub(super) surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    pub(super) config: wgpu::SurfaceConfiguration,
    pub(super) present_modes: Vec<wgpu::PresentMode>,
    gui_surface_format: wgpu::TextureFormat,
    pub(super) gui: GuiPipeline,
    pub(super) gui_images: Option<GuiImages>,
    pub(super) gui_image_atlas_unbound: bool,
    pub(super) gui_scale: f32,
    pub(super) window_edge: WindowEdgeLayer,
    device_health: DeviceHealth,
    surface_frames_skipped: Cell<u32>,
    last_acquire_ms: Cell<f64>,
    pub(super) lease: Option<gpu_lease::GpuLease>,
}

impl UiGfx {
    pub fn new(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
        size: (u32, u32),
    ) -> Result<Self> {
        let open = |adapter: &wgpu::Adapter| {
            let limits = wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                experimental_features: Default::default(),
                trace: wgpu::Trace::Off,
                label: Some("ui_device"),
                required_features: wgpu::Features::empty(),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                default_queue: Default::default(),
            }))
            .context("failed to acquire UI GPU device")
        };
        Self::new_with_device(window, size, open).map(|(ui, _)| ui)
    }

    pub fn new_before_full(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
        size: (u32, u32),
    ) -> Result<(Self, FullRenderer)> {
        let (ui, (instance, adapter)) = match Opened::take_for(window.clone()) {
            Some((opened, surface)) => {
                let health = DeviceHealth::watch(&opened.device);
                let lease = gpu_lease::GpuLease::acquire_if_enforced();
                let (device, queue) = (opened.device, opened.queue);
                let adapter = opened.adapter;
                let ui =
                    Self::new_on_device(lease, &adapter, device, queue, health, surface, size)?;
                (ui, (opened.instance, adapter))
            }
            None => Self::new_with_device(window, size, open_device)?,
        };
        Ok(Self::with_full(ui, instance, adapter))
    }

    fn with_full(
        ui: Self,
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> (Self, FullRenderer) {
        let full = FullRenderer {
            instance,
            adapter,
            device: ui.device.clone(),
            queue: ui.queue.clone(),
            config: ui.config.clone(),
            device_health: ui.device_health.clone(),
        };
        (ui, full)
    }

    pub fn new_on(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
        size: (u32, u32),
        full: FullRenderer,
    ) -> Result<(Self, FullRenderer)> {
        let surface = surface_on(&full.instance, &full.adapter, window)?;
        let ui = Self::new_on_device(
            None,
            &full.adapter,
            full.device,
            full.queue,
            full.device_health,
            surface,
            size,
        )?;
        Ok(Self::with_full(ui, full.instance, full.adapter))
    }

    pub fn hand_over(self, gfx: &mut Gfx) {
        gfx.take_window(self);
    }

    fn new_with_device(
        window: impl wgpu::DisplayAndWindowHandle + std::fmt::Debug + Clone + Send + Sync + 'static,
        (width, height): (u32, u32),
        open: impl Fn(&wgpu::Adapter) -> Result<(wgpu::Device, wgpu::Queue)>,
    ) -> Result<(Self, (wgpu::Instance, wgpu::Adapter))> {
        let mut lease = gpu_lease::GpuLease::acquire_if_enforced();
        on_first_backend(window, |instance, surface, probed| {
            let adapter = match probed {
                Some(adapter) => adapter,
                None => {
                    pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                        apply_limit_buckets: false,
                        power_preference: wgpu::PowerPreference::HighPerformance,
                        compatible_surface: Some(&surface),
                        force_fallback_adapter: false,
                    }))
                    .map_err(|error| anyhow!("no compatible GPU adapter found: {error}"))?
                }
            };
            let (device, queue) = open(&adapter)?;
            let device_health = DeviceHealth::watch(&device);
            let ui = Self::new_on_device(
                lease.take(),
                &adapter,
                device,
                queue,
                device_health,
                surface,
                (width, height),
            )?;
            Ok((ui, (instance, adapter)))
        })
    }

    fn new_on_device(
        lease: Option<gpu_lease::GpuLease>,
        adapter: &wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        device_health: DeviceHealth,
        surface: wgpu::Surface<'static>,
        size: (u32, u32),
    ) -> Result<Self> {
        let adapter_info = adapter.get_info();
        note_adapter(adapter_info.clone());
        tracing::info!(
            "UI GPU adapter: {} ({:?}, {:?})",
            adapter_info.name,
            adapter_info.backend,
            adapter_info.device_type,
        );
        let (config, present_modes) = surface_configuration(&surface, adapter, size);
        let gui_surface_format = config.format.remove_srgb_suffix();
        let alpha_mode = config.alpha_mode;
        configure_surface(&surface, &device, &config);

        let mut gui = GuiPipeline::new(&device, &queue, gui_surface_format)?;
        gui.set_software(adapter_info.device_type == wgpu::DeviceType::Cpu);
        Ok(Self {
            surface,
            device,
            queue,
            config,
            present_modes,
            gui_surface_format,
            gui,
            gui_images: None,
            gui_image_atlas_unbound: true,
            gui_scale: 1.0,
            window_edge: WindowEdgeLayer::new(alpha_mode),
            device_health,
            surface_frames_skipped: Cell::new(0),
            last_acquire_ms: Cell::new(0.0),
            lease,
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        configure_surface(&self.surface, &self.device, &self.config);
    }

    pub fn set_vsync(&mut self, vsync: bool) {
        if asterune_env::PRESENT_MODE.is_set() {
            return;
        }
        let wanted = present_mode_for(vsync, &self.present_modes);
        if self.config.present_mode == wanted {
            return;
        }
        self.config.present_mode = wanted;
        self.config.desired_maximum_frame_latency = frame_latency_for(wanted);
        configure_surface(&self.surface, &self.device, &self.config);
    }

    pub fn set_gui_scale(&mut self, scale: f32) {
        self.gui_scale = if scale.is_finite() {
            scale.clamp(0.25, 8.0)
        } else {
            1.0
        };
    }

    pub fn gui_scale(&self) -> f32 {
        self.gui_scale
    }

    pub fn set_gui_pointer(&mut self, pointer: Option<[f32; 2]>) {
        let scale = self.gui_scale;
        self.gui
            .set_pointer(pointer.map(|[x, y]| [x * scale, y * scale]));
    }

    pub fn gui_animating(&self) -> bool {
        self.gui.animating()
    }

    pub fn gui_follows_pointer(&self) -> bool {
        self.gui.follows_pointer()
    }

    pub fn finish_gui_effects(&mut self) {
        self.gui.finish_effects();
    }

    pub fn gui_viewport(&self) -> (u32, u32) {
        let (width, height) = (self.config.width, self.config.height);
        if self.gui_scale == 1.0 {
            return (width, height);
        }
        (
            ((width as f32) / self.gui_scale).round().max(1.0) as u32,
            ((height as f32) / self.gui_scale).round().max(1.0) as u32,
        )
    }

    pub fn set_window_shape(&self, shape: Option<WindowShape>) {
        self.window_edge.set_shape(shape);
    }

    pub fn transparent_window(&self) -> bool {
        self.window_edge.is_transparent()
    }

    pub fn gpu_error_count(&self) -> usize {
        self.device_health.error_count()
    }

    pub fn check_device(&self) -> Result<()> {
        self.device_health.check()
    }

    pub fn frames_skipped(&self) -> u32 {
        self.surface_frames_skipped.get()
    }

    pub fn lose_device_after(&self, after: Duration) {
        self.device_health.lose_after(after);
    }

    pub fn acquire_ms(&self) -> f64 {
        self.last_acquire_ms.get()
    }

    pub fn wait_for_gpu(&self, timeout: Duration) {
        let _ = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(timeout),
        });
    }

    pub fn render_gui(&mut self, data: &GuiRenderData, background: [f32; 4]) -> Result<()> {
        self.device_health.check()?;
        let started = Instant::now();
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Lost | wgpu::CurrentSurfaceTexture::Outdated => {
                configure_surface(&self.surface, &self.device, &self.config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
                    wgpu::CurrentSurfaceTexture::Timeout
                    | wgpu::CurrentSurfaceTexture::Occluded => {
                        self.surface_frames_skipped
                            .set(self.surface_frames_skipped.get() + 1);
                        self.last_acquire_ms
                            .set(started.elapsed().as_secs_f64() * 1000.0);
                        return Ok(());
                    }
                    status => anyhow::bail!("failed to reacquire UI surface frame: {status:?}"),
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                self.surface_frames_skipped
                    .set(self.surface_frames_skipped.get() + 1);
                self.last_acquire_ms
                    .set(started.elapsed().as_secs_f64() * 1000.0);
                return Ok(());
            }
            status => anyhow::bail!("failed to acquire UI surface frame: {status:?}"),
        };
        self.last_acquire_ms
            .set(started.elapsed().as_secs_f64() * 1000.0);

        let clear_view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("ui_frame_view"),
            format: Some(self.config.format),
            ..Default::default()
        });
        let gui_view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("ui_frame_gui_view"),
            format: Some(self.gui_surface_format),
            ..Default::default()
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("ui_frame_encoder"),
            });
        drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ui_clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &clear_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(background[0]),
                        g: f64::from(background[1]),
                        b: f64::from(background[2]),
                        a: f64::from(background[3]),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));

        let viewport = (self.config.width, self.config.height);
        let scaled;
        let data = if self.gui_scale == 1.0 {
            data
        } else {
            scaled = data.scaled(self.gui_scale);
            &scaled
        };
        let image_slots = if data.images.is_empty() && self.gui_images.is_none() {
            Vec::new()
        } else {
            let images = self
                .gui_images
                .get_or_insert_with(|| GuiImages::new(&self.device));
            let boxes = image_boxes(data);
            let slots = images.resolve(
                &self.device,
                &self.queue,
                &mut encoder,
                &data.images,
                &boxes,
            );
            if images.take_replaced() || self.gui_image_atlas_unbound {
                self.gui.set_image_atlas(&self.device, images.view());
                self.gui_image_atlas_unbound = false;
            }
            slots
        };
        self.gui
            .prepare(&self.device, &self.queue, viewport, data, &[], &image_slots)?;
        self.gui.draw_over(
            &self.device,
            &self.queue,
            &mut encoder,
            &gui_view,
            &frame.texture,
        );
        self.window_edge.draw(
            &self.device,
            &self.queue,
            &mut encoder,
            &frame.texture,
            viewport,
            self.gui_surface_format,
        );
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame);
        let _ = self.device.poll(wgpu::PollType::Poll);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn world_device_requires_extended_webgpu_limits() {
        let promised = wgpu::Limits {
            max_sampled_textures_per_shader_stage: 16,
            max_storage_buffers_per_shader_stage: 8,
            ..wgpu::Limits::default()
        };
        let offered = |textures, buffers| wgpu::Limits {
            max_sampled_textures_per_shader_stage: textures,
            max_storage_buffers_per_shader_stage: buffers,
            ..promised.clone()
        };
        assert!(enough_for_the_world(&promised).is_err());
        assert!(enough_for_the_world(&offered(48, 8)).is_err());
        assert!(enough_for_the_world(&offered(16, 10)).is_err());
        assert!(enough_for_the_world(&offered(48, 10)).is_ok());
    }
}
