pub(crate) mod asset_loader;
mod client_scripts;
mod core_ui;
mod dev_tools;
mod embedded;
mod gamepads;
pub(crate) mod gameplay_input;
pub(crate) mod gpu_slot;
mod inspector;
pub(crate) mod keys;
pub(crate) mod lod_workers;
mod mesh_override;
pub(crate) mod native_menu;
mod networking;
mod performance;
mod prediction;
mod presentation;
mod profile_stream;
pub(crate) mod renderer_build;
mod scripted_input;
mod simulation;
pub(crate) mod sky;
mod state;
mod static_batch;
pub(crate) mod taskbar;
pub(crate) mod titlebar_prefs;
#[cfg(feature = "xr")]
pub(crate) mod vr;
#[cfg(not(feature = "xr"))]
#[path = "app/vr_absent.rs"]
pub(crate) mod vr;
#[cfg(feature = "xr")]
pub(crate) mod vr_sim;
mod window_input;
#[cfg(not(feature = "xr"))]
pub(crate) use self::vr::sim as vr_sim;
pub(crate) mod system_window;
pub(crate) mod window_chrome;
pub(crate) mod window_placement;

#[cfg(test)]
mod tests;

use asterune_platform::time::Instant;
use std::rc::Rc;

use anyhow::{Context, Result};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

pub(crate) use self::asset_loader::sources::{
    load_custom_mesh_data, load_decal_pixels, load_environment, load_light_cookie,
    load_light_profile, load_sky_face_pixels,
};
pub(crate) use self::presentation::lod_sync::MODEL_LOD_DISABLED;
pub(crate) use self::presentation::parts::decal_face_dimensions;
#[cfg(all(test, feature = "particles"))]
pub(crate) use self::presentation::ribbon_sync::BUILTIN_PARTICLE_TEXTURE_KEYS;
pub(crate) use self::presentation::ribbon_sync::ParticleTextureIds;
pub(crate) use self::presentation::surface_sync::{
    EntitySurfaces, FarPart, PartTextureStore, SurfaceMapsRequest, part_far_look,
    part_surface_appearance,
};
pub(crate) use self::state::setup::particle_batcher;
pub(crate) use self::static_batch::part_lod;
use crate::app::state::EngineState;
use crate::app::state::touch::TouchPhase;
use crate::gui_host::WheelDelta;
use crate::render::MeshLods;
use crate::{EngineConfig, diagnostics};

const EMULATED_FINGER: u64 = u64::MAX - 1;

const MAX_FRAME_DT: f32 = 0.1;
const FIXED_SIM_DT: f32 = 1.0 / 240.0;
const MAX_SIM_STEPS_PER_FRAME: f32 = 4.0;
const SEND_INTERVAL: f32 = 1.0 / 20.0;
const OWNED_PHYSICS_REFRESH_ROUNDS: u64 = 20;
const SANDBOX_PLAYER_ID: i64 = 1;

struct CachedGeometry {
    lods: Rc<MeshLods>,
    last_used: u64,
}

pub(crate) struct CachedTexture {
    view: Rc<wgpu::TextureView>,
    last_used: u64,
}

pub fn run(config: EngineConfig) -> Result<()> {
    run_on(event_loop()?, config)
}

pub(crate) fn event_loop() -> Result<EventLoop<()>> {
    if asterune_env::HEADLESS.flag() || asterune_env::EMBED.is_set() {
        window_chrome::event_loop_outside_dock(false)
    } else {
        EventLoop::new()
    }
    .context("failed to create event loop")
}

#[cfg(target_os = "windows")]
pub(crate) struct WindowsTimerGuard;

#[cfg(target_os = "windows")]
impl WindowsTimerGuard {
    pub(crate) fn acquire() -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(uPeriod: u32) -> u32;
        }
        // SAFETY: paired with `timeEndPeriod(1)` in `Drop`.
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}

#[cfg(target_os = "windows")]
impl Drop for WindowsTimerGuard {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeEndPeriod(uPeriod: u32) -> u32;
        }
        // SAFETY: balances the `timeBeginPeriod(1)` acquired in `acquire`.
        unsafe {
            timeEndPeriod(1);
        }
    }
}

pub fn run_on(event_loop: EventLoop<()>, config: EngineConfig) -> Result<()> {
    run_switching(event_loop, config, SessionSwitching::default(), None).map(|_| ())
}

pub type NextSession = Box<dyn FnMut(&asterune_game_core::SessionSwitch) -> Result<EngineConfig>>;

#[derive(Clone, Copy, Debug, Default)]
pub struct SessionSwitching {
    pub join: bool,
    pub host: bool,
}

