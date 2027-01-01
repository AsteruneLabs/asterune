use asterune_platform::time::Instant;

use asterune_game_core::enums::{USER_INPUT_STATE_CHANGE, USER_INPUT_TYPE_MOUSE_MOVEMENT};
use asterune_game_core::{CoreActionRequest, InputEvent};
use asterune_game_protocol::ClientMessage;
use glam::Vec3;
use winit::keyboard::PhysicalKey;

use crate::app::keys::script_key_code;
use crate::app::scripted_input::ScriptedAction;
use crate::app::state::EngineState;
use crate::gui_host::{TextModifiers, WheelDelta};
use crate::network::NetworkClient;
use crate::render::gui_input::GuiPointerEvent;
use crate::settings::ClientSettings;
use crate::{remote, render, settings};

#[derive(Default)]
pub(in crate::app) struct PointerMotion {
    at: Option<(f32, f32)>,
    pending: Option<(f32, f32)>,
    travel: (f32, f32),
}

impl PointerMotion {
    fn moved_to(&mut self, at: (f32, f32), locked: bool) {
        if locked {
            self.at = None;
            return;
        }
        let travel = match self.at {
            Some(previous) => (at.0 - previous.0, at.1 - previous.1),
            None => (0.0, 0.0),
        };
        self.at = Some(at);
        self.queue(at, travel);
    }

    fn travelled(&mut self, at: (f32, f32), travel: (f32, f32)) {
        self.queue(at, travel);
    }

    fn queue(&mut self, at: (f32, f32), travel: (f32, f32)) {
        self.pending = Some(at);
        self.travel = (self.travel.0 + travel.0, self.travel.1 + travel.1);
    }

    pub(super) fn forget(&mut self) {
        self.at = None;
    }

    pub(in crate::app) fn hold(&mut self) {
        self.travel = (0.0, 0.0);
    }

    fn take(&mut self) -> Option<((f32, f32), (f32, f32))> {
        let at = self.pending.take()?;
        Some((at, std::mem::replace(&mut self.travel, (0.0, 0.0))))
    }
}

impl EngineState {
    pub(super) fn process_core_action_requests(&mut self) {
        let local_messages = self.world.borrow_mut().take_chat_requests();
        for message in local_messages {
            if self.session.networked {
                continue;
            }
            if let Some(script) = &self.script {
                script.fire_player_chatted(self.local_player_id, &message);
            } else {
                self.world
                    .borrow_mut()
                    .record_chat(self.local_player_id, &message);
            }
        }

        let requests = self.world.borrow_mut().take_core_actions();
        for request in requests {
            match request {
                CoreActionRequest::LeaveGame => self.session.leave_requested = true,
                CoreActionRequest::Rejoin => self.rejoin(),
            }
        }
        if let Some(switch) = self.world.borrow_mut().take_session_switch() {
            tracing::info!("Leaving this session for another: {switch:?}");
            self.session.switch = Some(switch);
            self.session.leave_requested = true;
        }

        let changed = settings::store_requested(&mut self.world.borrow_mut());
        if let Some(settings) = changed {
            self.apply_settings(settings);
        }
    }

    fn apply_settings(&mut self, settings: ClientSettings) {
        let rescaled = settings.ui_scale != self.settings.ui_scale;
        self.settings = settings;
        self.world
            .borrow_mut()
            .set_client_settings(crate::settings::player::resolved());
        if rescaled {
            self.apply_gui_scale();
        }
        self.gfx.set_vsync(settings.vsync);
        self.apply_output_volume();
        if !crate::render::sampling_is_current(settings) {
            self.resample_renderer();
        }
        let anisotropy = self.gfx.texture_anisotropy();
        if self.gfx.apply_quality(settings.profile()) {
            self.parts_view.bundle = None;
            self.parts_view.bundle_signature.clear();
            if self.gfx.texture_anisotropy() != anisotropy {
                self.rebind_meshes();
            }
        }
    }

    fn rebind_meshes(&mut self) {
        let gfx = &self.gfx;
        for store in [
            &mut self.parts_view.meshes,
            &mut self.custom_meshes.meshes,
            &mut self.imported.meshes,
            &mut self.decals.meshes,
        ] {
            store.values_mut().for_each(|mesh| mesh.rebind(gfx));
        }
        for far in self.imported.far.values_mut() {
            far.mesh.rebind(gfx);
        }
    }

