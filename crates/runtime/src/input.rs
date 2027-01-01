pub use asterune_core_types::input::*;

use glam::Vec2;

use crate::world::World;

impl World {
    pub fn input(&self) -> &InputState {
        &self.input
    }

    pub fn input_mut(&mut self) -> &mut InputState {
        &mut self.input
    }

    pub fn dispatch_input(&mut self, event: InputEvent, processed: bool) {
        if let Some(preferred) = self.input.note(event) {
            self.input
                .record(InputRecord::PreferredInputChanged { preferred });
        }
        self.note_mouse_input(event);
        let processed = processed || self.input_bindings().consumes(&event);
        self.input.record(InputRecord::Input { event, processed });
        self.note_device_join(&event);
        let player = self.local_player_id().unwrap_or_default();
        let now = self.clock();
        self.prompt_key(event, player, now);
    }

    pub fn dispatch_touch(&mut self, touch: TouchEvent, processed: bool) {
        if let Some(preferred) = self.input.note_touch() {
            self.input
                .record(InputRecord::PreferredInputChanged { preferred });
        }
        self.input.record(InputRecord::Touch { touch, processed });
    }

    pub fn dispatch_touch_tap(&mut self, position: Vec2, processed: bool) {
        self.input.record(InputRecord::TouchTap {
            position,
            processed,
        });
    }

    pub fn dispatch_gesture(&mut self, drag: Vec2, pinch: f32) {
        self.input.record(InputRecord::Gesture { drag, pinch });
    }

    pub fn release_all_inputs(&mut self) {
        for event in self.input.releases() {
            self.dispatch_input(event, false);
        }
        self.clear_control_intent();
    }

    pub fn gamepad_connected(&mut self, gamepad: u8, name: &str) {
        if self.input.gamepad_connected(gamepad, name) {
            self.input.record(InputRecord::GamepadConnected { gamepad });
        }
    }

    pub fn gamepad_disconnected(&mut self, gamepad: u8) {
        if let Some(events) = self.input.gamepad_disconnected(gamepad) {
            for event in events {
                self.dispatch_input(event, false);
            }
            self.input
                .record(InputRecord::GamepadDisconnected { gamepad });
        }
    }

    pub fn gamepad_button(&mut self, gamepad: u8, key_code: u32, pressed: bool, value: f32) {
        if let Some(event) = self.input.gamepad_button(gamepad, key_code, pressed, value) {
            self.dispatch_input(event, false);
        }
    }

    pub fn gamepad_axis(&mut self, gamepad: u8, key_code: u32, value: Vec2) {
        if let Some(event) = self.input.gamepad_axis(gamepad, key_code, value) {
            self.dispatch_input(event, false);
        }
    }
}
