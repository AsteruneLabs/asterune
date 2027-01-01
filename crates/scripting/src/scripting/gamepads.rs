use glam::Vec2;

use crate::enums;
use crate::input::GamepadVibration;
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::input;
use crate::scripting::signals::Hub;

impl ScriptHost {
    pub fn gamepad_connected(&self, gamepad: u8, name: &str) {
        {
            let mut world = self.ctx.world.borrow_mut();
            if !world.input_mut().gamepad_connected(gamepad, name) {
                return;
            }
            world
                .input_mut()
                .record(crate::input::InputRecord::GamepadConnected { gamepad });
        }
        let hub = self.ctx.touch.borrow().gamepad_connected.clone();
        self.fire_gamepad_signal(&hub, gamepad);
    }

    pub fn gamepad_disconnected(&self, gamepad: u8) {
        let Some(events) = self
            .ctx
            .world
            .borrow_mut()
            .input_mut()
            .gamepad_disconnected(gamepad)
        else {
            return;
        };
        for event in events {
            self.dispatch_input(event);
        }
        self.ctx
            .world
            .borrow_mut()
            .input_mut()
            .record(crate::input::InputRecord::GamepadDisconnected { gamepad });
        let hub = self.ctx.touch.borrow().gamepad_disconnected.clone();
        self.fire_gamepad_signal(&hub, gamepad);
    }

    pub fn gamepad_button(&self, gamepad: u8, key_code: u32, pressed: bool, value: f32) -> bool {
        let event = self
            .ctx
            .world
            .borrow_mut()
            .input_mut()
            .gamepad_button(gamepad, key_code, pressed, value);
        event.is_some_and(|event| self.dispatch_input(event))
    }

    pub fn gamepad_axis(&self, gamepad: u8, key_code: u32, value: Vec2) -> bool {
        let event = self
            .ctx
            .world
            .borrow_mut()
            .input_mut()
            .gamepad_axis(gamepad, key_code, value);
        event.is_some_and(|event| self.dispatch_input(event))
    }

    pub fn take_gamepad_vibrations(&self) -> Vec<GamepadVibration> {
        self.ctx.world.borrow_mut().input_mut().take_vibrations()
    }

    fn fire_gamepad_signal(&self, hub: &Hub, gamepad: u8) {
        let item = input::enum_item_by_value(
            "UserInputType",
            enums::USER_INPUT_TYPES,
            crate::input::gamepad_input_type(gamepad),
            "None",
        );
        if let Ok(item) = mlua::IntoLua::into_lua(item, &self.lua) {
            self.ctx.fire_from(&self.lua, hub, &[item]);
        }
    }
}
