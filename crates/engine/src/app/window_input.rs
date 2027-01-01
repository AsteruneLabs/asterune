use asterune_game_core::InputEvent;
use glam::Vec3;
use winit::event::MouseButton;
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use crate::app::EMULATED_FINGER;
use crate::app::keys::script_key_code;
use crate::app::state::EngineState;
use crate::app::state::touch::{TouchPhase, emulating_touch};
use crate::gui_host::{TextModifiers, WheelDelta};
use crate::render::gui_input::GuiPointerEvent;

impl EngineState {
    pub(crate) fn on_modifiers(&mut self, modifiers: ModifiersState) {
        self.controls.modifiers = modifiers;
        self.gui
            .set_modifiers(TextModifiers::of(self.controls.modifiers));
    }

    pub(crate) fn on_focus(&mut self, focused: bool) {
        if focused {
            self.set_window_focused(true);
            self.theme_watch.recheck();
            return;
        }
        if let Some(sim) = self.xr.sim.as_mut() {
            sim.release();
        }
        self.set_window_focused(false);
        self.controls.modifiers = ModifiersState::empty();
        self.gui.set_modifiers(TextModifiers::default());
        self.forget_held_gui_keys();
        if self.world_held() {
            self.input_held_back();
        } else {
            self.cancel_touches();
            self.gameplay().release_all_inputs();
            self.process_gui_pointer(GuiPointerEvent::Cancel);
        }
        self.unlock_cursor();
        self.controls.held_turning = false;
        self.controls.held_locked = false;
        self.forget_pointer_position();
    }

    pub(crate) fn on_cursor_moved(&mut self, x: f32, y: f32) {
        if emulating_touch() {
            let at = (x, y);
            self.controls.emulated_finger_at = at;
            if self.controls.emulated_finger_down && !self.world_held() {
                self.process_touch(EMULATED_FINGER, TouchPhase::Moved, at);
            }
            return;
        }
        self.note_window_pointer_at((x, y));
    }

    pub(crate) fn on_cursor_left(&mut self) {
        if !self.world_held() {
            self.process_gui_pointer(GuiPointerEvent::LeftViewport);
        }
        self.forget_pointer_position();
    }

    pub(crate) fn on_mouse_button(&mut self, button: MouseButton, pressed: bool) {
        if self.world_held() {
            self.input_held_back();
            if button == MouseButton::Right && !emulating_touch() {
                self.turn_held_camera(pressed);
            }
            return;
        }
        if self.controls.held_turning {
            self.turn_held_camera(false);
        }
        match button {
            MouseButton::Left if emulating_touch() => {
                if pressed != self.controls.emulated_finger_down {
                    self.controls.emulated_finger_down = pressed;
                    let phase = if pressed {
                        TouchPhase::Started
                    } else {
                        TouchPhase::Ended
                    };
                    let at = self.controls.emulated_finger_at;
                    self.process_touch(EMULATED_FINGER, phase, at);
                }
            }
            MouseButton::Left => {
                if let Some(sim) = self.xr.sim.as_mut() {
                    sim.mouse(false, pressed);
                }
                self.flush_pending_pointer();
                let event = if pressed {
                    GuiPointerEvent::Button1Pressed
                } else {
                    GuiPointerEvent::Button1Released
                };
                let gui_sunk = self.process_gui_pointer(event);
                self.dispatch_pointer_input(0, if pressed { 0 } else { 2 }, 0.0, gui_sunk);
                if pressed && !gui_sunk {
                    self.fire_click_detector_at_cursor();
                }
            }
            MouseButton::Right => {
                if let Some(sim) = self.xr.sim.as_mut() {
                    sim.mouse(true, pressed);
                }
                self.flush_pending_pointer();
                let gui_sunk = self.process_gui_pointer(if pressed {
                    GuiPointerEvent::Button2Pressed
                } else {
                    GuiPointerEvent::Button2Released
                });
                self.dispatch_pointer_input(1, if pressed { 0 } else { 2 }, 0.0, gui_sunk);
            }
            _ => {}
        }
    }

    fn turn_held_camera(&mut self, pressed: bool) {
        if pressed == self.controls.held_turning {
            return;
        }
        self.controls.held_turning = pressed;
        if pressed {
            self.controls.held_locked = !self.controls.cursor_locked;
            if self.controls.held_locked {
                self.lock_cursor();
            }
        } else if std::mem::take(&mut self.controls.held_locked) {
            self.unlock_cursor();
        }
    }

    pub(crate) fn on_key(
        &mut self,
        key: PhysicalKey,
        text: Option<&str>,
        pressed: bool,
        repeat: bool,
    ) {
        if pressed && key == PhysicalKey::Code(KeyCode::F7) {
            if !repeat {
                self.core_ui
                    .toggle_debug(self.world.borrow_mut().instances_mut());
            }
            return;
        }
        if self.world_held() {
            self.input_held_back();
            return;
        }
        if self.process_gui_keyboard(key, text, pressed) {
            return;
        }
        if let (PhysicalKey::Code(code), Some(sim)) = (key, self.xr.sim.as_mut())
            && sim.key(code, pressed)
        {
            return;
        }
        if let Some(event) = key_input(key, pressed, repeat) {
            self.gameplay().dispatch_input(event, false);
        }
    }

    pub(crate) fn on_wheel(&mut self, wheel: WheelDelta) {
        let scroll = wheel.lines;
        if self.world_held() {
            self.world.borrow_mut().zoom_held_camera(scroll);
            return;
        }
        self.flush_pending_pointer();
        let gui_sunk = self.process_gui_scroll(wheel);
        self.dispatch_pointer_input(3, 1, scroll, gui_sunk);
        if !gui_sunk {
            self.process_gui_pointer(GuiPointerEvent::Refresh);
        }
    }

    pub(crate) fn on_mouse_motion(&mut self, dx: f32, dy: f32) {
        if self.controls.held_turning {
            if self.world_held() {
                self.world.borrow_mut().turn_held_camera(dx, dy);
            }
            return;
        }
        if self.controls.cursor_locked {
            self.note_pointer_travel((dx, dy));
        }
    }
}

fn key_input(key: PhysicalKey, pressed: bool, repeat: bool) -> Option<InputEvent> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    if pressed && repeat {
        return None;
    }
    Some(InputEvent {
        input_type: 8,
        state: if pressed { 0 } else { 2 },
        key_code: script_key_code(code)?,
        position: Vec3::ZERO,
        delta: Vec3::ZERO,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_key_emits_single_press() {
        let key = PhysicalKey::Code(KeyCode::KeyE);
        let heard: Vec<u32> = [(true, false), (true, true), (true, true), (false, false)]
            .into_iter()
            .filter_map(|(pressed, repeat)| key_input(key, pressed, repeat))
            .map(|event| event.state)
            .collect();
        assert_eq!(heard, [0, 2], "it begins, then it ends");
    }
}
