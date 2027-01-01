#[cfg(not(target_os = "android"))]
use std::collections::HashMap;

use crate::app::gameplay_input::Gameplay;
#[cfg(not(target_os = "android"))]
use asterune_game_core::input::{
    BUTTON_L2, BUTTON_R2, GamepadVibration, MAX_GAMEPADS, THUMBSTICK1, THUMBSTICK2,
};
use glam::Vec2;

#[cfg(not(target_os = "android"))]
pub(crate) struct Gamepads {
    gilrs: Option<gilrs::Gilrs>,
    slots: HashMap<gilrs::GamepadId, u8>,
    rumble: HashMap<u8, gilrs::ff::Effect>,
}

#[cfg(not(target_os = "android"))]
impl Gamepads {
    pub(crate) fn new() -> Self {
        // Tests run many engines at once and must not read the desk's pads.
        let gilrs = if cfg!(test) { None } else { Self::open() };
        Self {
            gilrs,
            slots: HashMap::new(),
            rumble: HashMap::new(),
        }
    }

    fn open() -> Option<gilrs::Gilrs> {
        match gilrs::Gilrs::new() {
            Ok(gilrs) => Some(gilrs),
            Err(gilrs::Error::NotImplemented(gilrs)) => Some(gilrs),
            Err(error) => {
                tracing::warn!("Gamepads unavailable: {error}");
                None
            }
        }
    }

    fn slot_for(&mut self, id: gilrs::GamepadId) -> Option<u8> {
        if let Some(slot) = self.slots.get(&id) {
            return Some(*slot);
        }
        let slot =
            (0..MAX_GAMEPADS).find(|slot| !self.slots.values().any(|taken| taken == slot))?;
        self.slots.insert(id, slot);
        Some(slot)
    }

    pub(crate) fn poll(&mut self, host: Gameplay<'_>) {
        let Some(mut gilrs) = self.gilrs.take() else {
            return;
        };
        let present: Vec<(gilrs::GamepadId, String)> = gilrs
            .gamepads()
            .filter(|(_, pad)| pad.is_connected())
            .map(|(id, pad)| (id, pad.name().to_owned()))
            .collect();
        for (id, name) in present {
            if !self.slots.contains_key(&id)
                && let Some(slot) = self.slot_for(id)
            {
                host.gamepad_connected(slot, &name);
            }
        }
        while let Some(gilrs::Event { id, event, .. }) = gilrs.next_event() {
            match event {
                gilrs::EventType::Connected => {
                    if let Some(slot) = self.slot_for(id) {
                        host.gamepad_connected(slot, gilrs.gamepad(id).name());
                    }
                }
                gilrs::EventType::Disconnected => {
                    if let Some(slot) = self.slots.remove(&id) {
                        self.rumble.remove(&slot);
                        host.gamepad_disconnected(slot);
                    }
                }
                gilrs::EventType::ButtonPressed(button, _)
                | gilrs::EventType::ButtonReleased(button, _) => {
                    let pressed = matches!(event, gilrs::EventType::ButtonPressed(..));
                    if let (Some(slot), Some(key)) =
                        (self.slots.get(&id).copied(), key_code(button))
                    {
                        host.gamepad_button(slot, key, pressed, if pressed { 1.0 } else { 0.0 });
                    }
                }
                gilrs::EventType::ButtonChanged(button, value, _) => {
                    let axis = match button {
                        gilrs::Button::LeftTrigger2 => BUTTON_L2,
                        gilrs::Button::RightTrigger2 => BUTTON_R2,
                        _ => continue,
                    };
                    if let Some(slot) = self.slots.get(&id).copied() {
                        host.gamepad_axis(slot, axis, Vec2::new(value, 0.0));
                    }
                }
                _ => {}
            }
        }
        for (id, slot) in &self.slots {
            let pad = gilrs.gamepad(*id);
            let stick = |x, y| Vec2::new(pad.value(x), pad.value(y));
            host.gamepad_axis(
                *slot,
                THUMBSTICK1,
                stick(gilrs::Axis::LeftStickX, gilrs::Axis::LeftStickY),
            );
            host.gamepad_axis(
                *slot,
                THUMBSTICK2,
                stick(gilrs::Axis::RightStickX, gilrs::Axis::RightStickY),
            );
        }
        for vibration in host.take_gamepad_vibrations() {
            self.rumble(&mut gilrs, vibration);
        }
        self.gilrs = Some(gilrs);
    }

    fn rumble(&mut self, gilrs: &mut gilrs::Gilrs, vibration: GamepadVibration) {
        use gilrs::ff::{BaseEffect, BaseEffectType, EffectBuilder, Replay, Ticks};
        self.rumble.remove(&vibration.gamepad);
        if vibration.duration <= 0.0 || (vibration.strong <= 0.0 && vibration.weak <= 0.0) {
            return;
        }
        let Some(id) = self
            .slots
            .iter()
            .find(|(_, slot)| **slot == vibration.gamepad)
            .map(|(id, _)| *id)
            .filter(|id| gilrs.gamepad(*id).is_ff_supported())
        else {
            return;
        };
        let play_for = Ticks::from_ms((vibration.duration * 1000.0) as u32);
        let magnitude = |value: f32| (value.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
        let scheduling = Replay {
            play_for,
            ..Default::default()
        };
        let effect = EffectBuilder::new()
            .add_effect(BaseEffect {
                kind: BaseEffectType::Strong {
                    magnitude: magnitude(vibration.strong),
                },
                scheduling,
                envelope: Default::default(),
            })
            .add_effect(BaseEffect {
                kind: BaseEffectType::Weak {
                    magnitude: magnitude(vibration.weak),
                },
                scheduling,
                envelope: Default::default(),
            })
            .gamepads(&[id])
            .finish(gilrs);
        match effect {
            Ok(effect) => {
                if effect.play().is_ok() {
                    self.rumble.insert(vibration.gamepad, effect);
                }
            }
            Err(error) => tracing::debug!("Gamepad rumble failed: {error}"),
        }
    }
}

#[cfg(not(target_os = "android"))]
fn key_code(button: gilrs::Button) -> Option<u32> {
    use gilrs::Button;
    Some(match button {
        Button::West => 1000,
        Button::North => 1001,
        Button::South => 1002,
        Button::East => 1003,
        Button::RightTrigger => 1004,
        Button::LeftTrigger => 1005,
        Button::RightTrigger2 => 1006,
        Button::LeftTrigger2 => 1007,
        Button::RightThumb => 1008,
        Button::LeftThumb => 1009,
        Button::Start => 1010,
        Button::Select => 1011,
        Button::DPadLeft => 1012,
        Button::DPadRight => 1013,
        Button::DPadUp => 1014,
        Button::DPadDown => 1015,
        _ => return None,
    })
}

#[cfg(target_os = "android")]
pub(crate) struct Gamepads;

#[cfg(target_os = "android")]
impl Gamepads {
    pub(crate) fn new() -> Self {
        Self
    }

    pub(crate) fn poll(&mut self, host: Gameplay<'_>) {
        host.take_gamepad_vibrations();
    }
}
