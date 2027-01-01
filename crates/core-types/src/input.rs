use std::collections::{BTreeMap, BTreeSet, HashMap};

use glam::{Vec2, Vec3};

use crate::enums;
use crate::event_log::EventLog;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputEvent {
    pub input_type: u32,
    pub state: u32,
    pub key_code: u32,
    pub position: Vec3,
    pub delta: Vec3,
}

impl InputEvent {
    pub fn is_secondary_press(&self) -> bool {
        self.input_type == 1 && self.state == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TouchEvent {
    pub id: u64,
    pub state: u32,
    pub position: Vec2,
    pub delta: Vec2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputDevices {
    pub touch: bool,
    pub keyboard: bool,
    pub mouse: bool,
    pub ten_foot: bool,
}

impl Default for InputDevices {
    fn default() -> Self {
        Self {
            touch: false,
            keyboard: true,
            mouse: true,
            ten_foot: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GamepadVibration {
    pub gamepad: u8,
    pub strong: f32,
    pub weak: f32,
    pub duration: f32,
}

pub const MAX_GAMEPADS: u8 = 8;
pub const THUMBSTICK1: u32 = 1016;
pub const THUMBSTICK2: u32 = 1017;
pub const BUTTON_R2: u32 = 1006;
pub const BUTTON_L2: u32 = 1007;
const DEFAULT_DEAD_ZONE: f32 = 0.15;

pub const KEYBOARD: u32 = 8;

pub fn apply_dead_zone(stick: Vec2, dead_zone: f32) -> Vec2 {
    let length = stick.length();
    if length <= dead_zone || length <= 0.0 {
        return Vec2::ZERO;
    }
    let scaled = ((length - dead_zone) / (1.0 - dead_zone).max(1e-3)).min(1.0);
    stick / length * scaled
}

pub fn gamepad_input_type(gamepad: u8) -> u32 {
    enums::USER_INPUT_TYPE_GAMEPAD1 + u32::from(gamepad.min(MAX_GAMEPADS - 1))
}

pub fn is_gamepad(input_type: u32) -> bool {
    (12..=19).contains(&input_type)
}

pub fn gamepad_index(input_type: u32) -> u8 {
    input_type.saturating_sub(enums::USER_INPUT_TYPE_GAMEPAD1) as u8
}

fn preferred_for(input_type: u32) -> Option<u32> {
    match input_type {
        0..=4 | KEYBOARD => Some(enums::PREFERRED_INPUT_KEYBOARD_AND_MOUSE),
        7 => Some(enums::PREFERRED_INPUT_TOUCH),
        12..=19 => Some(enums::PREFERRED_INPUT_GAMEPAD),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InputRecord {
    Input { event: InputEvent, processed: bool },
    Touch { touch: TouchEvent, processed: bool },
    GamepadDisconnected { gamepad: u8 },
    GamepadConnected { gamepad: u8 },
    DeviceJoined { gamepad: u8 },
    PreferredInputChanged { preferred: u32 },
    TouchTap { position: Vec2, processed: bool },
    MouseMoved { x: f32, y: f32 },
    Gesture { drag: Vec2, pinch: f32 },
}

#[derive(Debug)]
pub struct Gamepads {
    connected: BTreeMap<u8, String>,
    axes: HashMap<(u8, u32), Vec3>,
    dead_zone: f32,
    map: HashMap<u32, u32>,
    held: HashMap<u8, HashMap<u32, u32>>,
    vibrations: Vec<GamepadVibration>,
}

impl Default for Gamepads {
    fn default() -> Self {
        Self {
            connected: BTreeMap::new(),
            axes: HashMap::new(),
            dead_zone: DEFAULT_DEAD_ZONE,
            map: HashMap::new(),
            held: HashMap::new(),
            vibrations: Vec::new(),
        }
    }
}

impl Gamepads {
    pub fn dead_zone(&self) -> f32 {
        self.dead_zone
    }

    pub fn set_dead_zone(&mut self, dead_zone: f32) {
        self.dead_zone = dead_zone.clamp(0.0, 0.9);
    }

    pub fn name(&self, gamepad: u8) -> Option<&str> {
        self.connected.get(&gamepad).map(String::as_str)
    }

    pub fn set_button_mapping(&mut self, from: u32, to: Option<u32>) {
        match to.filter(|to| *to != from) {
            Some(to) => {
                self.map.insert(from, to);
            }
            None => {
                self.map.remove(&from);
            }
        }
    }

    pub fn vibrate(&mut self, vibration: GamepadVibration) {
        if self.vibrations.len() < 64 {
            self.vibrations.push(vibration);
        }
    }

    pub fn axis(&self, gamepad: u8, key_code: u32) -> Vec3 {
        self.axes
            .get(&(gamepad, key_code))
            .copied()
            .unwrap_or(Vec3::ZERO)
    }

    pub fn is_down(&self, gamepad: u8, key_code: u32) -> bool {
        self.held
            .get(&gamepad)
            .is_some_and(|held| held.values().any(|code| *code == key_code))
    }

    pub fn mapped(&self, key_code: u32) -> u32 {
        self.map.get(&key_code).copied().unwrap_or(key_code)
    }

    pub fn is_connected(&self, gamepad: u8) -> bool {
        self.connected.contains_key(&gamepad)
    }

    pub fn connected(&self) -> impl Iterator<Item = (u8, &str)> {
        self.connected
            .iter()
            .map(|(pad, name)| (*pad, name.as_str()))
    }
}

#[derive(Debug)]
pub struct InputState {
    devices: InputDevices,
    preferred: u32,
    last_input_type: u32,
    keyboard_area: Option<(Vec2, Vec2)>,
    keys_down: Vec<u32>,
    buttons_down: Vec<u32>,
    gamepads: Gamepads,
    vr_enabled: bool,
    records: EventLog<InputRecord>,
    mouse: MouseSettings,
    actions: ActionStates,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            devices: InputDevices::default(),
            preferred: enums::PREFERRED_INPUT_KEYBOARD_AND_MOUSE,
            last_input_type: 21,
            keyboard_area: None,
            keys_down: Vec::new(),
            buttons_down: Vec::new(),
            gamepads: Gamepads::default(),
            vr_enabled: false,
            records: EventLog::default(),
            mouse: MouseSettings {
                behavior: enums::MOUSE_BEHAVIOR_DEFAULT,
                icon_enabled: true,
            },
            actions: ActionStates::default(),
        }
    }
}

impl InputState {
    pub fn mouse(&self) -> MouseSettings {
        self.mouse
    }

    pub fn mouse_mut(&mut self) -> &mut MouseSettings {
        &mut self.mouse
    }

    pub fn devices(&self) -> InputDevices {
        self.devices
    }

    pub fn set_devices(&mut self, devices: InputDevices) {
        self.devices = devices;
        self.preferred = if devices.touch {
            enums::PREFERRED_INPUT_TOUCH
        } else {
            enums::PREFERRED_INPUT_KEYBOARD_AND_MOUSE
        };
    }

    pub fn preferred(&self) -> u32 {
        self.preferred
    }

    pub fn prefers_touch(&self) -> bool {
        self.preferred == enums::PREFERRED_INPUT_TOUCH
    }

    pub fn last_input_type(&self) -> u32 {
        self.last_input_type
    }

    pub fn keyboard_area(&self) -> Option<(Vec2, Vec2)> {
        self.keyboard_area
    }

    pub fn set_keyboard_area(&mut self, area: Option<(Vec2, Vec2)>) -> Option<(Vec2, Vec2)> {
        std::mem::replace(&mut self.keyboard_area, area)
    }

    pub fn is_key_down(&self, key_code: u32) -> bool {
        self.keys_down.contains(&key_code)
    }

    pub fn keys_down(&self) -> &[u32] {
        &self.keys_down
    }

    pub fn buttons_down(&self) -> &[u32] {
        &self.buttons_down
    }

    pub fn gamepads(&self) -> &Gamepads {
        &self.gamepads
    }

    pub fn gamepads_mut(&mut self) -> &mut Gamepads {
        &mut self.gamepads
    }

    pub fn vr_enabled(&self) -> bool {
        self.vr_enabled
    }

    pub fn set_vr_enabled(&mut self, enabled: bool) {
        self.vr_enabled = enabled;
    }

    pub fn records(&self) -> &EventLog<InputRecord> {
        &self.records
    }

    pub fn note(&mut self, event: InputEvent) -> Option<u32> {
        if event.input_type != 21 {
            self.last_input_type = event.input_type;
        }
        if enums::USER_INPUT_TYPE_MOUSE_BUTTONS.contains(&event.input_type) {
            hold(&mut self.buttons_down, event.input_type, event.state);
        }
        if event.input_type == KEYBOARD || is_gamepad(event.input_type) {
            hold(&mut self.keys_down, event.key_code, event.state);
        }
        self.note_preferred(event.input_type)
    }

    pub fn note_touch(&mut self) -> Option<u32> {
        self.last_input_type = enums::USER_INPUT_TYPE_TOUCH;
        self.note_preferred(enums::USER_INPUT_TYPE_TOUCH)
    }

    fn note_preferred(&mut self, input_type: u32) -> Option<u32> {
        let mut preferred = preferred_for(input_type)?;
        if preferred == enums::PREFERRED_INPUT_GAMEPAD && self.vr_enabled {
            preferred = enums::PREFERRED_INPUT_VR;
        }
        (std::mem::replace(&mut self.preferred, preferred) != preferred).then_some(preferred)
    }

    pub fn record(&mut self, record: InputRecord) {
        self.records.push(record);
    }

    pub fn releases(&self) -> Vec<InputEvent> {
        let keys = self.keys_down.iter().map(|&key_code| InputEvent {
            input_type: if key_code >= 1000 {
                enums::USER_INPUT_TYPE_GAMEPAD1
            } else {
                KEYBOARD
            },
            state: 2,
            key_code,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
        let buttons = self.buttons_down.iter().map(|&input_type| InputEvent {
            input_type,
            state: 2,
            key_code: 0,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
        keys.chain(buttons).collect()
    }

    pub fn gamepad_connected(&mut self, gamepad: u8, name: &str) -> bool {
        gamepad < MAX_GAMEPADS
            && self
                .gamepads
                .connected
                .insert(gamepad, name.to_owned())
                .is_none()
    }

    pub fn gamepad_disconnected(&mut self, gamepad: u8) -> Option<Vec<InputEvent>> {
        let pads = &mut self.gamepads;
        pads.connected.remove(&gamepad)?;
        let input_type = gamepad_input_type(gamepad);
        let held: BTreeSet<u32> = pads
            .held
            .remove(&gamepad)
            .unwrap_or_default()
            .into_values()
            .collect();
        let mut axes: Vec<(u32, Vec3)> = pads
            .axes
            .iter()
            .filter(|((pad, _), position)| *pad == gamepad && **position != Vec3::ZERO)
            .map(|((_, code), position)| (*code, *position))
            .collect();
        axes.sort_by_key(|(code, _)| *code);
        pads.axes.retain(|(pad, _), _| *pad != gamepad);
        let releases = held.into_iter().map(|key_code| InputEvent {
            input_type,
            state: 2,
            key_code,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
        let centres = axes.into_iter().map(|(key_code, position)| InputEvent {
            input_type,
            state: 1,
            key_code,
            position: Vec3::ZERO,
            delta: -position,
        });
        Some(releases.chain(centres).collect())
    }

    pub fn gamepad_button(
        &mut self,
        gamepad: u8,
        key_code: u32,
        pressed: bool,
        value: f32,
    ) -> Option<InputEvent> {
        let pads = &mut self.gamepads;
        if !pads.connected.contains_key(&gamepad) {
            return None;
        }
        let mapped = pads.mapped(key_code);
        let held = pads.held.entry(gamepad).or_default();
        let key_code = if pressed {
            if held.contains_key(&key_code) {
                return None;
            }
            let already_down = held.values().any(|code| *code == mapped);
            held.insert(key_code, mapped);
            if already_down {
                return None;
            }
            mapped
        } else {
            let mapped = held.remove(&key_code)?;
            if held.values().any(|code| *code == mapped) {
                return None;
            }
            mapped
        };
        Some(InputEvent {
            input_type: gamepad_input_type(gamepad),
            state: if pressed { 0 } else { 2 },
            key_code,
            position: Vec3::new(0.0, 0.0, if pressed { value.clamp(0.0, 1.0) } else { 0.0 }),
            delta: Vec3::ZERO,
        })
    }

    pub fn gamepad_axis(&mut self, gamepad: u8, key_code: u32, value: Vec2) -> Option<InputEvent> {
        let pads = &mut self.gamepads;
        if !pads.connected.contains_key(&gamepad) {
            return None;
        }
        let position = match key_code {
            THUMBSTICK1 | THUMBSTICK2 => {
                let stick =
                    apply_dead_zone(value.clamp(Vec2::splat(-1.0), Vec2::ONE), pads.dead_zone);
                Vec3::new(stick.x, stick.y, 0.0)
            }
            BUTTON_L2 | BUTTON_R2 => Vec3::new(0.0, 0.0, value.x.clamp(0.0, 1.0)),
            _ => return None,
        };
        let key_code = pads.mapped(key_code);
        let before = pads.axis(gamepad, key_code);
        if before.distance_squared(position) < 1e-8 {
            return None;
        }
        pads.axes.insert((gamepad, key_code), position);
        Some(InputEvent {
            input_type: gamepad_input_type(gamepad),
            state: 1,
            key_code,
            position,
            delta: position - before,
        })
    }

    pub fn take_vibrations(&mut self) -> Vec<GamepadVibration> {
        std::mem::take(&mut self.gamepads.vibrations)
    }

    pub fn begin_frame(&mut self) {
        self.records.begin_frame();
        self.actions.begin_frame();
    }

    pub fn action(&self, name: impl AsRef<str>) -> Option<&ActionState> {
        self.actions.get(name.as_ref())
    }

    pub fn actions(&self) -> &ActionStates {
        &self.actions
    }

    pub fn actions_mut(&mut self) -> &mut ActionStates {
        &mut self.actions
    }
}

fn hold(held: &mut Vec<u32>, code: u32, state: u32) {
    match state {
        0 => {
            if !held.contains(&code) {
                held.push(code);
            }
        }
        2 => held.retain(|held| *held != code),
        _ => {}
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseSettings {
    pub behavior: u32,
    pub icon_enabled: bool,
}

impl MouseSettings {
    pub fn is_locked(&self) -> bool {
        self.behavior != crate::enums::MOUSE_BEHAVIOR_DEFAULT
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionValue {
    pub vector: Vec3,
    pub rotation: glam::Quat,
}

impl ActionValue {
    pub fn of(vector: Vec3) -> Self {
        Self {
            vector,
            rotation: glam::Quat::IDENTITY,
        }
    }

    pub fn button(self) -> bool {
        self.vector.x.abs() >= 0.5
    }

    pub fn axis1(self) -> f32 {
        self.vector.x
    }

    pub fn vector2(self) -> Vec2 {
        self.vector.truncate()
    }

    pub fn vector3(self) -> Vec3 {
        self.vector
    }

    pub fn pose(self) -> (Vec3, glam::Quat) {
        (self.vector, self.rotation)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ActionPhase {
    #[default]
    None,
    Ongoing,
    Triggered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ActionState {
    pub value: ActionValue,
    pub phase: ActionPhase,
    pub elapsed: f32,
    pub triggered_for: f32,
}

impl ActionState {
    pub fn held(&self) -> bool {
        self.phase != ActionPhase::None
    }

    pub fn triggered(&self) -> bool {
        self.phase == ActionPhase::Triggered
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ActionEventKind {
    Started,
    Ongoing,
    Triggered,
    Completed,
    Canceled,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionEvent {
    pub action: String,
    pub kind: ActionEventKind,
    pub value: ActionValue,
}

#[derive(Debug, Default)]
pub struct ActionStates {
    states: rustc_hash::FxHashMap<String, ActionState>,
    events: EventLog<ActionEvent>,
}

impl ActionStates {
    pub fn get(&self, action: &str) -> Option<&ActionState> {
        self.states.get(action)
    }

    pub fn set(&mut self, action: &str, state: ActionState) {
        match self.states.get_mut(action) {
            Some(slot) => *slot = state,
            None => {
                self.states.insert(action.to_owned(), state);
            }
        }
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.states.keys().map(String::as_str)
    }

    pub fn push_event(&mut self, event: ActionEvent) {
        self.events.push(event);
    }

    pub fn events(&self) -> &EventLog<ActionEvent> {
        &self.events
    }

    pub fn begin_frame(&mut self) {
        self.events.begin_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dead_zone_rescales_from_edge() {
        assert_eq!(apply_dead_zone(Vec2::new(0.1, 0.0), 0.15), Vec2::ZERO);
        let half = apply_dead_zone(Vec2::new(0.575, 0.0), 0.15);
        assert!((half.x - 0.5).abs() < 1e-4, "{half}");
        assert!((apply_dead_zone(Vec2::new(0.0, 1.0), 0.15).y - 1.0).abs() < 1e-6);
    }

    #[test]
    fn input_updates_held_keys_and_active_device() {
        let mut input = InputState::default();
        input.set_devices(InputDevices {
            touch: true,
            ..InputDevices::default()
        });
        assert!(input.prefers_touch());
        let key = |state| InputEvent {
            input_type: KEYBOARD,
            state,
            key_code: 119,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        };
        assert_eq!(
            input.note(key(0)),
            Some(enums::PREFERRED_INPUT_KEYBOARD_AND_MOUSE)
        );
        assert!(input.is_key_down(119));
        assert_eq!(input.note(key(2)), None);
        assert!(!input.is_key_down(119));
        assert_eq!(input.note_touch(), Some(enums::PREFERRED_INPUT_TOUCH));
    }
}
