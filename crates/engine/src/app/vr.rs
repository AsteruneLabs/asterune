#[cfg(openxr)]
mod pointer;
#[cfg(openxr)]
mod runtime;
use std::sync::Arc;

use anyhow::Result;
use glam::{Quat, Vec3};
#[cfg(openxr)]
pub(crate) use runtime::{EyeScene, VrRuntime, render_eyes};
use winit::window::Window;

use crate::app::state::EngineState;
use crate::render::Gfx;
use crate::render::gui_input::GuiPointerEvent;
use crate::xr;
use crate::xr::{DEFAULT_EYE_HEIGHT_METRES, XrPose};

pub(crate) const AVATAR_EYE_HEIGHT: f32 = 1.26;
pub(crate) const PANEL_PIXELS: (u32, u32) = (1920, 1200);
pub(crate) const PANEL_GUI_SCALE: f32 = 1.75;

pub(crate) struct GraphicsStart {
    pub gfx: Gfx,
    pub simulate: bool,
    #[cfg(openxr)]
    pub runtime: Option<VrRuntime>,
}

#[derive(Debug, PartialEq, Eq)]
enum LaunchMode {
    Desktop,
    Headset,
    Simulator,
}

impl LaunchMode {
    fn resolve(
        explicit: Option<bool>,
        required: bool,
        headset_env: bool,
        simulator_env: bool,
    ) -> Self {
        match explicit {
            Some(false) => Self::Desktop,
            Some(true) => Self::Headset,
            None if simulator_env => Self::Simulator,
            None if required || headset_env => Self::Headset,
            None => Self::Desktop,
        }
    }
}

pub(crate) fn headset_requested(config: &crate::EngineConfig) -> bool {
    LaunchMode::resolve(
        config.vr,
        config.vr_required,
        xr::requested_by_environment(),
        xr::simulator_requested(),
    ) == LaunchMode::Headset
}

pub(crate) fn start(
    window: &Arc<Window>,
    config: &crate::EngineConfig,
    headless: bool,
    size: (u32, u32),
    title: &str,
) -> Result<GraphicsStart> {
    let mode = LaunchMode::resolve(
        config.vr,
        config.vr_required,
        xr::requested_by_environment(),
        xr::simulator_requested(),
    );
    let mut simulate = mode == LaunchMode::Simulator;
    #[cfg(openxr)]
    let mut runtime = None;
    let gfx = if headless {
        let gfx = Gfx::new_offscreen(size.0, size.1)?;
        gfx.set_offscreen_readback(false);
        gfx.set_temporal_accumulation(true);
        gfx
    } else if mode == LaunchMode::Headset {
        #[cfg(openxr)]
        let result = VrRuntime::start(window, title);
        #[cfg(not(openxr))]
        let result: Result<()> = {
            let _ = title;
            Err(anyhow::anyhow!(
                "OpenXR headsets are not supported on Android"
            ))
        };
        match result {
            #[cfg(openxr)]
            Ok(start) => {
                runtime = Some(start.runtime);
                start.gfx
            }
            #[cfg(not(openxr))]
            Ok(()) => unreachable!(),
            Err(error) => {
                simulate = config.vr_required;
                tracing::warn!(
                    "VR unavailable; running in {}: {error:#}",
                    if simulate {
                        "the VR simulator"
                    } else {
                        "desktop mode"
                    }
                );
                Gfx::new(Arc::clone(window), window.inner_size().into())?
            }
        }
    } else {
        Gfx::new(Arc::clone(window), window.inner_size().into())?
    };
    Ok(GraphicsStart {
        gfx,
        simulate,
        #[cfg(openxr)]
        runtime,
    })
}

impl EngineState {
    pub(crate) fn stop_vr(&mut self) {
        #[cfg(openxr)]
        if let Some(mut vr) = self.xr.headset.take() {
            vr.shutdown(&mut self.gfx);
        }
    }

    pub(crate) fn has_headset(&self) -> bool {
        #[cfg(openxr)]
        {
            self.xr.headset.is_some()
        }
        #[cfg(not(openxr))]
        {
            false
        }
    }

