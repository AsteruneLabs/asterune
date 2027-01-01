#![allow(dead_code, clippy::unused_self)]

use std::sync::Arc;

use anyhow::Result;
use winit::window::Window;

use crate::app::state::EngineState;
use crate::render::Gfx;

pub(crate) const PANEL_PIXELS: (u32, u32) = (1920, 1200);
pub(crate) const PANEL_GUI_SCALE: f32 = 1.75;

pub(crate) struct GraphicsStart {
    pub gfx: Gfx,
}

pub(crate) fn start(
    window: &Arc<Window>,
    config: &crate::EngineConfig,
    headless: bool,
    size: (u32, u32),
    _title: &str,
) -> Result<GraphicsStart> {
    let asked = config.vr == Some(true)
        || (config.vr.is_none()
            && (config.vr_required
                || crate::xr::requested_by_environment()
                || crate::xr::simulator_requested()));
    if asked {
        tracing::warn!("VR is not in this build (the `xr` module); running in desktop mode");
    }
    let gfx = if headless {
        let gfx = Gfx::new_offscreen(size.0, size.1)?;
        gfx.set_offscreen_readback(false);
        gfx.set_temporal_accumulation(true);
        gfx
    } else {
        Gfx::new(Arc::clone(window), window.inner_size().into())?
    };
    Ok(GraphicsStart { gfx })
}

impl EngineState {
    pub(crate) fn stop_vr(&mut self) {}

    pub(crate) fn has_headset(&self) -> bool {
        false
    }

    pub(crate) fn vr_simulator_frame(&mut self, _dt: f32) {}

    pub(crate) fn vr_simulator_scale(&self) -> f32 {
        1.0
    }
}

pub(crate) mod sim {
    use winit::keyboard::KeyCode;

    pub(crate) enum VrSimulator {}

    impl VrSimulator {
        pub(crate) fn key(&mut self, _code: KeyCode, _pressed: bool) -> bool {
            match *self {}
        }

        pub(crate) fn mouse(&mut self, _right_button: bool, _pressed: bool) {
            match *self {}
        }

        pub(crate) fn release(&mut self) {
            match *self {}
        }
    }

    pub(crate) enum SimPanel {}
}

pub(crate) fn headset_requested(_config: &crate::EngineConfig) -> bool {
    false
}