    pub(crate) fn apply_output_volume(&self) {
        let focused = self.window_focused;
        #[cfg(openxr)]
        let focused = self.xr.headset.as_ref().map_or(focused, |vr| {
            vr.session.state() == crate::xr::session::XrSessionState::Focused
        });
        let muted = self.suspended || (self.settings.mute_when_unfocused && !focused);
        #[cfg(not(feature = "audio"))]
        let _ = muted;
        #[cfg(feature = "audio")]
        self.sound
            .mixer
            .set_output_volume(if muted { 0.0 } else { self.settings.volume });
    }

    pub(crate) fn set_window_focused(&mut self, focused: bool) {
        if self.window_focused == focused {
            return;
        }
        self.window_focused = focused;
        self.apply_output_volume();
    }

    pub(crate) fn suspend(&mut self) {
        if std::mem::replace(&mut self.suspended, true) {
            return;
        }
        self.gfx.detach_surface();
        self.cancel_touches();
        self.gameplay().release_all_inputs();
        self.process_gui_pointer(GuiPointerEvent::Cancel);
        self.forget_pointer_position();
        self.apply_output_volume();
        tracing::info!("Suspended");
    }

    pub(crate) fn resume(&mut self) -> anyhow::Result<()> {
        if !self.suspended {
            return Ok(());
        }
        self.gfx
            .attach_surface(self.window.clone(), self.window.inner_size().into())?;
        self.suspended = false;
        self.clock.last_frame = Instant::now();
        self.clock.next_frame_at = None;
        self.apply_output_volume();
        self.apply_gui_scale();
        tracing::info!("Resumed");
        Ok(())
    }

    pub(crate) fn apply_gui_scale(&mut self) {
        if self.has_headset() || self.xr.sim_panel.is_some() {
            return;
        }
        let scale = self
            .embedded_gui_scale()
            .unwrap_or_else(|| gui_scale_for(&self.window, self.settings.ui_scale));
        self.gfx.set_gui_scale(scale);
        self.world
            .borrow_mut()
            .set_gui_viewport(self.gfx.gui_viewport());
    }

    pub(crate) fn note_keyboard_cover(&mut self) {
        let pixels = remote::keyboard_height();
        let viewport = self.gfx.gui_viewport();
        let cover = (pixels, viewport);
        if self.controls.keyboard_cover == cover {
            return;
        }
        let was_shown = self.controls.keyboard_cover.0 > 0;
        self.controls.keyboard_cover = cover;
        if was_shown && pixels == 0 && self.gui.focused_text_box().is_some() {
            self.gui.release_text_focus(&gui_frame!(self));
        }
        let Some(script) = &self.script else {
            return;
        };
        let height = (pixels as f32 / self.gfx.gui_scale()).min(viewport.1 as f32);
        script.set_on_screen_keyboard((height >= 1.0).then(|| {
            (
                glam::Vec2::new(0.0, viewport.1 as f32 - height),
                glam::Vec2::new(viewport.0 as f32, height),
            )
        }));
    }

    pub(crate) fn is_suspended(&self) -> bool {
        self.suspended
    }

    pub(crate) fn frame_deadline(&self) -> Option<Instant> {
        self.clock.next_frame_at
    }

    pub(crate) fn shutdown(&mut self) {
        if std::mem::replace(&mut self.session.shut_down, true) {
            return;
        }
        if let Some(placement) = self.placement.as_mut() {
            placement.save_now(&self.window);
        }
        self.stop_vr();
        if let Some(script) = &self.script {
            script.close();
            if self.net_sync.schema.is_none() {
                for _ in 0..600 {
                    if !script.close_pending() {
                        break;
                    }
                    script.settle_service_requests(
                        &mut self.services,
                        asterune_game_core::providers::Side::Authority,
                    );
                    script.step_simulation(1.0 / 60.0);
                }
            }
            script.drain_logs();
        }
    }

    fn rejoin(&mut self) {
        let Some(plan) = self.session.rejoin.clone() else {
            return;
        };
        self.close_network();
        self.session.join_loaded = false;
        self.net_sync.replicated = false;
        self.session.join_started = Instant::now();
        self.session.disconnected_reason = None;
        match NetworkClient::connect(
            &plan.address,
            plan.join.clone(),
            plan.join_payload.clone(),
            plan.timing,
        ) {
            Ok(client) => self.network = Some(client),
            Err(error) => self.session.disconnected_reason = Some(format!("{error:#}")),
        }
    }

