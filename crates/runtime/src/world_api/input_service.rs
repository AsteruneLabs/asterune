use super::{WorldEdit, WorldError, WorldRead};
use crate::world::World;

super::engine_enum::engine_enum! {
    MouseBehavior = "MouseBehavior", crate::enums::MOUSE_BEHAVIORS {
        Default = 0,
        LockCenter = 1,
        LockCurrentPosition = 2,
    }
}

#[derive(Clone, Copy)]
pub struct InputRef<'w> {
    world: &'w World,
}

impl<'w> InputRef<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w World) -> Self {
        Self { world }
    }

    pub fn gamepad_dead_zone(&self) -> f32 {
        self.world.input().gamepads().dead_zone()
    }

    pub fn mouse_behavior(&self) -> MouseBehavior {
        use super::EngineEnum;
        MouseBehavior::from_value(self.world.input().mouse().behavior)
            .unwrap_or(MouseBehavior::Default)
    }

    pub fn mouse_icon_enabled(&self) -> bool {
        self.world.input().mouse().icon_enabled
    }
}

pub struct InputMut<'w> {
    world: &'w mut World,
}

impl<'w> InputMut<'w> {
    #[doc(hidden)]
    pub fn of(world: &'w mut World) -> Self {
        Self { world }
    }
}

#[asterune_macros::api(class = "Input", family = "input_service.view", read = InputRef)]
impl InputMut<'_> {
    /// How far a stick must move before it counts (0 to 0.9; not a number
    /// is refused).
    #[api(property = "GamepadDeadZone", get = gamepad_dead_zone)]
    pub fn set_gamepad_dead_zone(&mut self, dead_zone: f32) -> Result<(), WorldError> {
        if !dead_zone.is_finite() {
            return Err(WorldError::Invalid {
                property: "GamepadDeadZone",
                reason: "GamepadDeadZone must be finite".into(),
            });
        }
        self.world
            .input_mut()
            .gamepads_mut()
            .set_dead_zone(dead_zone);
        Ok(())
    }

    /// What the pointer does: free, or held for the camera to turn with it.
    #[api(property = "MouseBehavior", get = mouse_behavior, ty = "EnumItem")]
    pub fn set_mouse_behavior(&mut self, behavior: MouseBehavior) -> Result<(), WorldError> {
        use super::EngineEnum;
        self.world.input_mut().mouse_mut().behavior = behavior.value();
        Ok(())
    }

    /// Whether the pointer is drawn.
    #[api(property = "MouseIconEnabled", get = mouse_icon_enabled)]
    pub fn set_mouse_icon_enabled(&mut self, enabled: bool) -> Result<(), WorldError> {
        self.world.input_mut().mouse_mut().icon_enabled = enabled;
        Ok(())
    }
}

impl<'w> WorldRead<'w> {
    pub fn input_settings(&self) -> InputRef<'w> {
        InputRef::of(self.world)
    }
}

impl WorldEdit<'_> {
    pub fn input_settings_mut(&mut self) -> InputMut<'_> {
        InputMut::of(self.world)
    }
}

use super::EngineEnum;
use super::{InputType, KeyCode};
use crate::input::InputRecord;

