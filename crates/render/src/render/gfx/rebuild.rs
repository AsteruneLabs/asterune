use std::sync::Arc;

use anyhow::{Context, Result};

use super::device::Output;
use super::{Gfx, RenderTarget};
use crate::render::builtin_shaders::{self, ShaderSet};
use crate::render::ui_gfx::{FullRenderer, UiGfx};

impl FullRenderer {
    pub fn build(self) -> Result<Gfx> {
        super::pipeline_cache::give_way();
        let size = (self.config.width, self.config.height);
        Gfx::new_drawing_to(
            None,
            self.instance,
            self.adapter,
            self.device,
            self.queue,
            Output::HandedOver(self.config, self.device_health),
            size,
        )
    }
}

impl Gfx {
    pub fn rebuilt(&mut self, shaders: Arc<ShaderSet>) -> Result<Gfx> {
        self.finish_presenting();
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let adapter = self
            .adapter
            .clone()
            .context("this renderer did not keep its adapter")?;
        let instance = self
            .report_instance
            .clone()
            .context("this renderer did not keep its instance")?;
        let surface = match std::mem::replace(&mut self.target, RenderTarget::Detached) {
            RenderTarget::Surface(surface) => Some(surface),
            other => {
                self.target = other;
                None
            }
        };
        let had_surface = surface.is_some();
        let previous = builtin_shaders::current();
        builtin_shaders::install(shaders);
        let built = Gfx::new_on_device(
            None,
            instance,
            adapter,
            self.device.clone(),
            self.queue.unguarded().clone(),
            surface,
            self.config.width,
            self.config.height,
            self.config.format,
        );
        let mut next = match built {
            Ok(next) => next,
            Err(error) => {
                builtin_shaders::install_current(previous);
                return Err(error.context("the renderer could not be made again"));
            }
        };
        if !had_surface {
            next.offscreen_readback.set(self.offscreen_readback.get());
        }
        next.carry_from(self);
        Ok(next)
    }

    pub(in crate::render) fn take_window(&mut self, ui: UiGfx) {
        let built_for = (self.config.width, self.config.height);
        let size = (ui.config.width, ui.config.height);
        self.target = RenderTarget::Surface(ui.surface);
        self.config = ui.config;
        self.present_modes = ui.present_modes;
        self.gui = ui.gui;
        self.gui_images = ui.gui_images;
        self.gui_image_atlas_unbound = ui.gui_image_atlas_unbound;
        self.gui_scale = ui.gui_scale;
        self.window_edge = ui.window_edge;
        self._lease = ui.lease;
        if size != built_for {
            self.resize(size.0, size.1);
        }
    }

    fn carry_from(&mut self, old: &mut Gfx) {
        self.gui_scale = old.gui_scale;
        self.gui_target.set(old.gui_target.get());
        self.offscreen_readback.set(old.offscreen_readback.get());
        self.set_temporal_accumulation(old.temporal_accumulates());
        self.threaded_submit.set(old.threaded_submit.get());
        self.world_viewport.set(old.world_viewport.get());
        self.world_clear.set(old.world_clear.get());
        self.exposure.set(old.exposure.get());
        self.frame_seconds.set(old.frame_seconds.get());
        #[cfg(feature = "render-water")]
        {
            self.water.flow.set(old.water.flow.get());
            self.water.elapsed.set(old.water.elapsed.get());
            self.water.sea.replace(old.water.sea.take());
        }
        #[cfg(feature = "render-atmosphere")]
        self.clouds.take_over_clock(&old.clouds);
        self.post.set_seconds(old.post.seconds());
        #[cfg(feature = "particles")]
        if let (Some(next), Some(old)) = (&self.gpu_particles, &old.gpu_particles) {
            next.take_over_clock(old);
        }
        self.temporal.frame.set(old.temporal.frame.get());
        self.temporal.sequence.set(old.temporal.sequence.get());
        self.temporal.holds.set(old.temporal.holds.get());
        self.frame_stream.swap(&old.frame_stream);
        std::mem::swap(&mut self.capture, &mut old.capture);
        std::mem::swap(&mut self.graph, &mut old.graph);
        std::mem::swap(&mut self.plan, &mut old.plan);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("renderer_take_over"),
            });
        self.auto_exposure
            .take_over(&old.auto_exposure, &mut encoder);
        self.queue.submit(std::iter::once(encoder.finish()));
        self.reset_temporal_history();
    }
}