    pub(crate) fn process_gui_ime(&mut self, ime: &winit::event::Ime) -> bool {
        self.gui.process_ime(&gui_frame!(self), ime)
    }

    pub(crate) fn process_gui_keyboard(
        &mut self,
        key: PhysicalKey,
        text: Option<&str>,
        pressed: bool,
    ) -> bool {
        self.gui.process_keyboard(
            &gui_frame!(self),
            key,
            text,
            pressed,
            TextModifiers::of(self.controls.modifiers),
            &mut |_| false,
        )
    }

    pub(crate) fn process_gui_scroll(&mut self, wheel: WheelDelta) -> bool {
        self.gui.process_scroll(&gui_frame!(self), wheel)
    }

    fn cursor_point(&self) -> Option<(f32, f32)> {
        let viewport = self.gfx.gui_viewport();
        if viewport.0 == 0 || viewport.1 == 0 {
            return None;
        }
        let centre = (viewport.0 as f32 * 0.5, viewport.1 as f32 * 0.5);
        Some(if self.controls.cursor_locked {
            centre
        } else {
            self.gui.mouse_position().unwrap_or(centre)
        })
    }

    pub(crate) fn dispatch_pointer_input(
        &mut self,
        input_type: u32,
        state: u32,
        scroll: f32,
        sunk: bool,
    ) {
        let (x, y) = self.cursor_point().unwrap_or((0.0, 0.0));
        self.gameplay().dispatch_input(
            InputEvent {
                input_type,
                state,
                key_code: 0,
                position: Vec3::new(x, y, scroll),
                delta: Vec3::new(0.0, 0.0, scroll),
            },
            sunk,
        );
    }

    fn dispatch_pointer_motion(&mut self, at: (f32, f32), travel: (f32, f32)) {
        let viewport = self.gfx.gui_viewport();
        match &self.script {
            Some(script) => script.set_mouse_position(
                self.local_player_id,
                at.0,
                at.1,
                viewport.0 as f32,
                viewport.1 as f32,
            ),
            None => self.world.borrow_mut().set_mouse_position(
                self.local_player_id,
                at.0,
                at.1,
                viewport.0 as f32,
                viewport.1 as f32,
            ),
        }
        if travel == (0.0, 0.0) || !super::touch::input_devices().mouse {
            return;
        }
        let processed = self.gui.active_hovered().is_some();
        self.gameplay().dispatch_input(
            InputEvent {
                input_type: USER_INPUT_TYPE_MOUSE_MOVEMENT,
                state: USER_INPUT_STATE_CHANGE,
                key_code: 0,
                position: Vec3::new(at.0, at.1, 0.0),
                delta: Vec3::new(travel.0, travel.1, 0.0),
            },
            processed,
        );
    }

    pub(crate) fn note_window_pointer_at(&mut self, at: (f32, f32)) {
        #[cfg(feature = "xr")]
        if let Some(panel) = self.xr.sim_panel.as_mut() {
            panel.cursor = Some(at);
            return;
        }
        let scale = self.gfx.gui_scale();
        self.note_pointer_at((at.0 / scale, at.1 / scale));
    }

    pub(crate) fn note_pointer_at(&mut self, at: (f32, f32)) {
        self.gfx.set_gui_pointer(Some([at.0, at.1]));
        self.note_pointer_moved(at);
        self.controls
            .pointer
            .moved_to(at, self.controls.cursor_locked);
    }

    pub(crate) fn note_pointer_travel(&mut self, travel: (f32, f32)) {
        let at = self.cursor_point().unwrap_or((0.0, 0.0));
        self.controls.pointer.travelled(at, travel);
    }

    pub(crate) fn forget_pointer_position(&mut self) {
        self.gfx.set_gui_pointer(None);
        self.controls.pointer.forget();
    }

    pub(super) fn flush_pointer_motion(&mut self) {
        let Some((at, travel)) = self.controls.pointer.take() else {
            return;
        };
        self.dispatch_pointer_motion(at, travel);
    }