pub fn run_switching(
    event_loop: EventLoop<()>,
    config: EngineConfig,
    switching: SessionSwitching,
    next: Option<NextSession>,
) -> Result<Option<asterune_game_core::SessionSwitch>> {
    #[cfg(target_os = "windows")]
    let _timer = WindowsTimerGuard::acquire();
    event_loop.set_control_flow(BETWEEN_FRAMES);
    let mut app = EngineApplication::new(config);
    app.switching = switching;
    app.next = next;
    #[cfg(target_family = "wasm")]
    {
        use winit::platform::web::EventLoopExtWebSys;
        event_loop.spawn_app(app);
        Ok(None)
    }
    #[cfg(not(target_family = "wasm"))]
    {
        event_loop.run_app(&mut app).context("event loop failed")?;
        match app.take_error() {
            Some(error) => Err(error),
            None => Ok(app.switch.take()),
        }
    }
}

pub struct EngineApplication {
    config: Option<EngineConfig>,
    state: Option<EngineState>,
    error: Option<anyhow::Error>,
    switching: SessionSwitching,
    switch: Option<asterune_game_core::SessionSwitch>,
    next: Option<NextSession>,
}

const PRECISE_WAKE: asterune_platform::time::Duration =
    asterune_platform::time::Duration::from_micros(1500);

impl EngineApplication {
    pub fn new(config: EngineConfig) -> Self {
        asterune_game_core::start_physics_workers("asterune-physics");
        Self {
            config: Some(config),
            state: None,
            error: None,
            switching: SessionSwitching::default(),
            switch: None,
            next: None,
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        self.error = Some(error);
        event_loop.exit();
    }

    pub fn take_error(&mut self) -> Option<anyhow::Error> {
        self.error.take()
    }

    fn leave(&mut self, event_loop: &ActiveEventLoop) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let switch = state.session.switch.take();
        if let (Some(asked), Some(next)) = (&switch, self.next.as_mut())
            && !state.gfx.capture_complete()
        {
            match next(asked) {
                Ok(config) => {
                    self.move_to(event_loop, config);
                    return;
                }
                Err(error) => {
                    tracing::error!("Cannot move to the session asked for: {error:#}");
                    state.session.leave_requested = false;
                    return;
                }
            }
        }
        self.switch = switch;
        state.shutdown();
        event_loop.exit();
    }

    fn move_to(&mut self, event_loop: &ActiveEventLoop, config: EngineConfig) {
        let Some(mut old) = self.state.take() else {
            return;
        };
        old.shutdown();
        let reused = state::setup::ReusedWindow {
            window: std::sync::Arc::clone(&old.window),
            #[cfg(desktop)]
            screen_reader: old.screen_reader.take(),
        };
        drop(old);
        tracing::info!("Starting the next session in this window");
        match EngineState::new_in(event_loop, config, Some(reused)) {
            Ok(state) => {
                state
                    .world
                    .borrow_mut()
                    .set_session_switching(self.switching.join, self.switching.host);
                state.window.request_redraw();
                self.state = Some(state);
            }
            Err(error) => {
                diagnostics::report_failure(&format!("{error:#}"));
                self.fail(event_loop, error);
            }
        }
    }
}

pub(crate) const BETWEEN_FRAMES: ControlFlow = if cfg!(target_family = "wasm") {
    ControlFlow::Wait
} else {
    ControlFlow::Poll
};