super::engine_enum::engine_enum! {
    PreferredInput = "PreferredInput", crate::enums::PREFERRED_INPUTS {
        KeyboardAndMouse = 0,
        Gamepad = 1,
        Touch = 2,
        VR = 3,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputObject {
    pub input_type: InputType,
    pub state: u32,
    pub key_code: KeyCode,
    pub position: glam::Vec3,
    pub delta: glam::Vec3,
}

impl InputObject {
    pub(crate) fn of(event: crate::input::InputEvent) -> Self {
        Self {
            input_type: InputType(event.input_type),
            state: event.state,
            key_code: KeyCode(event.key_code),
            position: event.position,
            delta: event.delta,
        }
    }

    pub(crate) fn escape() -> Self {
        Self {
            input_type: InputType(crate::enums::USER_INPUT_TYPE_KEYBOARD),
            state: 0,
            key_code: KeyCode(crate::enums::KEY_CODE_ESCAPE),
            position: glam::Vec3::ZERO,
            delta: glam::Vec3::ZERO,
        }
    }

    fn touch(touch: crate::input::TouchEvent) -> Self {
        Self {
            input_type: InputType(crate::enums::USER_INPUT_TYPE_TOUCH),
            state: touch.state,
            key_code: KeyCode(0),
            position: touch.position.extend(0.0),
            delta: touch.delta.extend(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldInput {
    Key(KeyCode),
    MouseButton(InputType),
}

fn gamepad_of(pad: InputType, operation: &'static str) -> Result<u8, WorldError> {
    let first = crate::enums::USER_INPUT_TYPE_GAMEPAD1;
    if (first..first + 8).contains(&pad.0) {
        Ok((pad.0 - first) as u8)
    } else {
        Err(WorldError::Refused {
            operation,
            reason: "expects Enum.UserInputType.Gamepad1 to Gamepad8".into(),
        })
    }
}

fn gamepad_type(pad: u8) -> InputType {
    InputType(crate::input::gamepad_input_type(pad))
}

impl InputRef<'_> {
    pub fn touch_enabled(&self) -> bool {
        self.world.input().devices().touch
    }
    pub fn keyboard_enabled(&self) -> bool {
        self.world.input().devices().keyboard
    }
    pub fn mouse_enabled(&self) -> bool {
        self.world.input().devices().mouse
    }
    pub fn on_screen_keyboard_visible(&self) -> bool {
        self.world.input().keyboard_area().is_some()
    }
    pub fn on_screen_keyboard_position(&self) -> glam::Vec2 {
        self.world.input().keyboard_area().unwrap_or_default().0
    }
    pub fn on_screen_keyboard_size(&self) -> glam::Vec2 {
        self.world.input().keyboard_area().unwrap_or_default().1
    }
    pub fn preferred_input(&self) -> PreferredInput {
        PreferredInput::from_value(self.world.input().preferred())
            .unwrap_or(PreferredInput::KeyboardAndMouse)
    }
    pub fn last_device(&self) -> InputType {
        InputType(self.world.input().last_input_type())
    }
}

#[asterune_macros::api(class = "Input", family = "input_service.devices", read = InputRef)]
impl InputRef<'_> {
    /// Whether the screen takes touch.
    #[api(property = "TouchEnabled", read_only)]
    pub fn touch_enabled_property(&self) -> bool {
        self.touch_enabled()
    }

    /// Whether there is a keyboard.
    #[api(property = "KeyboardEnabled", read_only)]
    pub fn keyboard_enabled_property(&self) -> bool {
        self.keyboard_enabled()
    }

    /// Whether there is a mouse.
    #[api(property = "MouseEnabled", read_only)]
    pub fn mouse_enabled_property(&self) -> bool {
        self.mouse_enabled()
    }

    /// Whether the on-screen keyboard shows.
    #[api(property = "OnScreenKeyboardVisible", read_only)]
    pub fn on_screen_keyboard_visible_property(&self) -> bool {
        self.on_screen_keyboard_visible()
    }

    /// Where the on-screen keyboard's corner is, in GUI pixels.
    #[api(property = "OnScreenKeyboardPosition", read_only)]
    pub fn on_screen_keyboard_position_property(&self) -> glam::Vec2 {
        self.on_screen_keyboard_position()
    }

    /// How big the on-screen keyboard is, in GUI pixels.
    #[api(property = "OnScreenKeyboardSize", read_only)]
    pub fn on_screen_keyboard_size_property(&self) -> glam::Vec2 {
        self.on_screen_keyboard_size()
    }

    /// What the player plays with.
    #[api(property = "PreferredInput", read_only, ty = "EnumItem")]
    pub fn preferred_input_property(&self) -> crate::world_api::PreferredInput {
        self.preferred_input()
    }

    /// The kind of input used last.
    #[api(property = "LastDevice", read_only, ty = "EnumItem")]
    pub fn last_device_property(&self) -> crate::world_api::InputType {
        self.last_device()
    }
}

#[asterune_macros::api(class = "Input", family = "input_service.queries", read = InputRef)]
impl InputRef<'_> {
    /// Whether `input` (a key, or a mouse button) is held.
    #[api(
        method = "IsDown",
        args = "input",
        arg_types = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn is_down(&self, input: crate::world_api::HeldInput) -> Result<bool, WorldError> {
        let input_state = self.world.input();
        Ok(match input {
            crate::world_api::HeldInput::Key(key) => input_state.is_key_down(key.0),
            crate::world_api::HeldInput::MouseButton(button) => {
                if !crate::enums::USER_INPUT_TYPE_MOUSE_BUTTONS.contains(&button.0) {
                    return Err(WorldError::Refused {
                        operation: "IsDown",
                        reason: "takes an Enum.KeyCode or a mouse button; nothing else is held"
                            .into(),
                    });
                }
                input_state.buttons_down().contains(&button.0)
            }
        })
    }

    /// The gamepads plugged in.
    #[api(
        method = "GetConnectedGamepads",
        returns = "{ EnumItem }",
        parallel = "ReadParallel"
    )]
    pub fn get_connected_gamepads(&self) -> Result<Vec<crate::world_api::InputType>, WorldError> {
        Ok(self
            .world
            .input()
            .gamepads()
            .connected()
            .map(|(pad, _)| gamepad_type(pad))
            .collect())
    }

    /// Whether `gamepad` is plugged in.
    #[api(
        method = "GetGamepadConnected",
        args = "gamepad",
        arg_types = "EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_gamepad_connected(
        &self,
        gamepad: crate::world_api::InputType,
    ) -> Result<bool, WorldError> {
        let pad = gamepad_of(gamepad, "GetGamepadConnected")?;
        Ok(self.world.input().gamepads().is_connected(pad))
    }

    /// What `gamepad` calls itself, while it is plugged in.
    #[api(
        method = "GetGamepadName",
        args = "gamepad",
        arg_types = "EnumItem",
        returns = "string?",
        parallel = "ReadParallel"
    )]
    pub fn get_gamepad_name(
        &self,
        gamepad: crate::world_api::InputType,
    ) -> Result<Option<String>, WorldError> {
        let pad = gamepad_of(gamepad, "GetGamepadName")?;
        Ok(self.world.input().gamepads().name(pad).map(str::to_owned))
    }

    /// Where `gamepad`'s stick or trigger `keyCode` is (x, y for a stick; z
    /// for a trigger), past the dead zone.
    #[api(
        method = "GetGamepadAxis",
        args = "gamepad, keyCode",
        arg_types = "EnumItem, EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn get_gamepad_axis(
        &self,
        gamepad: crate::world_api::InputType,
        key_code: crate::world_api::KeyCode,
    ) -> Result<glam::Vec3, WorldError> {
        let pad = gamepad_of(gamepad, "GetGamepadAxis")?;
        Ok(self.world.input().gamepads().axis(pad, key_code.0))
    }

    /// Whether `gamepad`'s button `keyCode` is held.
    #[api(
        method = "IsGamepadButtonDown",
        args = "gamepad, keyCode",
        arg_types = "EnumItem, EnumItem",
        parallel = "ReadParallel"
    )]
    pub fn is_gamepad_button_down(
        &self,
        gamepad: crate::world_api::InputType,
        key_code: crate::world_api::KeyCode,
    ) -> Result<bool, WorldError> {
        let pad = gamepad_of(gamepad, "IsGamepadButtonDown")?;
        Ok(self.world.input().gamepads().is_down(pad, key_code.0))
    }

    /// The keys held, as inputs that began.
    #[api(method = "GetPressed", returns = "table", parallel = "ReadParallel")]
    pub fn get_pressed(&self) -> Result<Vec<crate::world_api::InputObject>, WorldError> {
        Ok(self
            .world
            .input()
            .keys_down()
            .iter()
            .map(|code| crate::world_api::InputObject {
                input_type: crate::world_api::InputType(8),
                state: 0,
                key_code: crate::world_api::KeyCode(*code),
                position: glam::Vec3::ZERO,
                delta: glam::Vec3::ZERO,
            })
            .collect())
    }

    /// The kinds of input this client has: its gamepads, then keyboard,
    /// mouse and touch.
    #[api(method = "GetDevices", returns = "table", parallel = "ReadParallel")]
    pub fn get_devices(&self) -> Result<Vec<crate::world_api::InputType>, WorldError> {
        let input = self.world.input();
        let devices = input.devices();
        let named = |name: &str| {
            crate::world_api::InputType(
                crate::enums::USER_INPUT_TYPES
                    .iter()
                    .find(|(candidate, _)| *candidate == name)
                    .map_or(21, |(_, value)| *value),
            )
        };
        let mut list: Vec<_> = input
            .gamepads()
            .connected()
            .map(|(pad, _)| gamepad_type(pad))
            .collect();
        for (name, has) in [
            ("Keyboard", devices.keyboard),
            ("MouseMovement", devices.mouse),
            ("Touch", devices.touch),
        ] {
            if has {
                list.push(named(name));
            }
        }
        Ok(list)
    }
}

