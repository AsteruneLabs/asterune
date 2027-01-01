use std::collections::{BTreeMap, HashMap, HashSet};

use glam::{Vec2, Vec3};
use serde_json::Value as Json;

use crate::input::{
    ActionEvent, ActionEventKind, ActionPhase, ActionState, ActionValue, InputRecord, InputState,
};
use crate::layout::assets_module::identifier;

pub const INPUT_FILE: &str = "input.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Button,
    Axis1,
    Vector2,
    Vector3,
    Pose,
}

impl ActionKind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Button => "Button",
            Self::Axis1 => "Axis1",
            Self::Vector2 => "Vector2",
            Self::Vector3 => "Vector3",
            Self::Pose => "Pose",
        }
    }

    fn from_key(key: &str) -> Option<Self> {
        Some(match key {
            "Button" => Self::Button,
            "Axis1" => Self::Axis1,
            "Vector2" => Self::Vector2,
            "Vector3" => Self::Vector3,
            "Pose" => Self::Pose,
            _ => return None,
        })
    }

    pub fn astra_type(self) -> &'static str {
        match self {
            Self::Button => "boolean",
            Self::Axis1 => "number",
            Self::Vector2 => "Vector2",
            Self::Vector3 => "Vector3",
            Self::Pose => "Transform",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActionDef {
    pub kind: ActionKind,
    pub description: String,
    pub look: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookSettings {
    pub sensitivity: f32,
    pub invert_y: bool,
}

impl Default for LookSettings {
    fn default() -> Self {
        Self {
            sensitivity: 1.0,
            invert_y: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputSource {
    Key(u32),
    MouseButton(u32),
    MouseMove,
    TouchDrag,
    TouchPinch,
    MouseWheel,
    GamepadButton(u32),
    GamepadStick(Stick),
    GamepadTrigger(Stick),
    Vr(Stick, VrInput),
    VrHead,
    Touch(TouchControl),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VrInput {
    Trigger,
    Grip,
    Stick,
    Trackpad,
    Primary,
    Secondary,
    Menu,
    StickPress,
    TrackpadPress,
    Pose,
    Aim,
}

const VR_INPUTS: [(&str, VrInput); 11] = [
    ("Trigger", VrInput::Trigger),
    ("Grip", VrInput::Grip),
    ("Stick", VrInput::Stick),
    ("Trackpad", VrInput::Trackpad),
    ("Primary", VrInput::Primary),
    ("Secondary", VrInput::Secondary),
    ("Menu", VrInput::Menu),
    ("StickPress", VrInput::StickPress),
    ("TrackpadPress", VrInput::TrackpadPress),
    ("Pose", VrInput::Pose),
    ("Aim", VrInput::Aim),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TouchControl {
    Stick,
    Button,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TouchLayout {
    pub anchor: Vec2,
    pub offset: Vec2,
    pub size: f32,
    pub label: String,
    pub image: Option<String>,
    pub zone: TouchZone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TouchZone {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Stick {
    Left,
    Right,
}

impl InputSource {
    pub fn parse(text: &str) -> Option<Self> {
        let (device, name) = text.split_once('.')?;
        Some(match (device, name) {
            ("Key", key) => Self::Key(crate::enums::enum_item_value("KeyCode", key)?),
            ("Mouse", "Left") => Self::MouseButton(crate::enums::enum_item_value(
                "UserInputType",
                "MouseButton1",
            )?),
            ("Mouse", "Right") => Self::MouseButton(crate::enums::enum_item_value(
                "UserInputType",
                "MouseButton2",
            )?),
            ("Mouse", "Middle") => Self::MouseButton(crate::enums::enum_item_value(
                "UserInputType",
                "MouseButton3",
            )?),
            ("Mouse", "Move") => Self::MouseMove,
            ("Mouse", "Wheel") => Self::MouseWheel,
            ("Gamepad", "LeftStick") => Self::GamepadStick(Stick::Left),
            ("Gamepad", "RightStick") => Self::GamepadStick(Stick::Right),
            ("Gamepad", "LeftTrigger") => Self::GamepadTrigger(Stick::Left),
            ("Gamepad", "RightTrigger") => Self::GamepadTrigger(Stick::Right),
            ("Gamepad", button) => {
                Self::GamepadButton(crate::enums::enum_item_value("KeyCode", button)?)
            }
            ("VR", "Head") => Self::VrHead,
            ("VR", rest) => {
                let (hand, input) = if let Some(input) = rest.strip_prefix("Left") {
                    (Stick::Left, input)
                } else {
                    (Stick::Right, rest.strip_prefix("Right")?)
                };
                let (_, input) = VR_INPUTS.iter().find(|(name, _)| *name == input)?;
                Self::Vr(hand, *input)
            }
            ("Touch", "Drag") => Self::TouchDrag,
            ("Touch", "Pinch") => Self::TouchPinch,
            ("Touch", "Stick") => Self::Touch(TouchControl::Stick),
            ("Touch", "Button") => Self::Touch(TouchControl::Button),
            _ => return None,
        })
    }

    pub fn name(self) -> String {
        let key = |code| crate::enums::enum_item_name("KeyCode", code).unwrap_or("Unknown");
        match self {
            Self::Key(code) => format!("Key.{}", key(code)),
            Self::MouseButton(input) => {
                match crate::enums::enum_item_name("UserInputType", input) {
                    Some("MouseButton2") => "Mouse.Right".into(),
                    Some("MouseButton3") => "Mouse.Middle".into(),
                    _ => "Mouse.Left".into(),
                }
            }
            Self::MouseMove => "Mouse.Move".into(),
            Self::MouseWheel => "Mouse.Wheel".into(),
            Self::GamepadButton(code) => format!("Gamepad.{}", key(code)),
            Self::GamepadStick(Stick::Left) => "Gamepad.LeftStick".into(),
            Self::GamepadStick(Stick::Right) => "Gamepad.RightStick".into(),
            Self::GamepadTrigger(Stick::Left) => "Gamepad.LeftTrigger".into(),
            Self::GamepadTrigger(Stick::Right) => "Gamepad.RightTrigger".into(),
            Self::Vr(hand, input) => format!(
                "VR.{}{}",
                if hand == Stick::Left { "Left" } else { "Right" },
                VR_INPUTS
                    .iter()
                    .find(|(_, candidate)| *candidate == input)
                    .map_or("", |(name, _)| name)
            ),
            Self::VrHead => "VR.Head".into(),
            Self::TouchDrag => "Touch.Drag".into(),
            Self::TouchPinch => "Touch.Pinch".into(),
            Self::Touch(TouchControl::Stick) => "Touch.Stick".into(),
            Self::Touch(TouchControl::Button) => "Touch.Button".into(),
        }
    }

    pub fn keyboard(self) -> bool {
        matches!(self, Self::Key(_))
    }

    pub fn rebindable(self) -> bool {
        matches!(
            self,
            Self::Key(_) | Self::MouseButton(_) | Self::GamepadButton(_)
        )
    }

    pub fn device(self) -> Device {
        match self {
            Self::Key(_) | Self::MouseButton(_) | Self::MouseMove | Self::MouseWheel => {
                Device::KeyboardMouse
            }
            Self::GamepadButton(_) | Self::GamepadStick(_) | Self::GamepadTrigger(_) => {
                Device::Gamepad
            }
            Self::Vr(..) | Self::VrHead => Device::Vr,
            Self::Touch(_) | Self::TouchDrag | Self::TouchPinch => Device::Touch,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Device {
    KeyboardMouse,
    Gamepad,
    Vr,
    Touch,
}

impl Device {
    pub fn key(self) -> &'static str {
        match self {
            Self::KeyboardMouse => "keyboard",
            Self::Gamepad => "gamepad",
            Self::Vr => "vr",
            Self::Touch => "touch",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "keyboard" => Some(Self::KeyboardMouse),
            "gamepad" => Some(Self::Gamepad),
            "vr" => Some(Self::Vr),
            "touch" => Some(Self::Touch),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Modifier {
    DeadZone {
        lower: f32,
        upper: f32,
        radial: bool,
    },
    Negate {
        x: bool,
        y: bool,
        z: bool,
    },
    Swizzle([usize; 3]),
    Scale(Vec3),
    Smoothing(f32),
    PerSecond,
    Curve(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trigger {
    Pressed,
    Released,
    Down,
    Hold { seconds: f32, once: bool },
    HoldAndRelease { seconds: f32 },
    Tap { seconds: f32 },
    Pulse { interval: f32, limit: u32 },
    Chord(String),
    Combo { steps: Vec<String>, within: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub action: String,
    pub binding: String,
    pub source: InputSource,
    pub layout: Option<TouchLayout>,
    pub modifiers: Vec<Modifier>,
    pub triggers: Vec<Trigger>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Free,
    Hidden,
    Locked,
}

impl Cursor {
    pub fn key(self) -> &'static str {
        match self {
            Self::Free => "free",
            Self::Hidden => "hidden",
            Self::Locked => "locked",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContextDef {
    pub priority: i32,
    pub consume: bool,
    pub cursor: Option<Cursor>,
    pub default: bool,
    pub mappings: Vec<Mapping>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct InputAssets {
    pub actions: BTreeMap<String, ActionDef>,
    pub contexts: BTreeMap<String, ContextDef>,
}

fn number(json: &Json, key: &str, default: f32) -> f32 {
    json.get(key)
        .and_then(Json::as_f64)
        .map_or(default, |value| value as f32)
}

fn seconds(args: &Json, default: f32) -> f32 {
    args.as_f64().map_or_else(
        || number(args, "seconds", default),
        |seconds| seconds as f32,
    )
}

fn named<'a>(json: &'a Json, what: &str, at: &str) -> Result<(&'a str, &'a Json), String> {
    match json {
        Json::String(name) => Ok((name.as_str(), &Json::Null)),
        Json::Object(fields) if fields.len() == 1 => {
            let (name, args) = fields.iter().next().expect("one field");
            Ok((name.as_str(), args))
        }
        _ => Err(format!(
            "{at}: a {what} is a name or {{ \"Name\": arguments }}"
        )),
    }
}

fn touch_layout(
    json: Option<&Json>,
    control: TouchControl,
    action: &str,
    at: &str,
) -> Result<TouchLayout, String> {
    let pair = |key: &str, default: Vec2| -> Result<Vec2, String> {
        match json.and_then(|json| json.get(key)) {
            None => Ok(default),
            Some(value) => {
                let numbers: Vec<f32> = value
                    .as_array()
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_f64().map(|n| n as f32))
                            .collect()
                    })
                    .unwrap_or_default();
                match numbers[..] {
                    [x, y] => Ok(Vec2::new(x, y)),
                    _ => Err(format!("{at}: layout \"{key}\" is [x, y]")),
                }
            }
        }
    };
    let stick = control == TouchControl::Stick;
    let local = action.rsplit(':').next().unwrap_or(action);
    let zone = match json
        .and_then(|json| json.get("zone"))
        .and_then(Json::as_str)
    {
        None => {
            if stick {
                TouchZone::Left
            } else {
                TouchZone::Right
            }
        }
        Some("left") => TouchZone::Left,
        Some("right") => TouchZone::Right,
        Some(other) => return Err(format!("{at}: layout zone '{other}' is left or right")),
    };
    Ok(TouchLayout {
        anchor: pair(
            "anchor",
            if stick {
                Vec2::new(0.0, 1.0)
            } else {
                Vec2::new(1.0, 1.0)
            },
        )?,
        offset: pair(
            "offset",
            if stick {
                Vec2::new(110.0, -110.0)
            } else {
                Vec2::new(-90.0, -90.0)
            },
        )?,
        size: json
            .and_then(|json| json.get("size"))
            .and_then(Json::as_f64)
            .map_or(if stick { 140.0 } else { 80.0 }, |size| size as f32),
        label: json
            .and_then(|json| json.get("label"))
            .and_then(Json::as_str)
            .map_or_else(|| local.to_owned(), str::to_owned),
        image: json
            .and_then(|json| json.get("image"))
            .and_then(Json::as_str)
            .map(str::to_owned),
        zone,
    })
}

fn modifier_from_json(json: &Json, at: &str) -> Result<Modifier, String> {
    let (name, args) = named(json, "modifier", at)?;
    Ok(match name {
        "DeadZone" => Modifier::DeadZone {
            lower: number(args, "lower", 0.2),
            upper: number(args, "upper", 1.0),
            radial: args.get("radial").and_then(Json::as_bool).unwrap_or(true),
        },
        "Negate" => match args.as_str() {
            None => Modifier::Negate {
                x: true,
                y: true,
                z: true,
            },
            Some(axes) => Modifier::Negate {
                x: axes.contains('X'),
                y: axes.contains('Y'),
                z: axes.contains('Z'),
            },
        },
        "Swizzle" => {
            let order = args.as_str().unwrap_or("YXZ");
            let index = |c: char| match c {
                'X' => Some(0),
                'Y' => Some(1),
                'Z' => Some(2),
                _ => None,
            };
            let parts: Vec<usize> = order.chars().filter_map(index).collect();
            let [a, b, c] = parts[..] else {
                return Err(format!(
                    "{at}: Swizzle takes an order of X, Y and Z (\"YXZ\")"
                ));
            };
            Modifier::Swizzle([a, b, c])
        }
        "Scale" => match args {
            Json::Number(by) => Modifier::Scale(Vec3::splat(by.as_f64().unwrap_or(1.0) as f32)),
            Json::Array(items) if items.len() == 3 => Modifier::Scale(Vec3::new(
                items[0].as_f64().unwrap_or(1.0) as f32,
                items[1].as_f64().unwrap_or(1.0) as f32,
                items[2].as_f64().unwrap_or(1.0) as f32,
            )),
            _ => return Err(format!("{at}: Scale takes a number or [x, y, z]")),
        },
        "Smoothing" => Modifier::Smoothing(args.as_f64().unwrap_or(0.1) as f32),
        "Curve" => Modifier::Curve(args.as_f64().unwrap_or(2.0) as f32),
        "PerSecond" => Modifier::PerSecond,
        other => {
            return Err(format!(
                "{at}: '{other}' is not a modifier (DeadZone, Negate, Swizzle, Scale, Smoothing, Curve, PerSecond)"
            ));
        }
    })
}

fn trigger_from_json(
    json: &Json,
    at: &str,
    qualify: &dyn Fn(&str) -> String,
) -> Result<Trigger, String> {
    let (name, args) = named(json, "trigger", at)?;
    Ok(match name {
        "Pressed" => Trigger::Pressed,
        "Released" => Trigger::Released,
        "Down" => Trigger::Down,
        "Hold" => Trigger::Hold {
            seconds: seconds(args, 0.5),
            once: args.get("once").and_then(Json::as_bool).unwrap_or(true),
        },
        "HoldAndRelease" => Trigger::HoldAndRelease {
            seconds: seconds(args, 0.5),
        },
        "Tap" => Trigger::Tap {
            seconds: seconds(args, 0.2),
        },
        "Pulse" => Trigger::Pulse {
            interval: number(args, "interval", 0.5),
            limit: args.get("limit").and_then(Json::as_u64).unwrap_or(0) as u32,
        },
        "Chord" => Trigger::Chord(qualify(
            args.as_str()
                .ok_or_else(|| format!("{at}: Chord names the action held with it"))?,
        )),
        "Combo" => Trigger::Combo {
            steps: args
                .get("steps")
                .and_then(Json::as_array)
                .ok_or_else(|| format!("{at}: Combo takes {{ \"steps\": [actions] }}"))?
                .iter()
                .filter_map(|step| step.as_str().map(qualify))
                .collect(),
            within: number(args, "within", 0.5),
        },
        other => {
            return Err(format!(
                "{at}: '{other}' is not a trigger (Pressed, Released, Down, Hold, HoldAndRelease, Tap, Pulse, Chord, Combo)"
            ));
        }
    })
}

impl InputAssets {
    pub fn from_json(text: &str, prefix: Option<&str>, at: &str) -> Result<Self, String> {
        let json: Json = serde_json::from_str(text).map_err(|error| format!("{at}: {error}"))?;
        let qualify = |name: &str| match prefix {
            Some(prefix) if !name.starts_with('@') => format!("{prefix}:{name}"),
            _ => name.to_owned(),
        };
        let mut assets = Self::default();
        for (name, action) in json
            .get("actions")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
        {
            let kind = action
                .get("type")
                .and_then(Json::as_str)
                .and_then(ActionKind::from_key)
                .ok_or_else(|| {
                    format!(
                        "{at}: action {name}: \"type\" is Button, Axis1, Vector2, Vector3 or Pose"
                    )
                })?;
            assets.actions.insert(
                qualify(name),
                ActionDef {
                    kind,
                    description: action
                        .get("description")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    look: action.get("look").and_then(Json::as_bool).unwrap_or(false),
                },
            );
        }
        for (name, context) in json
            .get("contexts")
            .and_then(Json::as_object)
            .into_iter()
            .flatten()
        {
            let at = format!("{at}: context {name}");
            let mut mappings = Vec::new();
            for (index, mapping) in context
                .get("mappings")
                .and_then(Json::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                let at = format!("{at}: mapping {}", index + 1);
                let action = mapping
                    .get("action")
                    .and_then(Json::as_str)
                    .map(qualify)
                    .ok_or_else(|| format!("{at}: names no \"action\""))?;
                let input = mapping
                    .get("input")
                    .and_then(Json::as_str)
                    .unwrap_or_default();
                let source = InputSource::parse(input)
                    .ok_or_else(|| format!("{at}: '{input}' is not an input"))?;
                let modifiers = mapping
                    .get("modifiers")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .map(|modifier| modifier_from_json(modifier, &at))
                    .collect::<Result<_, _>>()?;
                let triggers = mapping
                    .get("triggers")
                    .and_then(Json::as_array)
                    .into_iter()
                    .flatten()
                    .map(|trigger| trigger_from_json(trigger, &at, &qualify))
                    .collect::<Result<_, _>>()?;
                let binding = mapping
                    .get("name")
                    .and_then(Json::as_str)
                    .map(qualify)
                    .unwrap_or_else(|| action.clone());
                let layout = match source {
                    InputSource::Touch(control) => {
                        Some(touch_layout(mapping.get("layout"), control, &action, &at)?)
                    }
                    _ => None,
                };
                mappings.push(Mapping {
                    action,
                    binding,
                    source,
                    layout,
                    modifiers,
                    triggers,
                });
            }
            let cursor = match context.get("cursor").and_then(Json::as_str) {
                None => None,
                Some("free") => Some(Cursor::Free),
                Some("hidden") => Some(Cursor::Hidden),
                Some("locked") => Some(Cursor::Locked),
                Some(other) => {
                    return Err(format!("{at}: cursor '{other}' is free, hidden or locked"));
                }
            };
            assets.contexts.insert(
                qualify(name),
                ContextDef {
                    priority: context.get("priority").and_then(Json::as_i64).unwrap_or(0) as i32,
                    consume: context
                        .get("consume")
                        .and_then(Json::as_bool)
                        .unwrap_or(false),
                    cursor,
                    default: context
                        .get("default")
                        .and_then(Json::as_bool)
                        .unwrap_or(false),
                    mappings,
                },
            );
        }
        Ok(assets)
    }

    pub fn merge(&mut self, other: InputAssets) {
        self.actions.extend(other.actions);
        self.contexts.extend(other.contexts);
    }

    pub fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (name, context) in &self.contexts {
            for mapping in &context.mappings {
                if !self.actions.contains_key(&mapping.action) {
                    out.push(format!(
                        "context {name} maps {}, which no action is",
                        mapping.action
                    ));
                }
            }
        }
        out
    }

    pub fn read(
        root: &std::path::Path,
        packages: &[(String, std::path::PathBuf)],
    ) -> Result<Self, String> {
        Self::from_sources(&Self::sources(root, packages))
    }

    pub fn sources(
        root: &std::path::Path,
        packages: &[(String, std::path::PathBuf)],
    ) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (name, folder) in packages {
            if let Ok(text) = asterune_platform::fs::read_to_string(folder.join(INPUT_FILE)) {
                out.push((name.clone(), text));
            }
        }
        if let Ok(text) = asterune_platform::fs::read_to_string(root.join(INPUT_FILE)) {
            out.push((String::new(), text));
        }
        out
    }

    pub fn from_sources(sources: &[(String, String)]) -> Result<Self, String> {
        let mut assets = Self::default();
        for (owner, text) in sources {
            let prefix = (!owner.is_empty()).then_some(owner.as_str());
            let at = if owner.is_empty() {
                INPUT_FILE.to_owned()
            } else {
                format!("{owner}/{INPUT_FILE}")
            };
            assets.merge(Self::from_json(text, prefix, &at)?);
        }
        Ok(assets)
    }
}

#[derive(Clone, Debug, Default)]
struct MappingRuntime {
    actuated_for: f32,
    was_actuated: bool,
    smoothed: Vec3,
    pulses: u32,
    fired: bool,
    carried: bool,
}

impl MappingRuntime {
    fn unheard(raw: Vec3) -> Self {
        Self {
            carried: raw.length_squared() > ACTUATED,
            ..Self::default()
        }
    }
}

const ACTUATED: f32 = 1e-6;

#[derive(Clone, Debug, Default)]
pub struct InputBindings {
    base: InputAssets,
    user: UserBindings,
    assets: InputAssets,
    active: HashSet<String>,
    mappings: HashMap<(String, usize), MappingRuntime>,
    triggered_at: HashMap<String, f32>,
    clock: f32,
    keyboard_captured: bool,
    records_cursor: Option<u64>,
    touch: HashMap<(String, usize), Vec3>,
    seat: Seat,
    look: LookSettings,
    applied_cursor: Option<Cursor>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    pub primary: bool,
    pub pad: u8,
    pub any_pad: bool,
}

impl Default for Seat {
    fn default() -> Self {
        Self {
            primary: true,
            pad: 0,
            any_pad: true,
        }
    }
}

impl Seat {
    pub fn pad(pad: u8) -> Self {
        Self {
            primary: false,
            pad,
            any_pad: false,
        }
    }

    pub fn reads(self, source: InputSource) -> bool {
        self.primary || source.device() == Device::Gamepad
    }

    pub fn hears(self, event: &crate::input::InputEvent) -> bool {
        if crate::input::is_gamepad(event.input_type) {
            let pad = (event.input_type - crate::enums::USER_INPUT_TYPE_GAMEPAD1) as u8;
            pad == self.pad || (self.any_pad && self.primary)
        } else {
            self.primary
        }
    }
}

impl InputBindings {
    pub fn set_look(&mut self, look: LookSettings) {
        self.look = look;
    }

    pub fn assets(&self) -> &InputAssets {
        &self.assets
    }

    pub fn set_assets(&mut self, assets: InputAssets) {
        self.active = assets
            .contexts
            .iter()
            .filter(|(_, context)| context.default)
            .map(|(name, _)| name.clone())
            .collect();
        self.base = assets;
        self.apply_user_bindings();
    }

    pub fn assets_as_declared(&self) -> &InputAssets {
        &self.base
    }

    pub fn user_bindings(&self) -> &UserBindings {
        &self.user
    }

    pub fn set_user_bindings(&mut self, user: UserBindings) {
        if user != self.user {
            self.user = user;
            self.apply_user_bindings();
        }
    }

    fn apply_user_bindings(&mut self) {
        let mut assets = self.base.clone();
        for context in assets.contexts.values_mut() {
            for mapping in context
                .mappings
                .iter_mut()
                .filter(|mapping| mapping.source.rebindable())
            {
                if let Some(source) = self
                    .user
                    .get(&mapping.binding)
                    .and_then(|by_device| by_device.get(&mapping.source.device()))
                    .filter(|source| source.rebindable())
                {
                    mapping.source = *source;
                }
            }
        }
        self.assets = assets;
        self.mappings.clear();
    }

    pub fn bindings(&self) -> Vec<BindingSlot> {
        let mut slots: BTreeMap<(String, Device), BindingSlot> = BTreeMap::new();
        let mut contexts: Vec<(&String, &ContextDef)> = self.base.contexts.iter().collect();
        contexts.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then_with(|| a.0.cmp(b.0)));
        for (_, context) in contexts {
            for mapping in context
                .mappings
                .iter()
                .filter(|mapping| mapping.source.rebindable())
            {
                let device = mapping.source.device();
                slots
                    .entry((mapping.binding.clone(), device))
                    .or_insert_with(|| BindingSlot {
                        binding: mapping.binding.clone(),
                        action: mapping.action.clone(),
                        device,
                        source: self
                            .user
                            .get(&mapping.binding)
                            .and_then(|by_device| by_device.get(&device))
                            .copied()
                            .unwrap_or(mapping.source),
                        default: mapping.source,
                    });
            }
        }
        slots.into_values().collect()
    }

    pub fn rebind(&mut self, binding: &str, source: InputSource) -> Result<(), String> {
        if !source.rebindable() {
            return Err(format!("'{}' is not a key or a button", source.name()));
        }
        let device = source.device();
        let Some(slot) = self
            .bindings()
            .into_iter()
            .find(|slot| slot.binding == binding && slot.device == device)
        else {
            return Err(format!(
                "nothing is bound as '{binding}' on the {}",
                match device {
                    Device::KeyboardMouse => "keyboard and mouse",
                    Device::Gamepad => "gamepad",
                    Device::Vr => "VR controllers",
                    Device::Touch => "touch screen",
                }
            ));
        };
        let mut user = self.user.clone();
        if slot.default == source {
            if let Some(by_device) = user.get_mut(binding) {
                by_device.remove(&device);
                if by_device.is_empty() {
                    user.remove(binding);
                }
            }
        } else {
            user.entry(binding.to_owned())
                .or_default()
                .insert(device, source);
        }
        self.set_user_bindings(user);
        Ok(())
    }

    pub fn reset_bindings(&mut self, binding: Option<&str>) {
        let mut user = self.user.clone();
        match binding {
            Some(binding) => {
                user.remove(binding);
            }
            None => user.clear(),
        }
        self.set_user_bindings(user);
    }

    pub fn add_context(
        &mut self,
        name: &str,
        input: &InputState,
        vr: Option<&crate::vr::VrFrameInput>,
    ) -> bool {
        let Some(context) = self.assets.contexts.get(name) else {
            return false;
        };
        if self.active.insert(name.to_owned()) {
            let still = Motion::default();
            for (index, mapping) in context.mappings.iter().enumerate() {
                let key = (name.to_owned(), index);
                let raw = Self::raw(
                    input,
                    mapping.source,
                    &still,
                    vr,
                    self.touch.get(&key),
                    self.seat,
                );
                self.mappings.insert(key, MappingRuntime::unheard(raw));
            }
        }
        true
    }

    pub fn remove_context(&mut self, name: &str) -> bool {
        self.active.remove(name)
    }

    pub fn active_contexts(&self) -> Vec<&str> {
        let mut active: Vec<(&str, i32)> = self
            .active
            .iter()
            .filter_map(|name| Some((name.as_str(), self.assets.contexts.get(name)?.priority)))
            .collect();
        active.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        active.into_iter().map(|(name, _)| name).collect()
    }

    pub fn seat(&self) -> Seat {
        self.seat
    }

    pub fn set_seat(&mut self, seat: Seat) {
        self.seat = seat;
    }

    pub fn set_touch_value(&mut self, context: &str, mapping: usize, value: Vec3) {
        if value == Vec3::ZERO {
            self.touch.remove(&(context.to_owned(), mapping));
        } else {
            self.touch.insert((context.to_owned(), mapping), value);
        }
    }

    pub fn touch_controls(&self) -> Vec<(String, usize, Mapping)> {
        let mut out = Vec::new();
        for name in self.active_contexts() {
            let Some(context) = self.assets.contexts.get(name) else {
                continue;
            };
            for (index, mapping) in context.mappings.iter().enumerate() {
                if mapping.layout.is_some() {
                    out.push((name.to_owned(), index, mapping.clone()));
                }
            }
        }
        out
    }

    pub fn consumes(&self, event: &crate::input::InputEvent) -> bool {
        if !self.seat.hears(event) {
            return false;
        }
        let source = if event.input_type == crate::input::KEYBOARD {
            if self.keyboard_captured {
                return false;
            }
            InputSource::Key(event.key_code)
        } else if crate::input::is_gamepad(event.input_type) {
            InputSource::GamepadButton(event.key_code)
        } else if crate::enums::USER_INPUT_TYPE_MOUSE_BUTTONS.contains(&event.input_type) {
            InputSource::MouseButton(event.input_type)
        } else {
            return false;
        };
        self.active
            .iter()
            .filter_map(|name| self.assets.contexts.get(name))
            .any(|context| {
                context.consume
                    && context
                        .mappings
                        .iter()
                        .any(|mapping| mapping.source == source)
            })
    }

    pub fn cursor(&self) -> Option<Cursor> {
        self.active_contexts()
            .into_iter()
            .find_map(|name| self.assets.contexts.get(name)?.cursor)
    }

    pub fn cursor_change(&mut self) -> Option<Option<Cursor>> {
        let cursor = self.cursor();
        (cursor != self.applied_cursor).then(|| {
            self.applied_cursor = cursor;
            cursor
        })
    }

    pub fn set_keyboard_captured(&mut self, captured: bool) {
        self.keyboard_captured = captured;
    }

    fn raw(
        input: &InputState,
        source: InputSource,
        motion: &Motion,
        vr: Option<&crate::vr::VrFrameInput>,
        touch: Option<&Vec3>,
        seat: Seat,
    ) -> Vec3 {
        if !seat.reads(source) {
            return Vec3::ZERO;
        }
        let pad = seat.pad;
        if let Some(value) = vr_raw(vr, source) {
            return value.0;
        }
        if let InputSource::Touch(_) = source {
            return touch.copied().unwrap_or_default();
        }
        let pads = input.gamepads();
        let button = |down: bool| if down { Vec3::X } else { Vec3::ZERO };
        match source {
            InputSource::Key(code) => button(input.is_key_down(code)),
            InputSource::MouseButton(kind) => button(input.buttons_down().contains(&kind)),
            InputSource::MouseMove => motion.mouse.extend(0.0),
            InputSource::MouseWheel => Vec3::new(motion.wheel, 0.0, 0.0),
            InputSource::TouchDrag => motion.drag.extend(0.0),
            InputSource::TouchPinch => Vec3::new(motion.pinch, 0.0, 0.0),
            InputSource::GamepadButton(code) => {
                button(pads.is_down(pad, code) || (seat.any_pad && input.is_key_down(code)))
            }
            InputSource::GamepadStick(stick) => {
                let code = match stick {
                    Stick::Left => crate::input::THUMBSTICK1,
                    Stick::Right => crate::input::THUMBSTICK2,
                };
                pads.axis(pad, pads.mapped(code)).truncate().extend(0.0)
            }
            InputSource::GamepadTrigger(stick) => {
                let code = match stick {
                    Stick::Left => crate::input::BUTTON_L2,
                    Stick::Right => crate::input::BUTTON_R2,
                };
                Vec3::new(pads.axis(pad, pads.mapped(code)).z, 0.0, 0.0)
            }
            InputSource::Vr(..) | InputSource::VrHead | InputSource::Touch(_) => Vec3::ZERO,
        }
    }

    pub fn step(&mut self, input: &mut InputState, dt: f32) {
        self.step_with(input, None, dt);
    }

    pub fn step_with(
        &mut self,
        input: &mut InputState,
        vr: Option<&crate::vr::VrFrameInput>,
        dt: f32,
    ) {
        let mut actions = std::mem::take(input.actions_mut());
        self.step_into(input, &mut actions, vr, dt);
        *input.actions_mut() = actions;
    }

    pub fn step_into(
        &mut self,
        input: &InputState,
        actions: &mut crate::input::ActionStates,
        vr: Option<&crate::vr::VrFrameInput>,
        dt: f32,
    ) {
        let seat = self.seat;
        self.clock += dt;
        let motion = Motion::of(input, &mut self.records_cursor);
        let contexts: Vec<String> = self
            .active_contexts()
            .into_iter()
            .map(str::to_owned)
            .collect();
        let Self {
            assets,
            mappings: runtimes,
            touch,
            triggered_at,
            clock,
            keyboard_captured,
            ..
        } = self;
        let mut consumed: HashSet<InputSource> = HashSet::new();
        let mut values: HashMap<String, (Vec3, ActionPhase)> = HashMap::new();
        let mut rotations: HashMap<String, glam::Quat> = HashMap::new();
        let mut chords: Vec<(String, String, ActionPhase)> = Vec::new();
        for context_name in &contexts {
            let Some(context) = assets.contexts.get(context_name) else {
                continue;
            };
            let mut mapped: Vec<InputSource> = Vec::new();
            for (index, mapping) in context.mappings.iter().enumerate() {
                let key = (context_name.clone(), index);
                let raw = Self::raw(input, mapping.source, &motion, vr, touch.get(&key), seat);
                if consumed.contains(&mapping.source)
                    || (*keyboard_captured && mapping.source.keyboard())
                {
                    runtimes.insert(key, MappingRuntime::unheard(raw));
                    continue;
                }
                if let Some((_, rotation)) = vr_raw(vr, mapping.source)
                    && raw.length_squared() > ACTUATED
                {
                    rotations.entry(mapping.action.clone()).or_insert(rotation);
                }
                let runtime = runtimes.entry(key).or_default();
                let value = apply_modifiers(raw, &mapping.modifiers, runtime, dt);
                let actuated = value.length_squared() > ACTUATED && raw.length_squared() > ACTUATED;
                let phase = evaluate_triggers(
                    &mapping.triggers,
                    actuated,
                    runtime,
                    dt,
                    triggered_at,
                    *clock,
                    &mut chords,
                    &mapping.action,
                );
                if actuated {
                    mapped.push(mapping.source);
                }
                let entry = values
                    .entry(mapping.action.clone())
                    .or_insert((Vec3::ZERO, ActionPhase::None));
                for axis in 0..3 {
                    if value[axis].abs() > entry.0[axis].abs() {
                        entry.0[axis] = value[axis];
                    }
                }
                entry.1 = best(entry.1, phase);
            }
            if context.consume {
                consumed.extend(mapped);
            }
        }
        for (action, chord, phase) in chords {
            let chord_triggered = values
                .get(&chord)
                .is_some_and(|(_, phase)| *phase == ActionPhase::Triggered);
            if let Some(entry) = values.get_mut(&action)
                && !chord_triggered
                && phase == ActionPhase::Triggered
            {
                entry.1 = ActionPhase::Ongoing;
            }
        }
        for (name, &ActionDef { kind, look, .. }) in &self.assets.actions {
            let (mut raw, phase) = values.remove(name).unwrap_or_default();
            if look {
                let turn = self.look.sensitivity;
                raw *= Vec3::new(turn, if self.look.invert_y { -turn } else { turn }, turn);
            }
            let mut value = ActionValue::of(match kind {
                ActionKind::Button => Vec3::new(
                    if raw.length_squared() > 1e-6 {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                ),
                ActionKind::Axis1 => Vec3::new(raw.x, 0.0, 0.0),
                ActionKind::Vector2 => Vec3::new(raw.x, raw.y, 0.0),
                ActionKind::Vector3 | ActionKind::Pose => raw,
            });
            if kind == ActionKind::Pose {
                value.rotation = rotations.remove(name).unwrap_or(glam::Quat::IDENTITY);
            }
            let before = actions.get(name).copied().unwrap_or_default();
            let mut state = ActionState {
                value,
                phase,
                elapsed: if phase == ActionPhase::None {
                    0.0
                } else {
                    before.elapsed + dt
                },
                triggered_for: if phase == ActionPhase::Triggered {
                    before.triggered_for + dt
                } else {
                    0.0
                },
            };
            if before.phase == ActionPhase::None && phase != ActionPhase::None {
                state.elapsed = 0.0;
            }
            let mut fire = |kind: ActionEventKind| {
                actions.push_event(ActionEvent {
                    action: name.clone(),
                    kind,
                    value,
                });
            };
            use ActionPhase as P;
            match (before.phase, phase) {
                (P::None, P::Ongoing) => {
                    fire(ActionEventKind::Started);
                    fire(ActionEventKind::Ongoing);
                }
                (P::None, P::Triggered) => {
                    fire(ActionEventKind::Started);
                    fire(ActionEventKind::Triggered);
                }
                (P::Ongoing, P::Ongoing) | (P::Triggered, P::Ongoing) => {
                    fire(ActionEventKind::Ongoing)
                }
                (P::Ongoing, P::Triggered) | (P::Triggered, P::Triggered) => {
                    fire(ActionEventKind::Triggered)
                }
                (P::Triggered, P::None) => fire(ActionEventKind::Completed),
                (P::Ongoing, P::None) => fire(ActionEventKind::Canceled),
                (P::None, P::None) => {}
            }
            if phase == ActionPhase::Triggered {
                self.triggered_at.insert(name.clone(), self.clock);
            }
            actions.set(name, state);
        }
    }
}

fn vr_raw(vr: Option<&crate::vr::VrFrameInput>, source: InputSource) -> Option<(Vec3, glam::Quat)> {
    use crate::vr::VrButton;
    let none = Some((Vec3::ZERO, glam::Quat::IDENTITY));
    let vector = |value: Vec3| Some((value, glam::Quat::IDENTITY));
    match source {
        InputSource::VrHead => match vr.and_then(|frame| frame.head) {
            Some((position, rotation)) => Some((
                if position == Vec3::ZERO {
                    Vec3::splat(1e-3)
                } else {
                    position
                },
                rotation,
            )),
            None => none,
        },
        InputSource::Vr(stick, input) => {
            let Some(hand) = vr
                .map(|frame| &frame.hands[usize::from(stick == Stick::Right)])
                .filter(|hand| hand.connected)
            else {
                return none;
            };
            let button = |button: VrButton| {
                vector(Vec3::new(
                    if hand.pressed & button.bit() != 0 {
                        1.0
                    } else {
                        0.0
                    },
                    0.0,
                    0.0,
                ))
            };
            let pose = |pose: Option<(Vec3, glam::Quat)>| match pose {
                Some((position, rotation)) => Some((
                    if position == Vec3::ZERO {
                        Vec3::splat(1e-3)
                    } else {
                        position
                    },
                    rotation,
                )),
                None => none,
            };
            match input {
                VrInput::Trigger => vector(Vec3::new(hand.trigger, 0.0, 0.0)),
                VrInput::Grip => vector(Vec3::new(hand.grip_value, 0.0, 0.0)),
                VrInput::Stick => vector(hand.thumbstick.extend(0.0)),
                VrInput::Trackpad => vector(hand.trackpad.extend(0.0)),
                VrInput::Primary => button(VrButton::Primary),
                VrInput::Secondary => button(VrButton::Secondary),
                VrInput::Menu => button(VrButton::Menu),
                VrInput::StickPress => button(VrButton::Thumbstick),
                VrInput::TrackpadPress => button(VrButton::Trackpad),
                VrInput::Pose => pose(hand.grip),
                VrInput::Aim => pose(hand.aim),
            }
        }
        _ => None,
    }
}

#[derive(Default)]
struct Motion {
    mouse: Vec2,
    wheel: f32,
    drag: Vec2,
    pinch: f32,
}

impl Motion {
    fn of(input: &InputState, cursor: &mut Option<u64>) -> Self {
        static KINDS: std::sync::OnceLock<(u32, u32)> = std::sync::OnceLock::new();
        let (movement, wheel_kind) = *KINDS.get_or_init(|| {
            (
                crate::enums::enum_item_value("UserInputType", "MouseMovement").unwrap_or(u32::MAX),
                crate::enums::enum_item_value("UserInputType", "MouseWheel").unwrap_or(u32::MAX),
            )
        });
        let mut mouse = Vec2::ZERO;
        let mut wheel = 0.0;
        let (mut drag, mut pinch) = (Vec2::ZERO, 0.0);
        let records = input.records();
        let from = cursor.replace(records.end()).unwrap_or(records.end());
        for record in records.since(from) {
            match record {
                InputRecord::Input {
                    event,
                    processed: false,
                } => {
                    if event.input_type == movement {
                        mouse += event.delta.truncate();
                    } else if event.input_type == wheel_kind {
                        wheel += event.position.z;
                    }
                }
                InputRecord::Gesture {
                    drag: dragged,
                    pinch: pinched,
                } => {
                    drag += *dragged;
                    pinch += *pinched;
                }
                _ => {}
            }
        }
        Self {
            mouse,
            wheel,
            drag,
            pinch,
        }
    }
}

fn best(a: ActionPhase, b: ActionPhase) -> ActionPhase {
    use ActionPhase as P;
    match (a, b) {
        (P::Triggered, _) | (_, P::Triggered) => P::Triggered,
        (P::Ongoing, _) | (_, P::Ongoing) => P::Ongoing,
        _ => P::None,
    }
}

fn apply_modifiers(
    raw: Vec3,
    modifiers: &[Modifier],
    runtime: &mut MappingRuntime,
    dt: f32,
) -> Vec3 {
    let mut value = raw;
    for modifier in modifiers {
        value = match *modifier {
            Modifier::DeadZone {
                lower,
                upper,
                radial,
            } => {
                let rescale = |magnitude: f32| {
                    if magnitude <= lower {
                        0.0
                    } else {
                        ((magnitude - lower) / (upper - lower).max(1e-4)).min(1.0)
                    }
                };
                if radial {
                    let length = value.length();
                    if length <= 1e-6 {
                        Vec3::ZERO
                    } else {
                        value / length * rescale(length)
                    }
                } else {
                    Vec3::new(
                        value.x.signum() * rescale(value.x.abs()),
                        value.y.signum() * rescale(value.y.abs()),
                        value.z.signum() * rescale(value.z.abs()),
                    )
                }
            }
            Modifier::Negate { x, y, z } => Vec3::new(
                if x { -value.x } else { value.x },
                if y { -value.y } else { value.y },
                if z { -value.z } else { value.z },
            ),
            Modifier::Swizzle(order) => {
                Vec3::new(value[order[0]], value[order[1]], value[order[2]])
            }
            Modifier::Scale(by) => value * by,
            Modifier::Smoothing(seconds) => {
                let blend = if seconds <= 0.0 {
                    1.0
                } else {
                    (dt / seconds).min(1.0)
                };
                runtime.smoothed += (value - runtime.smoothed) * blend;
                runtime.smoothed
            }
            Modifier::PerSecond => value * dt,
            Modifier::Curve(exponent) => Vec3::new(
                value.x.signum() * value.x.abs().powf(exponent),
                value.y.signum() * value.y.abs().powf(exponent),
                value.z.signum() * value.z.abs().powf(exponent),
            ),
        };
    }
    value
}

#[allow(clippy::too_many_arguments)]
fn evaluate_triggers(
    triggers: &[Trigger],
    actuated: bool,
    runtime: &mut MappingRuntime,
    dt: f32,
    triggered_at: &HashMap<String, f32>,
    clock: f32,
    chords: &mut Vec<(String, String, ActionPhase)>,
    action: &str,
) -> ActionPhase {
    runtime.carried &= actuated;
    let carried = runtime.carried;
    let was = runtime.was_actuated;
    let held_for = runtime.actuated_for;
    if actuated && !carried {
        runtime.actuated_for += dt;
    } else {
        runtime.actuated_for = 0.0;
        runtime.pulses = 0;
        runtime.fired = false;
    }
    runtime.was_actuated = actuated && !carried;
    if triggers.is_empty() {
        return if actuated {
            ActionPhase::Triggered
        } else {
            ActionPhase::None
        };
    }
    let mut phase = ActionPhase::None;
    for trigger in triggers {
        let this = match trigger {
            trigger if carried && !matches!(trigger, Trigger::Down | Trigger::Chord(_)) => {
                ActionPhase::None
            }
            Trigger::Pressed => {
                if actuated && !was {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Released => {
                if !actuated && was {
                    ActionPhase::Triggered
                } else if actuated {
                    ActionPhase::Ongoing
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Down => {
                if actuated {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Hold { seconds, once } => {
                if !actuated {
                    ActionPhase::None
                } else if runtime.actuated_for >= *seconds && !(runtime.fired && *once) {
                    runtime.fired = true;
                    ActionPhase::Triggered
                } else if runtime.fired && *once {
                    ActionPhase::None
                } else {
                    ActionPhase::Ongoing
                }
            }
            Trigger::HoldAndRelease { seconds } => {
                if actuated {
                    ActionPhase::Ongoing
                } else if was && held_for >= *seconds {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Tap { seconds } => {
                if actuated {
                    if runtime.actuated_for <= *seconds {
                        ActionPhase::Ongoing
                    } else {
                        ActionPhase::None
                    }
                } else if was && held_for <= *seconds {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Pulse { interval, limit } => {
                if !actuated {
                    ActionPhase::None
                } else {
                    let due = (runtime.actuated_for / interval.max(1e-3)).floor() as u32 + 1;
                    if due > runtime.pulses && (*limit == 0 || runtime.pulses < *limit) {
                        runtime.pulses = due;
                        ActionPhase::Triggered
                    } else {
                        ActionPhase::Ongoing
                    }
                }
            }
            Trigger::Chord(chord) => {
                chords.push((
                    action.to_owned(),
                    chord.clone(),
                    if actuated {
                        ActionPhase::Triggered
                    } else {
                        ActionPhase::None
                    },
                ));
                if actuated {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
            Trigger::Combo { steps, within } => {
                let mut last: Option<f32> = None;
                let mut ok = !steps.is_empty();
                for step in steps {
                    match triggered_at.get(step) {
                        Some(at)
                            if last
                                .is_none_or(|before| *at >= before && *at - before <= *within) =>
                        {
                            last = Some(*at);
                        }
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok && actuated && !was && last.is_some_and(|at| clock - at <= *within) {
                    ActionPhase::Triggered
                } else {
                    ActionPhase::None
                }
            }
        };
        phase = best(phase, this);
    }
    phase
}

pub const ENGINE_INPUT: &str = r#"{
    "actions": {
        "UI:Left": { "type": "Button" }, "UI:Right": { "type": "Button" },
        "UI:Up": { "type": "Button" }, "UI:Down": { "type": "Button" },
        "UI:Accept": { "type": "Button" }, "UI:Back": { "type": "Button" }
    },
    "contexts": {
        "UI": { "default": true, "priority": 1000, "mappings": [
            { "action": "UI:Left", "input": "Gamepad.DPadLeft", "triggers": ["Pressed"] },
            { "action": "UI:Right", "input": "Gamepad.DPadRight", "triggers": ["Pressed"] },
            { "action": "UI:Up", "input": "Gamepad.DPadUp", "triggers": ["Pressed"] },
            { "action": "UI:Down", "input": "Gamepad.DPadDown", "triggers": ["Pressed"] },
            { "action": "UI:Accept", "input": "Key.Return", "triggers": ["Pressed"] },
            { "action": "UI:Accept", "input": "Gamepad.ButtonA", "triggers": ["Pressed"] },
            { "action": "UI:Back", "input": "Gamepad.ButtonB", "triggers": ["Pressed"] }
        ] }
    }
}"#;

impl InputAssets {
    pub fn engine() -> Self {
        Self::from_json(ENGINE_INPUT, None, "the engine's input").expect("the engine's input reads")
    }
}

pub type UserBindings = BTreeMap<String, BTreeMap<Device, InputSource>>;

pub const USER_BINDINGS_SETTING: &str = "inputBindings";

pub fn user_bindings_to_json(user: &UserBindings) -> String {
    let object: serde_json::Map<String, Json> = user
        .iter()
        .map(|(binding, by_device)| {
            let devices: serde_json::Map<String, Json> = by_device
                .iter()
                .map(|(device, source)| (device.key().to_owned(), Json::String(source.name())))
                .collect();
            (binding.clone(), Json::Object(devices))
        })
        .collect();
    Json::Object(object).to_string()
}

pub fn user_bindings_from_json(text: &str) -> UserBindings {
    let Ok(Json::Object(object)) = serde_json::from_str::<Json>(text) else {
        return UserBindings::new();
    };
    object
        .into_iter()
        .filter_map(|(binding, devices)| {
            let by_device: BTreeMap<Device, InputSource> = devices
                .as_object()?
                .iter()
                .filter_map(|(device, source)| {
                    let device = Device::from_key(device)?;
                    let source = InputSource::parse(source.as_str()?)?;
                    (source.device() == device && source.rebindable()).then_some((device, source))
                })
                .collect();
            (!by_device.is_empty()).then_some((binding, by_device))
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct BindingSlot {
    pub binding: String,
    pub action: String,
    pub device: Device,
    pub source: InputSource,
    pub default: InputSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadFamily {
    Xbox,
    PlayStation,
    Switch,
    Generic,
}

impl PadFamily {
    pub fn of_name(name: &str) -> Self {
        let name = name.to_ascii_lowercase();
        let any = |words: &[&str]| words.iter().any(|word| name.contains(word));
        if any(&[
            "playstation",
            "dualshock",
            "dualsense",
            "sony",
            "ps3",
            "ps4",
            "ps5",
        ]) {
            Self::PlayStation
        } else if any(&["nintendo", "switch", "joy-con", "joycon", "pro controller"]) {
            Self::Switch
        } else if any(&["xbox", "microsoft", "xinput", "x-box"]) {
            Self::Xbox
        } else {
            Self::Generic
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Xbox => "xbox",
            Self::PlayStation => "playstation",
            Self::Switch => "switch",
            Self::Generic => "generic",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Glyph {
    pub text: String,
    pub image: String,
}

pub const GLYPH_ICONS: &[&str] = &[
    "glyph/key",
    "glyph/mouse-left",
    "glyph/mouse-right",
    "glyph/mouse-middle",
    "glyph/mouse-move",
    "glyph/mouse-wheel",
    "glyph/dpad-up",
    "glyph/dpad-down",
    "glyph/dpad-left",
    "glyph/dpad-right",
    "glyph/stick-left",
    "glyph/stick-right",
    "glyph/stick-left-press",
    "glyph/stick-right-press",
    "glyph/shoulder-left",
    "glyph/shoulder-right",
    "glyph/trigger-left",
    "glyph/trigger-right",
    "glyph/start",
    "glyph/select",
    "glyph/xbox/a",
    "glyph/xbox/b",
    "glyph/xbox/x",
    "glyph/xbox/y",
    "glyph/playstation/cross",
    "glyph/playstation/circle",
    "glyph/playstation/square",
    "glyph/playstation/triangle",
    "glyph/switch/a",
    "glyph/switch/b",
    "glyph/switch/x",
    "glyph/switch/y",
    "glyph/generic/south",
    "glyph/generic/east",
    "glyph/generic/west",
    "glyph/generic/north",
];

pub fn glyph(source: InputSource, family: PadFamily) -> Glyph {
    let icon = |name: &str| format!("asterune://icon/glyph/{name}");
    let made = |text: &str, name: &str| Glyph {
        text: text.to_owned(),
        image: icon(name),
    };
    let key_label = |code: u32| -> String {
        let name = crate::enums::enum_item_name("KeyCode", code).unwrap_or("?");
        match name {
            "LeftShift" | "RightShift" => "Shift".into(),
            "LeftControl" | "RightControl" => "Ctrl".into(),
            "LeftAlt" | "RightAlt" => "Alt".into(),
            "Return" => "Enter".into(),
            "Escape" => "Esc".into(),
            "Backspace" => "Backspace".into(),
            "Zero" => "0".into(),
            "One" => "1".into(),
            "Two" => "2".into(),
            "Three" => "3".into(),
            "Four" => "4".into(),
            "Five" => "5".into(),
            "Six" => "6".into(),
            "Seven" => "7".into(),
            "Eight" => "8".into(),
            "Nine" => "9".into(),
            other => other.to_owned(),
        }
    };
    let face = |position: usize| -> Glyph {
        let (labels, names): ([&str; 4], [&str; 4]) = match family {
            PadFamily::Xbox => (
                ["A", "B", "X", "Y"],
                ["xbox/a", "xbox/b", "xbox/x", "xbox/y"],
            ),
            PadFamily::PlayStation => (
                ["Cross", "Circle", "Square", "Triangle"],
                [
                    "playstation/cross",
                    "playstation/circle",
                    "playstation/square",
                    "playstation/triangle",
                ],
            ),
            PadFamily::Switch => (
                ["B", "A", "Y", "X"],
                ["switch/b", "switch/a", "switch/y", "switch/x"],
            ),
            PadFamily::Generic => (
                ["South", "East", "West", "North"],
                [
                    "generic/south",
                    "generic/east",
                    "generic/west",
                    "generic/north",
                ],
            ),
        };
        made(labels[position], names[position])
    };
    let sided =
        |left: bool, xbox: [&str; 2], ps: [&str; 2], switch: [&str; 2], name: [&str; 2]| -> Glyph {
            let side = usize::from(!left);
            let labels = match family {
                PadFamily::Xbox | PadFamily::Generic => xbox,
                PadFamily::PlayStation => ps,
                PadFamily::Switch => switch,
            };
            made(labels[side], name[side])
        };
    match source {
        InputSource::Vr(hand, input) => {
            let side = if hand == Stick::Left { "Left" } else { "Right" };
            let lower = if hand == Stick::Left { "left" } else { "right" };
            let (what, picture) = match input {
                VrInput::Trigger => ("Trigger", format!("trigger-{lower}")),
                VrInput::Grip => ("Grip", format!("shoulder-{lower}")),
                VrInput::Stick => ("Stick", format!("stick-{lower}")),
                VrInput::StickPress => ("Stick Press", format!("stick-{lower}-press")),
                VrInput::Trackpad => ("Trackpad", format!("stick-{lower}")),
                VrInput::TrackpadPress => ("Trackpad Press", format!("stick-{lower}-press")),
                VrInput::Primary => ("Primary", "generic/south".to_owned()),
                VrInput::Secondary => ("Secondary", "generic/north".to_owned()),
                VrInput::Menu => ("Menu", "start".to_owned()),
                VrInput::Pose => ("Hand", "generic/south".to_owned()),
                VrInput::Aim => ("Pointer", "generic/south".to_owned()),
            };
            made(&format!("{side} {what}"), &picture)
        }
        InputSource::VrHead => made("Head", "key"),
        InputSource::Touch(_) => made("Touch", "key"),
        InputSource::TouchDrag => made("Drag", "key"),
        InputSource::TouchPinch => made("Pinch", "key"),
        InputSource::Key(code) => made(&key_label(code), "key"),
        InputSource::MouseButton(input) => {
            match crate::enums::enum_item_name("UserInputType", input) {
                Some("MouseButton2") => made("Right Click", "mouse-right"),
                Some("MouseButton3") => made("Middle Click", "mouse-middle"),
                _ => made("Left Click", "mouse-left"),
            }
        }
        InputSource::MouseMove => made("Mouse", "mouse-move"),
        InputSource::MouseWheel => made("Wheel", "mouse-wheel"),
        InputSource::GamepadStick(stick) => sided(
            stick == Stick::Left,
            ["LS", "RS"],
            ["L3", "R3"],
            ["L Stick", "R Stick"],
            ["stick-left", "stick-right"],
        ),
        InputSource::GamepadTrigger(stick) => sided(
            stick == Stick::Left,
            ["LT", "RT"],
            ["L2", "R2"],
            ["ZL", "ZR"],
            ["trigger-left", "trigger-right"],
        ),
        InputSource::GamepadButton(code) => {
            match crate::enums::enum_item_name("KeyCode", code).unwrap_or("") {
                "ButtonA" => face(0),
                "ButtonB" => face(1),
                "ButtonX" => face(2),
                "ButtonY" => face(3),
                "DPadUp" => made("Up", "dpad-up"),
                "DPadDown" => made("Down", "dpad-down"),
                "DPadLeft" => made("Left", "dpad-left"),
                "DPadRight" => made("Right", "dpad-right"),
                "ButtonL1" => sided(
                    true,
                    ["LB", "RB"],
                    ["L1", "R1"],
                    ["L", "R"],
                    ["shoulder-left", "shoulder-right"],
                ),
                "ButtonR1" => sided(
                    false,
                    ["LB", "RB"],
                    ["L1", "R1"],
                    ["L", "R"],
                    ["shoulder-left", "shoulder-right"],
                ),
                "ButtonL2" => sided(
                    true,
                    ["LT", "RT"],
                    ["L2", "R2"],
                    ["ZL", "ZR"],
                    ["trigger-left", "trigger-right"],
                ),
                "ButtonR2" => sided(
                    false,
                    ["LT", "RT"],
                    ["L2", "R2"],
                    ["ZL", "ZR"],
                    ["trigger-left", "trigger-right"],
                ),
                "ButtonL3" => sided(
                    true,
                    ["LS", "RS"],
                    ["L3", "R3"],
                    ["L Stick", "R Stick"],
                    ["stick-left-press", "stick-right-press"],
                ),
                "ButtonR3" => sided(
                    false,
                    ["LS", "RS"],
                    ["L3", "R3"],
                    ["L Stick", "R Stick"],
                    ["stick-left-press", "stick-right-press"],
                ),
                "ButtonStart" => made(
                    match family {
                        PadFamily::Xbox | PadFamily::Generic => "Menu",
                        PadFamily::PlayStation => "Options",
                        PadFamily::Switch => "+",
                    },
                    "start",
                ),
                "ButtonSelect" => made(
                    match family {
                        PadFamily::Xbox | PadFamily::Generic => "View",
                        PadFamily::PlayStation => "Share",
                        PadFamily::Switch => "-",
                    },
                    "select",
                ),
                other => made(other, "key"),
            }
        }
    }
}

impl InputBindings {
    pub fn glyph(&self, action: &str, device: Device, family: PadFamily) -> Option<Glyph> {
        let active = self.active_contexts();
        let mut ordered: Vec<&ContextDef> = active
            .iter()
            .filter_map(|name| self.assets.contexts.get(*name))
            .collect();
        let mut rest: Vec<(&String, &ContextDef)> = self
            .assets
            .contexts
            .iter()
            .filter(|(name, _)| !self.active.contains(*name))
            .collect();
        rest.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then_with(|| a.0.cmp(b.0)));
        ordered.extend(rest.into_iter().map(|(_, context)| context));
        let mappings: Vec<&Mapping> = ordered
            .iter()
            .flat_map(|context| context.mappings.iter())
            .filter(|mapping| mapping.action == action)
            .collect();
        let mapping = mappings
            .iter()
            .find(|mapping| mapping.source.device() == device)
            .or(mappings.first())?;
        if let Some(layout) = &mapping.layout {
            return Some(Glyph {
                text: layout.label.clone(),
                image: layout.image.clone().unwrap_or_default(),
            });
        }
        Some(glyph(mapping.source, family))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rumble {
    pub low: f32,
    pub high: f32,
    pub duration: f32,
    pub hand: Option<usize>,
}

impl Default for Rumble {
    fn default() -> Self {
        Self {
            low: 0.0,
            high: 0.0,
            duration: 0.3,
            hand: None,
        }
    }
}

#[derive(Debug)]
pub struct LocalSeat {
    pub player_id: i64,
    pub bindings: InputBindings,
    pub actions: crate::input::ActionStates,
}

pub const ASTRA_ACTIONS_MODULE: &str = "Shared/Actions.astra";

fn screaming(text: &str) -> String {
    let mut out = String::new();
    let mut previous_lower = false;
    for c in text.chars() {
        if c.is_ascii_uppercase() && previous_lower {
            out.push('_');
        }
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_uppercase());
            previous_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        } else {
            if !out.ends_with('_') && !out.is_empty() {
                out.push('_');
            }
            previous_lower = false;
        }
    }
    let out = out.trim_matches('_').to_owned();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{out}")
    } else {
        out
    }
}

fn grouped(assets: &InputAssets) -> BTreeMap<Option<String>, Vec<(String, String, ActionKind)>> {
    let mut groups: BTreeMap<Option<String>, Vec<(String, String, ActionKind)>> = BTreeMap::new();
    for (name, action) in &assets.actions {
        let (owner, local) = match crate::scene::split_package_key(name) {
            Some((package, local)) => (Some(package.to_owned()), local.to_owned()),
            None => (None, name.clone()),
        };
        groups
            .entry(owner)
            .or_default()
            .push((local, name.clone(), action.kind));
    }
    groups
}

pub fn astra_actions_module(assets: &InputAssets) -> String {
    let mut out = String::from(
        "--!strict\n-- Do not edit, autogenerated.\n\n\
         local Input = game:GetService(\"Input\")\n\n\
         export type InputAction<T> = {\n\
         \tread Name: string,\n\
         \tread Value: T,\n\
         \tread Held: boolean,\n\
         \tread ElapsedTime: number,\n\
         \tread Started: AstScriptSignal<T>,\n\
         \tread Ongoing: AstScriptSignal<T>,\n\
         \tread Triggered: AstScriptSignal<T>,\n\
         \tread Completed: AstScriptSignal<T>,\n\
         \tread Canceled: AstScriptSignal<T>,\n\
         }\n\n\
         local function action<T>(name: string): InputAction<T>\n\
         \treturn (Input:GetAction(name) :: unknown) :: InputAction<T>\n\
         end\n\n\
         return {\n",
    );
    let line = |indent: &str, local: &str, name: &str, kind: ActionKind| {
        format!(
            "{indent}{} = action(\"{name}\") :: InputAction<{}>,\n",
            identifier(local),
            kind.astra_type()
        )
    };
    for (owner, actions) in grouped(assets) {
        match owner {
            None => {
                for (local, name, kind) in actions {
                    out.push_str(&line("\t", &local, &name, kind));
                }
            }
            Some(package) => {
                out.push_str(&format!("\t{} = {{\n", identifier(&package)));
                for (local, name, kind) in actions {
                    out.push_str(&line("\t\t", &local, &name, kind));
                }
                out.push_str("\t},\n");
            }
        }
    }
    out.push_str("}\n");
    out
}

pub fn rust_actions_module(assets: &InputAssets) -> String {
    let mut out = String::from("//! Do not edit, autogenerated.\n\n");
    for (owner, actions) in grouped(assets) {
        let (indent, close) = match &owner {
            None => ("", false),
            Some(package) => {
                out.push_str(&format!(
                    "pub mod {} {{\n",
                    screaming(package).to_ascii_lowercase()
                ));
                ("    ", true)
            }
        };
        for (local, name, kind) in actions {
            out.push_str(&format!(
                "{indent}/// A {} action.\n{indent}pub const {}: &str = {name:?};\n",
                kind.key(),
                screaming(&local)
            ));
        }
        if close {
            out.push_str("}\n");
        }
    }
    out
}

#[cfg(test)]
mod tests;