impl ApplicationHandler for EngineApplication {
    fn new_events(&mut self, _event_loop: &ActiveEventLoop, _cause: winit::event::StartCause) {
        asterune_telemetry::busy();
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_mut() {
            if let Err(error) = state.resume() {
                diagnostics::report_failure(&format!("{error:#}"));
                self.fail(event_loop, error);
            }
            return;
        }
        let Some(config) = self.config.take() else {
            return;
        };
        match EngineState::new(event_loop, config) {
            Ok(state) => {
                state
                    .world
                    .borrow_mut()
                    .set_session_switching(self.switching.join, self.switching.host);
                self.state = Some(state);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn suspended(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_mut() {
            state.suspend();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        #[cfg(desktop)]
        if let Some(reader) = state.screen_reader.as_mut() {
            reader.process_event(&state.window, &event);
        }
        match event {
            WindowEvent::CloseRequested => {
                if state.close_requested() {
                    state.shutdown();
                    event_loop.exit();
                }
            }
            WindowEvent::DroppedFile(path) => state.dropped_files.push(path),
            WindowEvent::Moved(position) => {
                if let Some(placement) = state.placement.as_mut() {
                    placement.note_change(asterune_platform::time::Instant::now());
                }
                state.note_window_moved(position);
            }
            WindowEvent::Resized(size) => {
                if let Some(placement) = state.placement.as_mut() {
                    placement.note_change(asterune_platform::time::Instant::now());
                }
                state.note_window_resized();
                if state.is_suspended() || state.is_embedded() || state.headless {
                    return;
                }
                #[cfg(openxr)]
                match state.xr.headset.as_mut() {
                    Some(vr) => vr.mirror.resize(&state.gfx.device, size.width, size.height),
                    None => {
                        state.gfx.resize(size.width, size.height);
                        state.apply_gui_scale();
                    }
                }
                #[cfg(not(openxr))]
                {
                    state.gfx.resize(size.width, size.height);
                    state.apply_gui_scale();
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                state.apply_gui_scale();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                state.on_modifiers(modifiers.state());
            }
            WindowEvent::Ime(_) | WindowEvent::Touch(_) if state.world_held() => {
                state.input_held_back();
            }
            WindowEvent::Ime(ime) => {
                state.process_gui_ime(&ime);
            }
            WindowEvent::Focused(focused) => {
                state.note_window_focus(focused);
                state.on_focus(focused);
            }
            WindowEvent::Touch(touch) => {
                let phase = match touch.phase {
                    winit::event::TouchPhase::Started => TouchPhase::Started,
                    winit::event::TouchPhase::Moved => TouchPhase::Moved,
                    winit::event::TouchPhase::Ended => TouchPhase::Ended,
                    winit::event::TouchPhase::Cancelled => TouchPhase::Cancelled,
                };
                let at = (touch.location.x as f32, touch.location.y as f32);
                state.process_touch(touch.id, phase, at);
            }
            WindowEvent::CursorMoved { position, .. } => {
                state.on_cursor_moved(position.x as f32, position.y as f32);
            }
            WindowEvent::CursorLeft { .. } => state.on_cursor_left(),
            WindowEvent::MouseInput {
                state: button_state,
                button,
                ..
            } => state.on_mouse_button(button, button_state == ElementState::Pressed),
            WindowEvent::KeyboardInput { event, .. } => {
                state.on_key(
                    event.physical_key,
                    event.text.as_deref(),
                    event.state == ElementState::Pressed,
                    event.repeat,
                );
            }
            WindowEvent::MouseWheel { delta, .. } => {
                state.on_wheel(match delta {
                    MouseScrollDelta::LineDelta(x, y) => WheelDelta::lines(x, y),
                    MouseScrollDelta::PixelDelta(pos) => {
                        WheelDelta::pixels(pos.x as f32, pos.y as f32)
                    }
                });
            }
            WindowEvent::RedrawRequested if state.is_suspended() => {}
            WindowEvent::RedrawRequested if state.has_headset() => {}
            WindowEvent::RedrawRequested if state.headless => {}
            #[cfg(target_family = "wasm")]
            WindowEvent::RedrawRequested if !crate::web::ready_to_draw() => {
                state.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = state.frame() {
                    diagnostics::report_failure(&format!("{error:#}"));
                    self.error = Some(error);
                    event_loop.exit();
                }
                #[cfg(target_family = "wasm")]
                crate::web::frame::drawn();
                if state.session.leave_requested || state.gfx.capture_complete() {
                    self.leave(event_loop);
                }
            }
            _ => {}
        }
    }

    #[cfg(target_family = "wasm")]
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        crate::web::ended(self.error.take());
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        if let DeviceEvent::MouseMotion { delta } = event
            && !state.is_embedded()
        {
            state.on_mouse_motion(delta.0 as f32, delta.1 as f32);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let _idle = crate::telemetry::Idle;
        if let Some(state) = self.state.as_mut() {
            if let Some(placement) = state.placement.as_mut() {
                placement.tick(Instant::now(), &state.window);
            }
            state.sync_system(event_loop);
        }
        #[cfg(target_family = "wasm")]
        crate::web::between_frames();
        if let Some(state) = self.state.as_mut()
            && state.headless
            && !state.is_suspended()
        {
            if let Some(deadline) = state.frame_deadline() {
                let now = Instant::now();
                if deadline > now + PRECISE_WAKE {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(deadline - PRECISE_WAKE));
                    return;
                }
                if deadline > now {
                    asterune_platform::thread::sleep(deadline - now);
                }
            }
            state.gfx.wait_for_gpu();
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Err(error) = state.frame() {
                diagnostics::report_failure(&format!("{error:#}"));
                self.fail(event_loop, error);
                return;
            }
            if state.session.leave_requested || state.gfx.capture_complete() {
                self.leave(event_loop);
            }
            return;
        }
        if let Some(state) = self.state.as_mut()
            && state.has_headset()
        {
            event_loop.set_control_flow(ControlFlow::Poll);
            if let Err(error) = state.frame() {
                diagnostics::report_failure(&format!("{error:#}"));
                self.fail(event_loop, error);
                return;
            }
            if state.session.leave_requested || state.gfx.capture_complete() {
                self.leave(event_loop);
            }
            return;
        }
        let Some(state) = self.state.as_ref() else {
            return;
        };
        if state.is_suspended() {
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }
        match state.frame_deadline() {
            Some(deadline) if deadline > Instant::now() => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
            }
            _ => {
                state.gfx.wait_for_gpu();
                event_loop.set_control_flow(BETWEEN_FRAMES);
                state.window.request_redraw();
            }
        }
    }
}