#[asterune_macros::api(class = "Input", family = "input_service.gamepads", read = InputRef)]
impl InputMut<'_> {
    /// Makes button `from` arrive as `to` (as itself again without one);
    /// both gamepad keys (ButtonX to Thumbstick2).
    #[api(
        method = "SetGamepadButtonMap",
        args = "from, to",
        arg_types = "EnumItem, EnumItem?",
        parallel = "SerialOnly"
    )]
    pub fn set_gamepad_button_map(
        &mut self,
        from: crate::world_api::KeyCode,
        to: Option<crate::world_api::KeyCode>,
    ) -> Result<(), WorldError> {
        let gamepad_key = |code: u32| (1000..=1017).contains(&code);
        if !gamepad_key(from.0) || to.is_some_and(|to| !gamepad_key(to.0)) {
            return Err(WorldError::Refused {
                operation: "SetGamepadButtonMap",
                reason: "maps a gamepad KeyCode (ButtonX to Thumbstick2) to another".into(),
            });
        }
        self.world
            .input_mut()
            .gamepads_mut()
            .set_button_mapping(from.0, to.map(|to| to.0));
        Ok(())
    }
}

#[asterune_macros::api(class = "Input", family = "input_service.signals", read = InputRef)]
impl InputRef<'_> {
    /// An input began: what, and whether the interface or an action took it.
    #[api(
        event = "Began",
        args = "input, gameProcessed",
        arg_types = "InputObject, boolean"
    )]
    pub fn began(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputObject, bool)> {
        match *event {
            InputRecord::Input { event, processed } if event.state == 0 => {
                Some((crate::world_api::InputObject::of(event), processed))
            }
            InputRecord::Touch { touch, processed } if touch.state == 0 => {
                Some((crate::world_api::InputObject::touch(touch), processed))
            }
            _ => None,
        }
    }

    /// An input ended.
    #[api(
        event = "Ended",
        args = "input, gameProcessed",
        arg_types = "InputObject, boolean"
    )]
    pub fn ended(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputObject, bool)> {
        match *event {
            InputRecord::Input { event, processed } if matches!(event.state, 2 | 3) => {
                Some((crate::world_api::InputObject::of(event), processed))
            }
            InputRecord::Touch { touch, processed } if matches!(touch.state, 2 | 3) => {
                Some((crate::world_api::InputObject::touch(touch), processed))
            }
            _ => None,
        }
    }

    /// A finger went down.
    #[api(
        event = "TouchStarted",
        args = "touch, gameProcessed",
        arg_types = "InputObject, boolean"
    )]
    pub fn touch_started(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputObject, bool)> {
        match *event {
            InputRecord::Touch { touch, processed } if touch.state == 0 => {
                Some((crate::world_api::InputObject::touch(touch), processed))
            }
            _ => None,
        }
    }

    /// A finger moved.
    #[api(
        event = "TouchMoved",
        args = "touch, gameProcessed",
        arg_types = "InputObject, boolean"
    )]
    pub fn touch_moved(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputObject, bool)> {
        match *event {
            InputRecord::Touch { touch, processed } if touch.state == 1 => {
                Some((crate::world_api::InputObject::touch(touch), processed))
            }
            _ => None,
        }
    }

    /// A finger lifted (or was cancelled).
    #[api(
        event = "TouchEnded",
        args = "touch, gameProcessed",
        arg_types = "InputObject, boolean"
    )]
    pub fn touch_ended(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputObject, bool)> {
        match *event {
            InputRecord::Touch { touch, processed } if matches!(touch.state, 2 | 3) => {
                Some((crate::world_api::InputObject::touch(touch), processed))
            }
            _ => None,
        }
    }

    /// A quick touch that did not travel: where, and whether the interface
    /// took it.
    #[api(
        event = "TouchTap",
        args = "touchPositions, gameProcessed",
        arg_types = "{ Vector2 }, boolean"
    )]
    pub fn touch_tap(event: &crate::input::InputRecord) -> Option<(Vec<glam::Vec2>, bool)> {
        match *event {
            InputRecord::TouchTap {
                position,
                processed,
            } => Some((vec![position], processed)),
            _ => None,
        }
    }

    /// A gamepad no player holds pressed a button: someone wants to join
    /// (`Players:AddLocal({ Device = device })` lets them).
    #[api(event = "DeviceJoined", args = "device", arg_types = "EnumItem")]
    pub fn device_joined(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputType,)> {
        match *event {
            InputRecord::DeviceJoined { gamepad } => Some((gamepad_type(gamepad),)),
            _ => None,
        }
    }

    /// A gamepad was plugged in.
    #[api(event = "GamepadConnected", args = "gamepad", arg_types = "EnumItem")]
    pub fn gamepad_connected(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputType,)> {
        match *event {
            InputRecord::GamepadConnected { gamepad } => Some((gamepad_type(gamepad),)),
            _ => None,
        }
    }

    /// A gamepad went away.
    #[api(
        event = "GamepadDisconnected",
        args = "gamepad",
        arg_types = "EnumItem"
    )]
    pub fn gamepad_disconnected(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::InputType,)> {
        match *event {
            InputRecord::GamepadDisconnected { gamepad } => Some((gamepad_type(gamepad),)),
            _ => None,
        }
    }

    /// What the player plays with changed.
    #[api(
        event = "PreferredInputChanged",
        args = "preferredInput",
        arg_types = "EnumItem"
    )]
    pub fn preferred_input_changed(
        event: &crate::input::InputRecord,
    ) -> Option<(crate::world_api::PreferredInput,)> {
        match *event {
            InputRecord::PreferredInputChanged { preferred } => {
                Some((crate::world_api::PreferredInput::from_value(preferred)?,))
            }
            _ => None,
        }
    }
}

impl WorldRead<'_> {
    pub fn action(&self, player: Option<i64>, name: &str) -> Option<crate::input::ActionState> {
        match player {
            Some(player) => self.world.player_action(player, name).copied(),
            None => self.world.input().action(name).copied(),
        }
    }
}

impl WorldEdit<'_> {
    pub fn set_input_context(&mut self, player: Option<i64>, name: &str, on: bool) -> bool {
        self.world.set_player_input_context(player, name, on)
    }
}

impl WorldRead<'_> {
    pub fn input_records_since(&self, cursor: u64) -> (Vec<crate::input::InputRecord>, u64) {
        let log = self.world.input().records();
        (log.since(cursor).copied().collect(), log.end())
    }
}
