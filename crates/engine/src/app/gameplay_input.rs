use crate::ScriptHost;
use asterune_game_core::WorldRef;
use asterune_game_core::input::GamepadVibration;
use asterune_game_core::{InputEvent, TouchEvent};
use glam::Vec2;

#[derive(Clone, Copy)]
pub(crate) enum Gameplay<'a> {
    Scripts(&'a ScriptHost),
    World(&'a WorldRef),
}

impl<'a> Gameplay<'a> {
    pub(crate) fn of(script: Option<&'a ScriptHost>, world: &'a WorldRef) -> Self {
        match script {
            Some(script) => Self::Scripts(script),
            None => Self::World(world),
        }
    }

    pub(crate) fn dispatch_input(self, event: InputEvent, processed: bool) -> bool {
        match self {
            Self::Scripts(script) => script.dispatch_input_processed(event, processed),
            Self::World(world) => {
                world.borrow_mut().dispatch_input(event, processed);
                false
            }
        }
    }

    pub(crate) fn dispatch_touch(self, touch: TouchEvent, processed: bool) -> bool {
        match self {
            Self::Scripts(script) => script.dispatch_touch(touch, processed),
            Self::World(world) => {
                world.borrow_mut().dispatch_touch(touch, processed);
                false
            }
        }
    }

    pub(crate) fn release_all_inputs(self) {
        match self {
            Self::Scripts(script) => script.release_all_inputs(),
            Self::World(world) => world.borrow_mut().release_all_inputs(),
        }
    }

    pub(crate) fn gamepad_connected(self, gamepad: u8, name: &str) {
        match self {
            Self::Scripts(script) => script.gamepad_connected(gamepad, name),
            Self::World(world) => world.borrow_mut().gamepad_connected(gamepad, name),
        }
    }

    pub(crate) fn gamepad_disconnected(self, gamepad: u8) {
        match self {
            Self::Scripts(script) => script.gamepad_disconnected(gamepad),
            Self::World(world) => world.borrow_mut().gamepad_disconnected(gamepad),
        }
    }

    pub(crate) fn gamepad_button(self, gamepad: u8, key_code: u32, pressed: bool, value: f32) {
        match self {
            Self::Scripts(script) => {
                script.gamepad_button(gamepad, key_code, pressed, value);
            }
            Self::World(world) => world
                .borrow_mut()
                .gamepad_button(gamepad, key_code, pressed, value),
        }
    }

    pub(crate) fn gamepad_axis(self, gamepad: u8, key_code: u32, value: Vec2) {
        match self {
            Self::Scripts(script) => {
                script.gamepad_axis(gamepad, key_code, value);
            }
            Self::World(world) => world.borrow_mut().gamepad_axis(gamepad, key_code, value),
        }
    }

    #[cfg(feature = "xr")]
    pub(crate) fn set_vr_device(self, device: Option<&str>) {
        match self {
            Self::Scripts(script) => script.set_vr_device(device),
            Self::World(world) => {
                let input = world.borrow_mut().set_vr_device(device);
                self.dispatch_vr_input(input);
            }
        }
    }

    #[cfg(feature = "xr")]
    pub(crate) fn set_vr_frame(self, frame: asterune_game_core::VrFrameInput) {
        match self {
            Self::Scripts(script) => script.set_vr_frame(frame),
            Self::World(world) => {
                let input = world.borrow_mut().set_vr_frame(frame);
                self.dispatch_vr_input(input);
            }
        }
    }

    #[cfg(feature = "xr")]
    fn dispatch_vr_input(self, input: Vec<(InputEvent, bool)>) {
        for (event, processed) in input {
            self.dispatch_input(event, processed);
        }
    }

    pub(crate) fn take_gamepad_vibrations(self) -> Vec<GamepadVibration> {
        self.world_ref().borrow_mut().input_mut().take_vibrations()
    }

    fn world_ref(self) -> &'a WorldRef {
        match self {
            Self::Scripts(script) => script.world_ref(),
            Self::World(world) => world,
        }
    }
}

impl crate::app::state::EngineState {
    pub(crate) fn gameplay(&self) -> Gameplay<'_> {
        Gameplay::of(self.script.as_ref(), &self.world)
    }
}