    fn pointer_ray(&self, (x, y): (f32, f32)) -> Option<(Vec3, Vec3)> {
        let viewport = self.gfx.gui_viewport();
        if viewport.0 == 0 || viewport.1 == 0 {
            return None;
        }
        let ndc = glam::Vec2::new(
            (x / viewport.0 as f32) * 2.0 - 1.0,
            1.0 - (y / viewport.1 as f32) * 2.0,
        );
        let inverse = self.camera.view_proj(self.gfx.aspect()).inverse();
        let near = inverse.project_point3(ndc.extend(1.0));
        let direction = render::unproject_ray(inverse, ndc).normalize_or_zero();
        (direction != Vec3::ZERO).then_some((near, direction))
    }

    fn pointed_clickable(&self) -> Option<(u64, u64)> {
        let world = self.world.borrow();
        if world
            .instances()
            .builtin_ids(asterune_game_core::instance::object::ComponentKind::Clickable)
            .is_empty()
        {
            return None;
        }
        if !self.controls.cursor_locked {
            self.gui.mouse_position()?;
        }
        let point = self.cursor_point()?;
        let (near, direction) = self.pointer_ray(point)?;
        let (part, clickable) = world.click_along(self.local_player_id, near, direction)?;
        let clickable = clickable?;
        (!self.gui.takes_input_at(&gui_frame!(self), point)).then_some((part, clickable))
    }

    pub(super) fn update_click_hover(&mut self, dt: f32) {
        if self.world_held() {
            return;
        }
        let pointed = self.pointed_clickable();
        if self.is_networked() && self.session.connected {
            self.net_sync.hover_wait -= dt;
            let part = pointed.map(|(part, _)| part);
            if part != self.net_sync.hover_sent
                && self.net_sync.hover_wait <= 0.0
                && let Some(network) = &self.network
            {
                network.send(ClientMessage::HoverPart { part_id: part });
                self.net_sync.hover_sent = part;
                self.net_sync.hover_wait = crate::app::SEND_INTERVAL;
            }
        }
        let clickable = pointed.map(|(_, clickable)| clickable);
        match &self.script {
            Some(script) => script.set_click_hover(self.local_player_id, clickable),
            None if !self.is_networked() => {
                self.world
                    .borrow_mut()
                    .set_click_hover(self.local_player_id, clickable);
            }
            None => {}
        }
    }

    pub(crate) fn fire_click_detector_at_cursor(&mut self) {
        self.fire_click_detector_at(None);
    }

    pub(crate) fn fire_click_detector_at(&mut self, point: Option<(f32, f32)>) {
        let centre = || {
            let viewport = self.gfx.gui_viewport();
            (viewport.0 as f32 * 0.5, viewport.1 as f32 * 0.5)
        };
        let point = point.or_else(|| self.cursor_point()).unwrap_or_else(centre);
        let Some((near, direction)) = self.pointer_ray(point) else {
            return;
        };
        let Some((clicked_part, clickable)) =
            self.world
                .borrow()
                .click_along(self.local_player_id, near, direction)
        else {
            return;
        };
        if self.is_networked()
            && let Some(network) = &self.network
        {
            network.send(ClientMessage::ClickPart {
                part_id: clicked_part,
            });
        }
        let Some(clickable) = clickable else {
            return;
        };
        match &self.script {
            Some(script) => {
                if let Err(error) = script.fire_clicked(clickable, self.local_player_id) {
                    tracing::warn!("Failed to fire Clickable.Clicked: {error:#}");
                }
            }
            None if !self.is_networked() => self
                .world
                .borrow_mut()
                .record_click(clickable, self.local_player_id),
            None => {}
        }
    }
}