    pub(crate) fn vr_simulator_frame(&mut self, dt: f32) {
        let Some(sim) = &self.xr.sim else {
            return;
        };
        if !self.world.borrow().vr().enabled {
            let device = sim.device_name;
            self.gameplay().set_vr_device(Some(device));
        }
        let Some(sim) = &self.xr.sim else {
            return;
        };
        let position = self.camera.eye_position();
        let forward = self.camera.forward();
        let rotation = Quat::from_mat4(
            &glam::camera::rh::view::look_to_mat4(position, forward, Vec3::Y).inverse(),
        );
        let scale = self.vr_simulator_scale();
        let mut frame = sim.frame((position, rotation), scale);
        let (comfort, panel_visible, requests) = {
            let mut world = self.world.borrow_mut();
            let vr = world.vr();
            let (comfort, panel_visible) = (vr.comfort, vr.gui_panel_visible);
            (comfort, panel_visible, world.take_vr_requests())
        };
        for request in &requests {
            if *request == asterune_game_core::VrRequest::RecenterGuiPanel
                && let Some(panel) = self.xr.sim_panel.as_mut()
            {
                panel.panel.snap_to(XrPose {
                    position: position / scale,
                    orientation: rotation,
                });
            }
        }
        self.drive_sim_panel(
            &mut frame,
            (position, rotation),
            scale,
            comfort,
            panel_visible,
            dt,
        );
        self.gameplay().set_vr_frame(frame);
        for request in requests {
            match request {
                asterune_game_core::VrRequest::Turn { radians } => {
                    self.world.borrow_mut().turn_live_rig(radians);
                }
                asterune_game_core::VrRequest::Vibrate {
                    hand,
                    amplitude,
                    seconds,
                    ..
                } => {
                    tracing::debug!(
                        "VR simulator: {} hand haptic pulse {amplitude:.2} for {seconds:.2} s",
                        if hand == 0 { "left" } else { "right" }
                    );
                }
                _ => {}
            }
        }
    }

    pub(crate) fn vr_simulator_scale(&self) -> f32 {
        self.world
            .borrow()
            .vr_world_scale_override()
            .unwrap_or_else(|| xr::automatic_scale(AVATAR_EYE_HEIGHT, DEFAULT_EYE_HEIGHT_METRES))
    }

    fn drive_sim_panel(
        &mut self,
        frame: &mut asterune_game_core::VrFrameInput,
        head: (Vec3, Quat),
        scale: f32,
        comfort: asterune_game_core::VrComfort,
        visible: bool,
        dt: f32,
    ) {
        let window = self.window.inner_size();
        let window = (window.width as f32, window.height as f32);
        let centre = (window.0 * 0.5, window.1 * 0.5);
        let locked = self.controls.cursor_locked;
        let viewport = self.gfx.gui_viewport();
        let Some(panel) = self.xr.sim_panel.as_mut() else {
            return;
        };
        let metres = XrPose {
            position: head.0 / scale,
            orientation: head.1,
        };
        panel.panel.follow(metres, dt);
        frame.gui_panel = visible.then(|| {
            (
                (
                    panel.panel.pose.position * scale,
                    panel.panel.pose.orientation,
                ),
                panel.panel.size * scale,
            )
        });
        let at = if locked {
            centre
        } else {
            panel.cursor.unwrap_or(centre)
        };
        let direction = panel.ray(at, window);
        let hit = visible
            .then(|| panel.panel.hit(panel.eye / scale, direction))
            .flatten();
        let hit = hit.filter(|hit| {
            self.gui_catches_pointer_at((
                hit.uv.x * viewport.0 as f32,
                hit.uv.y * viewport.1 as f32,
            ))
        });
        let Some(panel) = self.xr.sim_panel.as_mut() else {
            return;
        };
        let was_on_gui = std::mem::replace(&mut panel.on_gui, hit.is_some());
        match hit {
            Some(hit) => {
                self.note_pointer_moved((
                    hit.uv.x * viewport.0 as f32,
                    hit.uv.y * viewport.1 as f32,
                ));
                let point = self.xr.sim_panel.as_ref().map_or(Vec3::ZERO, |panel| {
                    panel.eye + direction * hit.distance * scale
                });
                let user = head.1.inverse() * (point - head.0);
                let hand = if comfort.dominant_hand == 1 { 0 } else { 1 };
                if comfort.laser_pointer != 0
                    && let Some((from, _)) = frame.hands[hand].grip
                {
                    let towards = (user - from).normalize_or(-Vec3::Z);
                    let aim = Quat::from_mat4(
                        &glam::camera::rh::view::look_to_mat4(Vec3::ZERO, towards, Vec3::Y)
                            .inverse(),
                    );
                    let pointer = &mut frame.hands[hand];
                    pointer.aim = Some((from, aim));
                    pointer.pointer_on_gui = true;
                    pointer.pointer_distance = Some((user - from).length());
                }
            }
            None => {
                if was_on_gui {
                    self.process_gui_pointer(GuiPointerEvent::LeftViewport);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LaunchMode;

    #[test]
    fn explicit_launch_overrides_environment_and_required_defaults() {
        use LaunchMode::*;
        assert_eq!(LaunchMode::resolve(Some(false), true, true, true), Desktop);
        assert_eq!(LaunchMode::resolve(Some(true), false, false, true), Headset);
        assert_eq!(LaunchMode::resolve(None, true, false, false), Headset);
        assert_eq!(LaunchMode::resolve(None, true, true, true), Simulator);
        assert_eq!(LaunchMode::resolve(None, false, false, false), Desktop);
    }
}