impl EngineState {
    pub(super) fn play_scripted_input(&mut self) {
        while self
            .automation
            .scripted_input
            .get(self.automation.scripted_input_next)
            .is_some_and(|input| input.frame <= self.clock.frame_index)
        {
            let input = self.automation.scripted_input[self.automation.scripted_input_next].clone();
            self.automation.scripted_input_next += 1;
            match input.action {
                ScriptedAction::Move(x, y) => self.note_pointer_at((x, y)),
                ScriptedAction::Click(x, y) => {
                    self.note_pointer_at((x, y));
                    self.flush_pending_pointer();
                    let sunk = self.process_gui_pointer(GuiPointerEvent::Button1Pressed);
                    self.dispatch_pointer_input(0, 0, 0.0, sunk);
                    if !sunk {
                        self.fire_click_detector_at_cursor();
                    }
                    let released = self.process_gui_pointer(GuiPointerEvent::Button1Released);
                    self.dispatch_pointer_input(0, 2, 0.0, released);
                }
                ScriptedAction::Key(code, pressed) => {
                    if self.process_gui_keyboard(PhysicalKey::Code(code), None, pressed) {
                        continue;
                    }
                    if self
                        .xr
                        .sim
                        .as_mut()
                        .is_some_and(|sim| sim.key(code, pressed))
                    {
                        continue;
                    }
                    if let Some(key_code) = script_key_code(code) {
                        self.gameplay().dispatch_input(
                            InputEvent {
                                input_type: 8,
                                state: if pressed { 0 } else { 2 },
                                key_code,
                                position: Vec3::ZERO,
                                delta: Vec3::ZERO,
                            },
                            false,
                        );
                    }
                }
                ScriptedAction::LeftButton(pressed) => {
                    if let Some(sim) = self.xr.sim.as_mut() {
                        sim.mouse(false, pressed);
                    }
                    self.flush_pending_pointer();
                    let sunk = self.process_gui_pointer(if pressed {
                        GuiPointerEvent::Button1Pressed
                    } else {
                        GuiPointerEvent::Button1Released
                    });
                    self.dispatch_pointer_input(0, if pressed { 0 } else { 2 }, 0.0, sunk);
                    if pressed && !sunk {
                        self.fire_click_detector_at_cursor();
                    }
                }
                ScriptedAction::RightButton(pressed) => {
                    if let Some(sim) = self.xr.sim.as_mut() {
                        sim.mouse(true, pressed);
                    }
                    self.flush_pending_pointer();
                    let sunk = self.process_gui_pointer(if pressed {
                        GuiPointerEvent::Button2Pressed
                    } else {
                        GuiPointerEvent::Button2Released
                    });
                    self.dispatch_pointer_input(1, if pressed { 0 } else { 2 }, 0.0, sunk);
                }
                ScriptedAction::Look(dx, dy) => self.note_pointer_travel((dx, dy)),
                ScriptedAction::Scroll(lines) => {
                    self.flush_pending_pointer();
                    let sunk = self.process_gui_scroll(WheelDelta::lines(0.0, lines));
                    self.dispatch_pointer_input(3, 1, lines, sunk);
                }
            }
        }
    }
}

pub(crate) fn gui_scale_for(window: &winit::window::Window, ui_scale: f32) -> f32 {
    crate::app::window_chrome::interface_scale(window) * ui_scale.max(0.1)
}

#[cfg(test)]
mod pointer_motion_tests {
    use super::PointerMotion;

    #[test]
    fn pointer_moves_coalesce_per_frame() {
        let mut pointer = PointerMotion::default();
        pointer.moved_to((100.0, 100.0), false);
        assert_eq!(pointer.take(), Some(((100.0, 100.0), (0.0, 0.0))));

        pointer.moved_to((110.0, 105.0), false);
        pointer.moved_to((120.0, 95.0), false);
        pointer.moved_to((130.0, 100.0), false);
        assert_eq!(pointer.take(), Some(((130.0, 100.0), (30.0, 0.0))));

        assert_eq!(pointer.take(), None);
    }

    #[test]
    fn locked_cursor_uses_device_motion() {
        let mut pointer = PointerMotion::default();
        let centre = (640.0, 360.0);
        pointer.travelled(centre, (12.0, -4.0));
        pointer.moved_to((300.0, 500.0), true);
        assert_eq!(
            pointer.take(),
            Some((centre, (12.0, -4.0))),
            "the confined pointer's own position is not where the game is aiming"
        );

        pointer.moved_to((300.0, 500.0), false);
        assert_eq!(pointer.take(), Some(((300.0, 500.0), (0.0, 0.0))));
        pointer.moved_to((305.0, 500.0), false);
        assert_eq!(pointer.take(), Some(((305.0, 500.0), (5.0, 0.0))));
    }

    #[test]
    fn pointer_discontinuity_zero_delta() {
        let mut pointer = PointerMotion::default();
        pointer.moved_to((10.0, 10.0), false);
        let _ = pointer.take();

        pointer.forget();
        pointer.moved_to((1900.0, 1000.0), false);
        assert_eq!(
            pointer.take(),
            Some(((1900.0, 1000.0), (0.0, 0.0))),
            "re-entering the window is not a drag across the whole of it"
        );

        pointer.moved_to((1890.0, 1000.0), false);
        assert_eq!(pointer.take(), Some(((1890.0, 1000.0), (-10.0, 0.0))));
    }
}
