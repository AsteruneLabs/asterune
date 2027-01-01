use std::collections::BTreeMap;
use std::marker::PhantomData;
use std::path::Path;

use serde_json::Value as Json;

use crate::layout::assets_module::astra_string;
use crate::reflection::Variant;

pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SettingKind {
    Number { min: f64, max: f64 },
    Integer { min: i64, max: i64 },
    Bool,
    Choice(&'static [&'static str]),
    Vector3,
    Names,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DefaultValue {
    Number(f64),
    Integer(i64),
    Bool(bool),
    Choice(&'static str),
    Vector3([f32; 3]),
    Names(&'static [&'static str]),
}

impl DefaultValue {
    fn value(self) -> Variant {
        match self {
            Self::Number(value) => Variant::Float(value),
            Self::Integer(value) => Variant::Int(value),
            Self::Bool(value) => Variant::Bool(value),
            Self::Choice(value) => Variant::String(value.to_owned()),
            Self::Vector3(value) => Variant::Vector3(value),
            Self::Names(names) => Variant::String(names.join("\n")),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SettingSpec {
    pub id: &'static str,
    pub category: &'static str,
    pub name: &'static str,
    pub kind: SettingKind,
    pub default: DefaultValue,
    pub docs: &'static str,
    pub user: bool,
    pub store: &'static str,
    pub live: bool,
    pub menu: Option<Menu>,
}

impl SettingSpec {
    pub fn astra_type(&self) -> String {
        match self.kind {
            SettingKind::Number { .. } | SettingKind::Integer { .. } => "number".into(),
            SettingKind::Bool => "boolean".into(),
            SettingKind::Choice(words) => words
                .iter()
                .map(|word| format!("\"{word}\""))
                .collect::<Vec<_>>()
                .join(" | "),
            SettingKind::Vector3 => "Vector3".into(),
            SettingKind::Names => "{ string }".into(),
        }
    }

    pub fn accept(&self, value: &Variant) -> Option<Variant> {
        match (self.kind, value) {
            (SettingKind::Number { min, max }, Variant::Float(value)) if value.is_finite() => {
                Some(Variant::Float(value.clamp(min, max)))
            }
            (SettingKind::Number { min, max }, Variant::Int(value)) => {
                Some(Variant::Float((*value as f64).clamp(min, max)))
            }
            (SettingKind::Integer { min, max }, Variant::Int(value)) => {
                Some(Variant::Int((*value).clamp(min, max)))
            }
            (SettingKind::Integer { min, max }, Variant::Float(value))
                if value.is_finite() && value.fract() == 0.0 =>
            {
                Some(Variant::Int((*value as i64).clamp(min, max)))
            }
            (SettingKind::Bool, Variant::Bool(value)) => Some(Variant::Bool(*value)),
            (SettingKind::Choice(words), Variant::String(word)) => words
                .contains(&word.as_str())
                .then(|| Variant::String(word.clone())),
            (SettingKind::Choice(words), Variant::Enum(value)) => {
                let name = crate::enums::enum_item_name(value.enum_name, value.value)?;
                words
                    .contains(&name)
                    .then(|| Variant::String(name.to_owned()))
            }
            (SettingKind::Vector3, Variant::Vector3(value))
                if value.iter().all(|v| v.is_finite()) =>
            {
                Some(Variant::Vector3(*value))
            }
            (SettingKind::Names, Variant::String(text)) => Some(Variant::String(text.clone())),
            _ => None,
        }
    }

    fn read_json(&self, json: &Json) -> Option<Variant> {
        let value = match (self.kind, json) {
            (_, Json::Bool(value)) => Variant::Bool(*value),
            (SettingKind::Integer { .. }, Json::Number(number)) => Variant::Int(
                number
                    .as_i64()
                    .or_else(|| number.as_f64().map(|v| v as i64))?,
            ),
            (_, Json::Number(number)) => Variant::Float(number.as_f64()?),
            (SettingKind::Names, Json::Array(names)) => Variant::String(
                names
                    .iter()
                    .map(|name| name.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?
                    .join("\n"),
            ),
            (_, Json::Array(items)) if items.len() == 3 => {
                let mut out = [0.0f32; 3];
                for (slot, item) in out.iter_mut().zip(items) {
                    *slot = item.as_f64()? as f32;
                }
                Variant::Vector3(out)
            }
            (_, Json::String(text)) => Variant::String(text.clone()),
            _ => return None,
        };
        self.accept(&value)
    }

    pub fn to_json(&self, value: &Variant) -> Json {
        match (self.kind, value) {
            (SettingKind::Names, Variant::String(text)) => Json::Array(
                text.lines()
                    .filter(|line| !line.is_empty())
                    .map(|line| Json::String(line.to_owned()))
                    .collect(),
            ),
            (_, Variant::Float(value)) => {
                serde_json::Number::from_f64(*value).map_or(Json::Null, Json::Number)
            }
            (_, Variant::Int(value)) => Json::from(*value),
            (_, Variant::Bool(value)) => Json::Bool(*value),
            (_, Variant::String(value)) => Json::String(value.clone()),
            (_, Variant::Vector3(value)) => {
                Json::from(value.iter().map(|v| f64::from(*v)).collect::<Vec<_>>())
            }
            _ => Json::Null,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

const fn c(id: &'static str, label: &'static str, hint: &'static str) -> Choice {
    Choice { id, label, hint }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Percent,
    PercentOrOff,
    TwoPlaces,
    DegreesPerSecond,
}

impl Format {
    pub fn show(self, value: f64) -> String {
        match self {
            Self::Percent => format!("{}%", (value * 100.0).round()),
            Self::PercentOrOff if value <= 0.0 => "Off".into(),
            Self::PercentOrOff => format!("{}%", (value * 100.0).round()),
            Self::TwoPlaces => format!("{value:.2}"),
            Self::DegreesPerSecond => format!("{}°/s", value.round()),
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Percent => "percent",
            Self::PercentOrOff => "percentOrOff",
            Self::TwoPlaces => "twoPlaces",
            Self::DegreesPerSecond => "degreesPerSecond",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Control {
    Select(&'static [Choice]),
    Steps(&'static [(f64, &'static str)]),
    Switch,
    Slider {
        min: f64,
        max: f64,
        step: f64,
        format: Format,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wanted {
    Text(&'static str),
    Bool(bool),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    Always,
    When(&'static str, Wanted),
    Unless(&'static str, Wanted),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    pub title: &'static str,
    pub control: Control,
    pub shown: Shown,
    pub group: &'static str,
    pub desktop: bool,
}

const fn menu(title: &'static str, control: Control) -> Menu {
    Menu {
        title,
        control,
        shown: Shown::Always,
        group: "",
        desktop: false,
    }
}

impl Menu {
    const fn desktop(mut self) -> Self {
        self.desktop = true;
        self
    }

    const fn group(mut self, group: &'static str) -> Self {
        self.group = group;
        self
    }

    const fn shown(mut self, shown: Shown) -> Self {
        self.shown = shown;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuAction {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Category {
    pub name: &'static str,
    pub headset: bool,
    pub actions: &'static [MenuAction],
    pub groups: &'static [&'static str],
}

const fn group(name: &'static str) -> Category {
    Category {
        name,
        headset: false,
        actions: &[],
        groups: &[],
    }
}

pub static CATEGORIES: &[Category] = &[
    group("Physics"),
    group("Streaming"),
    group("Network"),
    group("Players"),
    Category {
        groups: &["Display", "Image", "Lighting", "Sky"],
        ..group("Graphics")
    },
    group("Audio"),
    group("Controls"),
    group("Interface"),
    group("Accessibility"),
    Category {
        name: "VR",
        headset: true,
        actions: &[MenuAction {
            id: "recenter",
            title: "Recenter",
            hint: "Set your current position and facing as the center. Holding the system button also recenters.",
        }],
        groups: &[],
    },
];

pub struct Key<T> {
    pub index: usize,
    _value: PhantomData<fn() -> T>,
}

impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Key<T> {}

impl<T> Key<T> {
    pub const fn new(index: usize) -> Self {
        Self {
            index,
            _value: PhantomData,
        }
    }

    pub fn spec(self) -> &'static SettingSpec {
        &SCHEMA[self.index]
    }
}

pub trait SettingType: Sized {
    fn read(value: &Variant) -> Self;
}

impl SettingType for f32 {
    fn read(value: &Variant) -> Self {
        match value {
            Variant::Float(value) => *value as f32,
            Variant::Int(value) => *value as f32,
            _ => 0.0,
        }
    }
}

impl SettingType for i64 {
    fn read(value: &Variant) -> Self {
        match value {
            Variant::Int(value) => *value,
            Variant::Float(value) => *value as i64,
            _ => 0,
        }
    }
}

impl SettingType for bool {
    fn read(value: &Variant) -> Self {
        matches!(value, Variant::Bool(true))
    }
}

impl SettingType for String {
    fn read(value: &Variant) -> Self {
        match value {
            Variant::String(value) => value.clone(),
            _ => String::new(),
        }
    }
}

impl SettingType for glam::Vec3 {
    fn read(value: &Variant) -> Self {
        match value {
            Variant::Vector3(value) => glam::Vec3::from_array(*value),
            _ => glam::Vec3::ZERO,
        }
    }
}

impl SettingType for Vec<String> {
    fn read(value: &Variant) -> Self {
        match value {
            Variant::String(text) => text
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        }
    }
}

macro_rules! schema {
    (
        project {$(
            $key:ident: $ty:ty = $category:literal . $name:literal, $kind:expr, $default:expr,
            [$($flag:ident),*], $docs:literal;
        )*}
        player {$(
            $ukey:ident: $uty:ty = $ucategory:literal . $uname:literal as $store:literal, $ukind:expr,
            $udefault:expr, $udocs:literal, $umenu:expr;
        )*}
    ) => {
        schema!(@keys 0usize; $($key: $ty;)* $($ukey: $uty;)*);
        pub static SCHEMA: &[SettingSpec] = &[$(
            SettingSpec {
                id: concat!($category, ".", $name),
                category: $category,
                name: $name,
                kind: $kind,
                default: $default,
                docs: $docs,
                user: false,
                store: "",
                live: schema!(@has live $($flag)*),
                menu: None,
            },
        )* $(
            SettingSpec {
                id: concat!($ucategory, ".", $uname),
                category: $ucategory,
                name: $uname,
                kind: $ukind,
                default: $udefault,
                docs: $udocs,
                user: true,
                store: $store,
                live: true,
                menu: Some($umenu),
            },
        )*];
    };
    (@keys $index:expr; $key:ident: $ty:ty; $($rest:tt)*) => {
        pub const $key: Key<$ty> = Key::new($index);
        schema!(@keys $index + 1; $($rest)*);
    };
    (@keys $index:expr;) => {};
    (@has $want:ident) => { false };
    (@has live live $($rest:ident)*) => { true };
    (@has $want:ident $other:ident $($rest:ident)*) => { schema!(@has $want $($rest)*) };
}

use Control as M;
use DefaultValue as D;
use SettingKind as K;

const NO_NAMES: &[&str] = &[];

schema! {
    project {
        PHYSICS_GRAVITY: f32 = "Physics"."Gravity", K::Number { min: 0.0, max: 1000.0 },
            D::Number(crate::units::STANDARD_GRAVITY as f64), [live],
            "How strongly things fall, in meters per second squared.";
        PHYSICS_GRAVITY_DIRECTION: glam::Vec3 = "Physics"."GravityDirection", K::Vector3,
            D::Vector3([0.0, -1.0, 0.0]), [live],
            "Which way things fall (kept a unit vector).";
        PHYSICS_ALLOW_SLEEP: bool = "Physics"."AllowSleep", K::Bool, D::Bool(true), [],
            "Whether bodies at rest stop being simulated until something wakes them.";
        PHYSICS_WATER_VISCOSITY: f32 = "Physics"."WaterViscosity", K::Number { min: 0.0, max: 100.0 },
            D::Number(1.0), [live],
            "How thick terrain water is to move through.";
        PHYSICS_TOUCHES_USE_COLLISION_GROUPS: bool = "Physics"."TouchesUseCollisionGroups", K::Bool,
            D::Bool(false), [],
            "Whether touch events follow the collision groups.";
        PHYSICS_COLLISION_GROUPS: Vec<String> = "Physics"."CollisionGroups", K::Names, D::Names(NO_NAMES), [],
            "The collision groups the game starts with, beside Default.";
        PHYSICS_APART: Vec<String> = "Physics"."Apart", K::Names, D::Names(NO_NAMES), [],
            "Pairs of collision groups that do not collide, each `A:B`.";
        PHYSICS_GLOBAL_WIND: glam::Vec3 = "Physics"."GlobalWind", K::Vector3, D::Vector3([0.0; 3]), [live],
            "The wind everywhere, in meters per second: clouds, grass, particles, and water.";
        STREAMING_ENABLED: bool = "Streaming"."Enabled", K::Bool, D::Bool(false), [live],
            "Whether clients receive only the world around them.";
        STREAMING_MIN_RADIUS: f32 = "Streaming"."MinRadius", K::Number { min: 0.0, max: 100000.0 },
            D::Number(20.0), [live],
            "The radius, in meters, a client always has around it.";
        STREAMING_TARGET_RADIUS: f32 = "Streaming"."TargetRadius", K::Number { min: 0.0, max: 100000.0 },
            D::Number(300.0), [live],
            "The radius, in meters, a client is sent when it can take it.";
        NETWORK_TRANSPORT: String = "Network"."Transport", K::Choice(&["Auto", "DirectUDP"]),
            D::Choice("Auto"), [],
            "How clients reach the server: Auto (the relay when direct fails) or DirectUDP.";
        NETWORK_REPLICATION_RATE: i64 = "Network"."ReplicationRate", K::Integer { min: 1, max: 120 },
            D::Integer(20), [],
            "How many times a second the server sends what changed.";
        NETWORK_JOIN_IN_PROGRESS: bool = "Network"."JoinInProgress", K::Bool, D::Bool(true), [live],
            "Whether players can join a session that has started.";
        NETWORK_CONNECTION_TIMEOUT: f32 = "Network"."ConnectionTimeout", K::Number { min: 1.0, max: 600.0 },
            D::Number(10.0), [],
            "Seconds of silence before a peer counts as gone.";
        NETWORK_KEEPALIVE_INTERVAL: f32 = "Network"."KeepaliveInterval", K::Number { min: 0.1, max: 60.0 },
            D::Number(1.0), [],
            "Seconds between keepalives on an otherwise silent connection.";
        NETWORK_BANDWIDTH_BUDGET: i64 = "Network"."BandwidthBudget", K::Integer { min: 0, max: 100_000_000 },
            D::Integer(0), [live],
            "Each player's send budget in bytes a second; 0 has none.";
        PLAYERS_MAX_PLAYERS: i64 = "Players"."MaxPlayers", K::Integer { min: 1, max: 700 },
            D::Integer(16), [],
            "How many players a session holds.";
        AUDIO_DOPPLER_SCALE: f32 = "Audio"."DopplerScale", K::Number { min: 0.0, max: 10.0 },
            D::Number(1.0), [live],
            "How strongly moving sounds change pitch.";
        AUDIO_DISTANCE_FACTOR: f32 = "Audio"."DistanceFactor", K::Number { min: 0.01, max: 100.0 },
            D::Number(1.0), [live],
            "How many meters count as one for sound falling off with distance.";
        AUDIO_ROLLOFF_SCALE: f32 = "Audio"."RolloffScale", K::Number { min: 0.0, max: 10.0 },
            D::Number(1.0), [live],
            "How fast sounds fall off with distance.";
        AUDIO_AMBIENT_REVERB: String = "Audio"."AmbientReverb", K::Choice(REVERBS),
            D::Choice("NoReverb"), [live],
            "The echo everywhere a Volume does not set one.";
    }
    player {
        GRAPHICS_QUALITY: String = "Graphics"."Quality" as "quality",
            K::Choice(&["low", "medium", "high", "ultra"]), D::Choice("ultra"),
            "How much detail the world is drawn with (a phone starts at Balanced).",
            menu("Quality preset", M::Select(&[
                c("low", "Performance", "Flat clouds, no bloom or volumetric fog, and a lower resolution."),
                c("medium", "Balanced", "Volumetric clouds and fog, bloom, motion blur and surface relief."),
                c("high", "Quality", "Adds soft shadows, ambient occlusion, sharper reflections and particles that collide."),
                c("ultra", "Ultra", "The finest clouds, shadows and reflections, and full detail further away."),
            ]));
        GRAPHICS_ANTI_ALIASING: String = "Graphics"."AntiAliasing" as "antiAliasing",
            K::Choice(&["auto", "taa", "msaa_taa", "msaa", "smaa_t2x", "smaa", "fxaa", "off"]),
            D::Choice("auto"), "How the edges of everything are smoothed.",
            menu("Anti-aliasing", M::Select(&[
                c("auto", "Automatic", "Whatever the quality preset chooses."),
                c("taa", "Temporal (TAA)", "The smoothest: edges, wires, glints and texture."),
                c("msaa_taa", "Multisample + Temporal", "Smears less than TAA, for more graphics memory."),
                c("msaa", "Multisample (MSAA)", "Sharp, edges only."),
                c("smaa_t2x", "SMAA T2x", "Smears less than TAA; fine detail shimmers more."),
                c("smaa", "SMAA", "Sharper than FXAA, edges only."),
                c("fxaa", "Fast (FXAA)", "The cheapest, for machines that need every frame."),
                c("off", "Off", ""),
            ])).group("Image");
        GRAPHICS_RENDER_SCALE: String = "Graphics"."RenderScale" as "renderScale",
            K::Choice(&["auto", "100", "85", "75", "67", "50"]), D::Choice("auto"),
            "How much of the window's resolution the world is drawn at.",
            menu("Render scale", M::Select(&[
                c("auto", "Automatic", "Native, or three quarters at Performance."),
                c("100", "Native", "Every pixel of the window drawn."),
                c("85", "85%", "Barely different with temporal anti-aliasing."),
                c("75", "75%", ""),
                c("67", "67%", "Under half the pixels. Close to native with TAA."),
                c("50", "50%", "A quarter of the pixels, for more frames."),
            ])).group("Image");
        GRAPHICS_DYNAMIC_RESOLUTION: String = "Graphics"."DynamicResolution" as "dynamicResolution",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Draw at less while the frame rate is low.",
            menu("Dynamic resolution", M::Select(&[
                c("auto", "Automatic", "On at Performance, and at every preset on phones and Macs."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Image");
        GRAPHICS_CLOUD_QUALITY: String = "Graphics"."CloudQuality" as "cloudQuality",
            K::Choice(&["auto", "ultra", "high", "medium", "low", "off"]), D::Choice("auto"),
            "How finely the sky's clouds are drawn.",
            menu("Cloud quality", M::Select(&[
                c("auto", "Automatic", "As the quality preset draws them."),
                c("ultra", "Ultra", "Every pixel marched: the sharpest edges."),
                c("high", "High", "A quarter of the pixels, in finer steps."),
                c("medium", "Medium", "A quarter of the pixels: softer edges."),
                c("low", "Low", "The fewest steps."),
                c("off", "Off", "A flat layer of cloud."),
            ])).group("Sky");
        GRAPHICS_RAY_TRACING: String = "Graphics"."RayTracing" as "rayTracing",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Trace reflections through the scene, on a graphics card that can.",
            menu("Ray-traced reflections", M::Select(&[
                c("auto", "Automatic", "On at Quality and Ultra, where the graphics card can."),
                c("on", "On", "Exact, and a little slower."),
                c("off", "Off", "Faster, but reflects only what is on screen."),
            ])).group("Lighting");
        GRAPHICS_REFLECTION_QUALITY: String = "Graphics"."ReflectionQuality" as "reflectionQuality",
            K::Choice(&["auto", "ultra", "high", "medium", "low"]), D::Choice("auto"),
            "How reflections are found where they are not ray traced.",
            menu("Reflection quality", M::Select(&[
                c("auto", "Automatic", "High at Ultra, Medium at Quality, Low below."),
                c("ultra", "Ultra", "Every pixel traced, and three live mirrors. The slowest."),
                c("high", "High", "A quarter of the pixels a frame, and one live mirror."),
                c("medium", "Medium", "A quarter of the pixels a frame. Probes and the sky fill in the rest."),
                c("low", "Low", "Reflection probes and the sky only: the fastest."),
            ])).group("Lighting");
        GRAPHICS_VSYNC: bool = "Graphics"."VSync" as "vsync", K::Bool, D::Bool(true),
            "Match the display's refresh rate, so nothing tears.",
            menu("Vertical sync", M::Switch).group("Display").desktop();
        GRAPHICS_SHADOWS: String = "Graphics"."Shadows" as "shadows",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Cast shadows from the sun and lights.",
            menu("Shadows", M::Select(&[
                c("auto", "Automatic", "As the quality preset draws them."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Lighting");
        GRAPHICS_AMBIENT_OCCLUSION: String = "Graphics"."AmbientOcclusion" as "ambientOcclusion",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Darken creases and corners where light reaches less.",
            menu("Ambient occlusion", M::Select(&[
                c("auto", "Automatic", "On at Quality and above."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Lighting");
        GRAPHICS_INDIRECT_LIGHT: String = "Graphics"."IndirectLight" as "indirectLight",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Bounce colored light off what is on screen (Realistic lighting).",
            menu("Screen-space indirect light", M::Select(&[
                c("auto", "Automatic", "As the quality preset sets it."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Lighting");
        GRAPHICS_GLOBAL_ILLUMINATION: String = "Graphics"."GlobalIllumination" as "globalIllumination",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Bounce light through the scene around the camera (Realistic lighting).",
            menu("Dynamic global illumination", M::Select(&[
                c("auto", "Automatic", "On at Balanced and above."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Lighting");
        GRAPHICS_VOLUMETRIC_FOG: String = "Graphics"."VolumetricFog" as "volumetricFog",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Draw fog volumes and light shafts through the air.",
            menu("Volumetric fog", M::Select(&[
                c("auto", "Automatic", "On at Balanced and above."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Sky");
        GRAPHICS_GLOW: String = "Graphics"."Glow" as "glow",
            K::Choice(AUTO_ON_OFF), D::Choice("auto"),
            "Bloom around bright and neon surfaces.",
            menu("Glow", M::Select(&[
                c("auto", "Automatic", "On at Balanced and above."),
                c("on", "On", ""),
                c("off", "Off", ""),
            ])).group("Lighting");
        GRAPHICS_MSAA_SAMPLES: String = "Graphics"."MsaaSamples" as "msaaSamples",
            K::Choice(&["auto", "2", "4", "8"]), D::Choice("auto"),
            "Samples a pixel takes when multisampled. A change hitches briefly.",
            menu("Multisample count", M::Select(&[
                c("auto", "Automatic", "As the quality preset sets it."),
                c("2", "2x", ""),
                c("4", "4x", ""),
                c("8", "8x", ""),
            ])).group("Image");
        GRAPHICS_VSYNC_MODE: String = "Graphics"."VSyncMode" as "vsyncMode",
            K::Choice(&["fifo", "adaptive", "mailbox"]), D::Choice("fifo"),
            "How frames wait for the display while vertical sync is on.",
            menu("Vertical sync mode", M::Select(&[
                c("fifo", "Standard", "Every frame waits for its refresh."),
                c("adaptive", "Adaptive", "Shows late frames immediately, tearing instead of stuttering."),
                c("mailbox", "Fast", "Less latency for more work, where the display allows it."),
            ])).group("Display").desktop();
        GRAPHICS_UPSCALER: String = "Graphics"."Upscaler" as "upscaler",
            K::Choice(&["auto", "temporal", "spatial"]), D::Choice("auto"),
            "What scales the world up when it is drawn smaller than the window.",
            menu("Upscaler", M::Select(&[
                c("auto", "Automatic", "The anti-aliasing's own."),
                c("temporal", "Temporal", "With temporal anti-aliasing's history: the sharpest."),
                c("spatial", "Spatial", "One frame at a time, with SMAA in place of TAA."),
            ])).group("Image");
        GRAPHICS_FRAME_CAP: String = "Graphics"."FrameCap" as "frameCap",
            K::Choice(&["30", "60", "120", "144", "240", "none"]), D::Choice("144"),
            "The highest frame rate while vertical sync is off.",
            menu("Frame rate limit", M::Select(&[
                c("30", "30 FPS", ""),
                c("60", "60 FPS", ""),
                c("120", "120 FPS", ""),
                c("144", "144 FPS", ""),
                c("240", "240 FPS", ""),
                c("none", "Unlimited", ""),
            ])).group("Display").shown(Shown::Unless("vsync", Wanted::Bool(true))).desktop();
        AUDIO_VOLUME: f32 = "Audio"."Volume" as "volume", K::Number { min: 0.0, max: 1.0 },
            D::Number(0.8), "Everything the game plays.",
            menu("Volume", M::Slider { min: 0.0, max: 1.0, step: 0.05, format: Format::Percent });
        AUDIO_MUTE_WHEN_UNFOCUSED: bool = "Audio"."MuteWhenUnfocused" as "muteWhenUnfocused", K::Bool,
            D::Bool(true), "Go quiet when the window is behind something else.",
            menu("Mute when unfocused", M::Switch);
        CONTROLS_SENSITIVITY: f32 = "Controls"."Sensitivity" as "sensitivity",
            K::Number { min: 0.05, max: 4.0 }, D::Number(0.5),
            "How far the camera turns for a given movement.",
            menu("Look sensitivity", M::Slider { min: 0.05, max: 2.0, step: 0.05, format: Format::TwoPlaces });
        CONTROLS_INVERT_Y: bool = "Controls"."InvertY" as "invertY", K::Bool, D::Bool(false),
            "Push forward to look down.",
            menu("Invert vertical look", M::Switch);
        INTERFACE_SCALE: f32 = "Interface"."Scale" as "uiScale", K::Number { min: 0.5, max: 2.0 },
            D::Number(1.0), "How large menus, chat and on-screen controls are drawn.",
            menu("Interface size", M::Steps(&[(0.85, "Small"), (1.0, "Standard"), (1.15, "Large"), (1.3, "Larger")]));
        INTERFACE_CHAT_FADE: bool = "Interface"."ChatFade" as "chatFade", K::Bool, D::Bool(true),
            "Hides chat a few seconds after the last message.",
            menu("Fade chat when idle", M::Switch);
        INTERFACE_SHOW_FPS: bool = "Interface"."ShowFps" as "showFps", K::Bool, D::Bool(true),
            "The counter in the top bar.",
            menu("Frame rate readout", M::Switch);
        ACCESSIBILITY_HIGH_CONTRAST: bool = "Accessibility"."HighContrast" as "highContrast", K::Bool,
            D::Bool(false), "Raise the contrast of everything on screen.",
            menu("High contrast", M::Switch);
        ACCESSIBILITY_REDUCE_MOTION: bool = "Accessibility"."ReduceMotion" as "reduceMotion", K::Bool,
            D::Bool(false), "Fewer and gentler animations: menus and pages appear without sliding or fading.",
            menu("Reduce motion", M::Switch);
        ACCESSIBILITY_FOCUS_RING: String = "Accessibility"."FocusRing" as "focusRing",
            K::Choice(&["keyboard", "always"]), D::Choice("keyboard"),
            "When the focus ring is shown.",
            menu("Focus ring", M::Select(&[
                c("keyboard", "With the keyboard", "After Tab, the arrows or a gamepad move it."),
                c("always", "Always", "A click's focus too."),
            ]));
        ACCESSIBILITY_COLOR_MODE: String = "Accessibility"."ColorMode" as "colorMode",
            K::Choice(&["none", "protanopia", "deuteranopia", "tritanopia"]), D::Choice("none"),
            "Shift the palette for color vision deficiency.",
            menu("Color adjustment", M::Select(&[
                c("none", "None", ""),
                c("protanopia", "Protanopia", "Reduced red."),
                c("deuteranopia", "Deuteranopia", "Reduced green."),
                c("tritanopia", "Tritanopia", "Reduced blue."),
            ]));
        VR_LOCOMOTION: String = "VR"."Locomotion" as "vrLocomotion", K::Choice(&["smooth", "teleport"]),
            D::Choice("smooth"), "How the left stick moves you.",
            menu("Movement", M::Select(&[
                c("smooth", "Smooth", "Walk with the stick, like a gamepad."),
                c("teleport", "Teleport", "Aim an arc with the stick and release to teleport. Best for motion comfort."),
            ]));
        VR_DIRECTION: String = "VR"."Direction" as "vrDirection", K::Choice(&["head", "hand"]),
            D::Choice("head"), "Which way is forward when you push the stick.",
            menu("Walk towards", M::Select(&[
                c("head", "Where I look", ""),
                c("hand", "Where my left hand points", "Look around while you walk."),
            ])).shown(Shown::When("vrLocomotion", Wanted::Text("smooth")));
        VR_TURN: String = "VR"."Turn" as "vrTurn", K::Choice(&["snap", "smooth", "off"]),
            D::Choice("snap"), "How the right stick turns you.",
            menu("Turning", M::Select(&[
                c("snap", "Snap", "In steps. The most comfortable."),
                c("smooth", "Smooth", "Turns smoothly, like a gamepad."),
                c("off", "Off", "Turn with your body."),
            ]));
        VR_SNAP_ANGLE: String = "VR"."SnapAngle" as "vrSnapAngle", K::Choice(&["15", "30", "45", "60", "90"]),
            D::Choice("30"), "How far one snap turns you.",
            menu("Snap angle", M::Select(&[
                c("15", "15°", ""),
                c("30", "30°", ""),
                c("45", "45°", ""),
                c("60", "60°", ""),
                c("90", "90°", ""),
            ])).shown(Shown::When("vrTurn", Wanted::Text("snap")));
        VR_TURN_SPEED: f32 = "VR"."TurnSpeed" as "vrTurnSpeed", K::Number { min: 30.0, max: 360.0 },
            D::Number(120.0), "How fast smooth turning goes, in degrees a second.",
            menu("Turn speed", M::Slider { min: 30.0, max: 360.0, step: 15.0, format: Format::DegreesPerSecond })
                .shown(Shown::When("vrTurn", Wanted::Text("smooth")));
        VR_VIGNETTE: f32 = "VR"."Vignette" as "vrVignette", K::Number { min: 0.0, max: 1.0 },
            D::Number(0.5), "Darken the edge of your view while the stick moves or turns you.",
            menu("Comfort vignette", M::Slider { min: 0.0, max: 1.0, step: 0.05, format: Format::PercentOrOff });
        VR_SEATED: bool = "VR"."Seated" as "vrSeated", K::Bool, D::Bool(false),
            "Play sitting down: you are lifted to your avatar's height.",
            menu("Seated", M::Switch);
        VR_HAND: String = "VR"."Hand" as "vrHand", K::Choice(&["right", "left"]), D::Choice("right"),
            "The hand that points at menus.",
            menu("Dominant hand", M::Select(&[c("right", "Right", ""), c("left", "Left", "")]));
        VR_LASER: String = "VR"."Laser" as "vrLaser", K::Choice(&["pointer", "dual", "off"]),
            D::Choice("pointer"), "Point at menus to use them; the trigger clicks.",
            menu("Laser pointer", M::Select(&[
                c("pointer", "Dominant hand", ""),
                c("dual", "Both hands", ""),
                c("off", "Off", ""),
            ]));
        VR_MODELS: bool = "VR"."Models" as "vrModels", K::Bool, D::Bool(true),
            "Show tracked hand models.",
            menu("Show hands", M::Switch);
    }
}

const AUTO_ON_OFF: &[&str] = &["auto", "on", "off"];

const REVERBS: &[&str] = &[
    "NoReverb",
    "GenericReverb",
    "PaddedCell",
    "Room",
    "Bathroom",
    "LivingRoom",
    "StoneRoom",
    "Auditorium",
    "ConcertHall",
    "Cave",
    "Arena",
    "Hangar",
    "CarpettedHallway",
    "Hallway",
    "StoneCorridor",
    "Alley",
    "Forest",
    "City",
    "Mountains",
    "Quarry",
    "Plain",
    "ParkingLot",
    "SewerPipe",
    "UnderWater",
];

pub fn find(id: &str) -> Option<(usize, &'static SettingSpec)> {
    SCHEMA
        .iter()
        .enumerate()
        .find(|(_, spec)| spec.id.eq_ignore_ascii_case(id))
}

pub fn categories() -> Vec<&'static str> {
    CATEGORIES.iter().map(|category| category.name).collect()
}

pub fn category(name: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|category| category.name == name)
}

pub fn in_category(category: &str) -> impl Iterator<Item = (usize, &'static SettingSpec)> {
    SCHEMA
        .iter()
        .enumerate()
        .filter(move |(_, spec)| spec.category == category)
}

pub fn menu_pages(headset: bool) -> impl Iterator<Item = &'static Category> {
    CATEGORIES.iter().filter(move |category| {
        (headset || !category.headset)
            && (!category.actions.is_empty()
                || in_category(category.name).any(|(_, spec)| spec.user))
    })
}

pub fn menu_rows(page: &Category) -> Vec<(&'static SettingSpec, Menu)> {
    let mut rows: Vec<_> = in_category(page.name)
        .filter_map(|(_, spec)| Some((spec, spec.menu?)))
        .collect();
    rows.sort_by_key(|(_, menu)| page.groups.iter().position(|group| *group == menu.group));
    rows
}

pub fn by_store(store: &str) -> Option<(usize, &'static SettingSpec)> {
    SCHEMA
        .iter()
        .enumerate()
        .find(|(_, spec)| spec.user && spec.store == store)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Platform {
    Desktop,
    Mobile,
    Vr,
    Server,
}

impl Platform {
    pub fn key(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
            Self::Vr => "vr",
            Self::Server => "server",
        }
    }

    pub fn current() -> Self {
        if cfg!(any(target_os = "android", target_os = "ios")) {
            Self::Mobile
        } else {
            Self::Desktop
        }
    }
}

pub type Values = BTreeMap<&'static str, Variant>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingProblem {
    pub at: String,
    pub reason: String,
}

fn layer_from_json(json: &Json, problems: &mut Vec<SettingProblem>) -> Values {
    let mut out = Values::new();
    let Json::Object(categories) = json else {
        problems.push(SettingProblem {
            at: String::new(),
            reason: "settings are an object of categories".into(),
        });
        return out;
    };
    for (category, members) in categories {
        if category == "platforms" {
            continue;
        }
        let Json::Object(members) = members else {
            problems.push(SettingProblem {
                at: category.clone(),
                reason: "a category is an object of settings".into(),
            });
            continue;
        };
        for (name, value) in members {
            let at = format!("{category}.{name}");
            let Some((_, spec)) = find(&at) else {
                problems.push(SettingProblem {
                    at,
                    reason: "no such setting".into(),
                });
                continue;
            };
            if spec.user {
                problems.push(SettingProblem {
                    at,
                    reason: "the player's own: it is kept on their device, not in the project"
                        .into(),
                });
                continue;
            }
            match spec.read_json(value) {
                Some(value) => {
                    out.insert(spec.id, value);
                }
                None => problems.push(SettingProblem {
                    at,
                    reason: format!("not a {}", spec.astra_type()),
                }),
            }
        }
    }
    out
}

fn layer_to_json(values: &Values) -> serde_json::Map<String, Json> {
    let mut out = serde_json::Map::new();
    for category in categories() {
        let mut members = serde_json::Map::new();
        for spec in SCHEMA.iter().filter(|spec| spec.category == category) {
            if let Some(value) = values.get(spec.id) {
                members.insert(spec.name.to_owned(), spec.to_json(value));
            }
        }
        if !members.is_empty() {
            out.insert(category.to_owned(), Json::Object(members));
        }
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsLayers {
    pub packages: Vec<(String, Values)>,
    pub project: Values,
    pub platforms: BTreeMap<String, Values>,
    pub user: Values,
}

impl SettingsLayers {
    pub fn from_project_json(text: &str) -> (Self, Vec<SettingProblem>) {
        let mut problems = Vec::new();
        let json: Json = match serde_json::from_str(text) {
            Ok(json) => json,
            Err(error) => {
                problems.push(SettingProblem {
                    at: String::new(),
                    reason: error.to_string(),
                });
                return (Self::default(), problems);
            }
        };
        let project = layer_from_json(&json, &mut problems);
        let mut platforms = BTreeMap::new();
        if let Some(Json::Object(overrides)) = json.get("platforms") {
            for (platform, values) in overrides {
                platforms.insert(platform.clone(), layer_from_json(values, &mut problems));
            }
        }
        (
            Self {
                project,
                platforms,
                ..Self::default()
            },
            problems,
        )
    }

    pub fn package_layer_from_json(text: &str) -> (Values, Vec<SettingProblem>) {
        let mut problems = Vec::new();
        match serde_json::from_str::<Json>(text) {
            Ok(json) => (layer_from_json(&json, &mut problems), problems),
            Err(error) => {
                problems.push(SettingProblem {
                    at: String::new(),
                    reason: error.to_string(),
                });
                (Values::new(), problems)
            }
        }
    }

    pub fn layer_json(values: &Values) -> Json {
        Json::Object(layer_to_json(values))
    }

    pub fn project_json(&self) -> String {
        let mut out = layer_to_json(&self.project);
        let platforms: serde_json::Map<String, Json> = self
            .platforms
            .iter()
            .filter(|(_, values)| !values.is_empty())
            .map(|(platform, values)| (platform.clone(), Json::Object(layer_to_json(values))))
            .collect();
        if !platforms.is_empty() {
            out.insert("platforms".into(), Json::Object(platforms));
        }
        let mut text =
            serde_json::to_string_pretty(&Json::Object(out)).unwrap_or_else(|_| "{}".into());
        text.push('\n');
        text
    }

    pub fn read_project(root: &Path) -> (Self, Vec<SettingProblem>) {
        match asterune_platform::fs::read_to_string(root.join(SETTINGS_FILE)) {
            Ok(text) => Self::from_project_json(&text),
            Err(_) => (Self::default(), Vec::new()),
        }
    }

    pub fn write_project(&self, root: &Path) -> std::io::Result<()> {
        asterune_platform::fs::write(root.join(SETTINGS_FILE), self.project_json())
    }

    pub fn read_client_store(&mut self, store: &Json) {
        self.user = SCHEMA
            .iter()
            .filter(|spec| spec.user)
            .filter_map(|spec| Some((spec.id, spec.read_json(store.get(spec.store)?)?)))
            .collect();
    }

    pub fn resolve(&self, platform: Platform) -> ResolvedSettings {
        let mut values: Vec<Variant> = SCHEMA.iter().map(|spec| spec.default.value()).collect();
        let mut apply = |layer: &Values| {
            for (id, value) in layer {
                if let Some((index, _)) = find(id) {
                    values[index] = value.clone();
                }
            }
        };
        for (_, layer) in &self.packages {
            apply(layer);
        }
        apply(&self.project);
        if let Some(layer) = self.platforms.get(platform.key()) {
            apply(layer);
        }
        apply(&self.user);
        ResolvedSettings { values }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedSettings {
    values: Vec<Variant>,
}

impl Default for ResolvedSettings {
    fn default() -> Self {
        SettingsLayers::default().resolve(Platform::current())
    }
}

impl ResolvedSettings {
    pub fn get<T: SettingType>(&self, key: Key<T>) -> T {
        T::read(&self.values[key.index])
    }

    pub fn value(&self, index: usize) -> &Variant {
        &self.values[index]
    }

    pub fn set(&mut self, index: usize, value: &Variant) -> Result<Variant, String> {
        let spec = SCHEMA.get(index).ok_or("no such setting")?;
        let accepted = spec
            .accept(value)
            .ok_or_else(|| format!("{} takes a {}", spec.id, spec.astra_type()))?;
        self.values[index] = accepted.clone();
        Ok(accepted)
    }
}

pub fn astra_declarations() -> String {
    let mut out = String::new();
    for category in categories() {
        out.push_str(&format!("declare class Settings{category}\n"));
        for spec in SCHEMA.iter().filter(|spec| spec.category == category) {
            out.push_str(&format!("\t{}: {}\n", spec.name, spec.astra_type()));
        }
        out.push_str("end\n\n");
    }
    out.push_str("declare class SettingsCategories\n");
    for category in categories() {
        out.push_str(&format!("\t{category}: Settings{category}\n"));
    }
    out.push_str("end\n");
    out
}

pub const ASTRA_MENU_MODULE: &str = "engine/assets/scripts/core/CoreScripts/SettingsSchema.astra";

fn astra_number(value: f64) -> String {
    value.to_string()
}

fn astra_default(spec: &SettingSpec) -> String {
    match spec.default {
        DefaultValue::Number(value) => astra_number(value),
        DefaultValue::Integer(value) => value.to_string(),
        DefaultValue::Bool(value) => value.to_string(),
        DefaultValue::Choice(value) => astra_string(value),
        DefaultValue::Vector3(value) => {
            format!("vector.create({}, {}, {})", value[0], value[1], value[2])
        }
        DefaultValue::Names(names) => format!(
            "{{ {} }}",
            names
                .iter()
                .map(|name| astra_string(name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

pub fn astra_menu_module() -> String {
    let mut out = String::from(
        "--!strict\n-- Generated from the engine's settings schema (asterune_runtime::project_settings,\n\
         -- the player's settings and their menu rows); its `settings_menu_module_is_current`\n\
         -- test keeps it current (UPDATE_SETTINGS_TYPES=1 rewrites it). Do not edit.\n\n\
         export type Option = { read id: string, read label: string, read hint: string? }\n\
         export type Step = { read value: number, read label: string }\n\
         export type Visible = { read key: string, read value: boolean | string, read equals: boolean }\n\
         export type Row = {\n\
         \tread key: string,\n\
         \tread id: string,\n\
         \tread title: string,\n\
         \tread hint: string,\n\
         \tread kind: \"select\" | \"steps\" | \"switch\" | \"slider\",\n\
         \tread default: boolean | number | string,\n\
         \tread options: { Option }?,\n\
         \tread steps: { Step }?,\n\
         \tread min: number?,\n\
         \tread max: number?,\n\
         \tread step: number?,\n\
         \tread format: (\"percent\" | \"percentOrOff\" | \"twoPlaces\" | \"degreesPerSecond\")?,\n\
         \tread visible: Visible?,\n\
         \tread group: string?,\n\
         \t-- not in a web page, where the browser decides it\n\
         \tread desktop: boolean?,\n\
         }\n\
         export type Action = { read id: string, read title: string, read hint: string }\n\
         export type Page = {\n\
         \tread id: string,\n\
         \tread headset: boolean,\n\
         \tread rows: { Row },\n\
         \tread actions: { Action },\n\
         }\n\n\
         local pages: { Page } = {\n",
    );
    for page in menu_pages(true) {
        out.push_str(&format!(
            "\t{{\n\t\tid = {},\n\t\theadset = {},\n\t\trows = {{\n",
            astra_string(page.name),
            page.headset
        ));
        for (spec, menu) in menu_rows(page) {
            out.push_str("\t\t\t{\n");
            out.push_str(&format!("\t\t\t\tkey = {},\n", astra_string(spec.store)));
            out.push_str(&format!("\t\t\t\tid = {},\n", astra_string(spec.id)));
            out.push_str(&format!("\t\t\t\ttitle = {},\n", astra_string(menu.title)));
            out.push_str(&format!("\t\t\t\thint = {},\n", astra_string(spec.docs)));
            out.push_str(&format!("\t\t\t\tdefault = {},\n", astra_default(spec)));
            match menu.control {
                Control::Select(choices) => {
                    out.push_str("\t\t\t\tkind = \"select\",\n\t\t\t\toptions = {\n");
                    for choice in choices {
                        out.push_str(&format!(
                            "\t\t\t\t\t{{ id = {}, label = {}{} }},\n",
                            astra_string(choice.id),
                            astra_string(choice.label),
                            if choice.hint.is_empty() {
                                String::new()
                            } else {
                                format!(", hint = {}", astra_string(choice.hint))
                            }
                        ));
                    }
                    out.push_str("\t\t\t\t},\n");
                }
                Control::Steps(steps) => {
                    if let SettingKind::Number { min, max } = spec.kind {
                        out.push_str(&format!(
                            "\t\t\t\tmin = {},\n\t\t\t\tmax = {},\n",
                            astra_number(min),
                            astra_number(max)
                        ));
                    }
                    out.push_str("\t\t\t\tkind = \"steps\",\n\t\t\t\tsteps = {\n");
                    for (value, label) in steps {
                        out.push_str(&format!(
                            "\t\t\t\t\t{{ value = {}, label = {} }},\n",
                            astra_number(*value),
                            astra_string(label)
                        ));
                    }
                    out.push_str("\t\t\t\t},\n");
                }
                Control::Switch => out.push_str("\t\t\t\tkind = \"switch\",\n"),
                Control::Slider { min, max, step, format } => out.push_str(&format!(
                    "\t\t\t\tkind = \"slider\",\n\t\t\t\tmin = {},\n\t\t\t\tmax = {},\n\t\t\t\tstep = {},\n\t\t\t\tformat = {},\n",
                    astra_number(min),
                    astra_number(max),
                    astra_number(step),
                    astra_string(format.key())
                )),
            }
            let visible = match menu.shown {
                Shown::Always => None,
                Shown::When(key, wanted) => Some((key, wanted, true)),
                Shown::Unless(key, wanted) => Some((key, wanted, false)),
            };
            if let Some((key, wanted, equals)) = visible {
                let value = match wanted {
                    Wanted::Text(text) => astra_string(text),
                    Wanted::Bool(flag) => flag.to_string(),
                };
                out.push_str(&format!(
                    "\t\t\t\tvisible = {{ key = {}, value = {value}, equals = {equals} }},\n",
                    astra_string(key)
                ));
            }
            if !menu.group.is_empty() {
                out.push_str(&format!("\t\t\t\tgroup = {},\n", astra_string(menu.group)));
            }
            if menu.desktop {
                out.push_str("\t\t\t\tdesktop = true,\n");
            }
            out.push_str("\t\t\t},\n");
        }
        out.push_str("\t\t},\n\t\tactions = {\n");
        for action in page.actions {
            out.push_str(&format!(
                "\t\t\t{{ id = {}, title = {}, hint = {} }},\n",
                astra_string(action.id),
                astra_string(action.title),
                astra_string(action.hint)
            ));
        }
        out.push_str("\t\t},\n\t},\n");
    }
    out.push_str("}\n\nreturn table.freeze({ pages = pages })\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_resolve_in_order_and_files_round_trip() {
        let (mut layers, problems) = SettingsLayers::from_project_json(
            r#"{ "Physics": { "Gravity": 20, "Nope": 1 }, "Audio": { "Volume": 0.5 },
                 "Network": { "ReplicationRate": 30.0, "Transport": "DirectUDP" },
                 "Physics2": 3,
                 "platforms": { "mobile": { "Physics": { "Gravity": 5 } } } }"#,
        );
        let ats: Vec<&str> = problems.iter().map(|problem| problem.at.as_str()).collect();
        assert_eq!(
            ats,
            ["Audio.Volume", "Physics.Nope", "Physics2"],
            "{problems:?}"
        );
        let desktop = layers.resolve(Platform::Desktop);
        assert_eq!(desktop.get(PHYSICS_GRAVITY), 20.0);
        assert_eq!(desktop.get(NETWORK_REPLICATION_RATE), 30);
        assert_eq!(desktop.get(NETWORK_TRANSPORT), "DirectUDP");
        assert_eq!(layers.resolve(Platform::Mobile).get(PHYSICS_GRAVITY), 5.0);
        layers.read_client_store(
            &serde_json::json!({ "volume": 0.25, "gravity": 1, "chatFade": true }),
        );
        assert_eq!(layers.resolve(Platform::Desktop).get(AUDIO_VOLUME), 0.25);
        assert_eq!(layers.resolve(Platform::Desktop).get(PHYSICS_GRAVITY), 20.0);
        let text = layers.project_json();
        let (again, problems) = SettingsLayers::from_project_json(&text);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(again.project, layers.project);
        assert_eq!(again.platforms, layers.platforms);
    }

    #[test]
    fn settings_menu_module_is_current() {
        let path = format!("{}/../../{ASTRA_MENU_MODULE}", env!("CARGO_MANIFEST_DIR"));
        let want = astra_menu_module();
        if asterune_platform::fs::read_to_string(&path).ok().as_deref() == Some(want.as_str()) {
            return;
        }
        if std::env::var_os("UPDATE_SETTINGS_TYPES").is_some() {
            asterune_platform::fs::write(&path, want).expect("write the menu schema");
            return;
        }
        panic!("{ASTRA_MENU_MODULE} is out of date: run this test with UPDATE_SETTINGS_TYPES=1");
    }

    #[test]
    fn settings_schema_is_complete_and_consistent() {
        let mut stores = std::collections::BTreeSet::new();
        for spec in SCHEMA {
            assert!(
                category(spec.category).is_some(),
                "{} has no category",
                spec.id
            );
            assert_eq!(spec.user, spec.menu.is_some(), "{}", spec.id);
            if !spec.user {
                continue;
            }
            assert!(
                stores.insert(spec.store),
                "{} shares its store name",
                spec.id
            );
            let menu = spec.menu.unwrap();
            assert!(
                menu.group.is_empty()
                    || category(spec.category)
                        .unwrap()
                        .groups
                        .contains(&menu.group),
                "{} is in no group of its page",
                spec.id
            );
            match (menu.control, spec.kind) {
                (Control::Select(choices), SettingKind::Choice(words)) => {
                    let ids: Vec<&str> = choices.iter().map(|choice| choice.id).collect();
                    assert_eq!(ids, words, "{}", spec.id);
                }
                (Control::Switch, SettingKind::Bool) => {}
                (
                    Control::Slider { min, max, .. },
                    SettingKind::Number {
                        min: low,
                        max: high,
                    },
                ) => {
                    assert!(min >= low && max <= high, "{}", spec.id);
                }
                (Control::Steps(steps), SettingKind::Number { min, max }) => {
                    assert!(
                        steps.iter().all(|(value, _)| (min..=max).contains(value)),
                        "{}",
                        spec.id
                    );
                }
                (control, kind) => panic!("{}: {control:?} cannot change a {kind:?}", spec.id),
            }
            if let Shown::When(key, _) | Shown::Unless(key, _) = menu.shown {
                assert!(
                    by_store(key).is_some(),
                    "{} shows by {key}, which is no setting",
                    spec.id
                );
            }
        }
        let pages: Vec<&str> = menu_pages(true).map(|page| page.name).collect();
        assert_eq!(
            pages,
            [
                "Graphics",
                "Audio",
                "Controls",
                "Interface",
                "Accessibility",
                "VR"
            ]
        );
        assert!(!menu_pages(false).any(|page| page.name == "VR"));
    }

    #[test]
    fn settings_types_are_current() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../luau-lang/defs/engine-prelude.d.astra"
        );
        let text = asterune_platform::fs::read_to_string(path).expect("prelude");
        let begin = text
            .find("-- settings:begin")
            .expect("settings:begin marker");
        let body = begin + text[begin..].find('\n').expect("marker line") + 1;
        let end = text.find("-- settings:end").expect("settings:end marker");
        let signatures = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../scripting/src/scripting/api_dump/signatures.api"
        );
        let signatures = asterune_platform::fs::read_to_string(signatures).expect("signatures.api");
        for category in categories() {
            let line = format!("Settings.{category}: Settings{category}\n");
            assert!(
                signatures.contains(&line),
                "signatures.api needs `{}`",
                line.trim()
            );
        }
        let want = astra_declarations();
        if text[body..end] == want {
            return;
        }
        if std::env::var_os("UPDATE_SETTINGS_TYPES").is_some() {
            asterune_platform::fs::write(path, format!("{}{want}{}", &text[..body], &text[end..]))
                .expect("write prelude");
            return;
        }
        panic!(
            "the Settings types in engine-prelude.d.astra are out of date: run this test with UPDATE_SETTINGS_TYPES=1"
        );
    }

    #[test]
    fn values_are_checked_by_schema() {
        let mut values = ResolvedSettings::default();
        let gravity = PHYSICS_GRAVITY.index;
        assert_eq!(
            values.set(gravity, &Variant::Float(5000.0)).unwrap(),
            Variant::Float(1000.0)
        );
        assert!(values.set(gravity, &Variant::Bool(true)).is_err());
        assert!(
            values
                .set(
                    NETWORK_TRANSPORT.index,
                    &Variant::String("Carrier pigeon".into())
                )
                .is_err()
        );
        assert_eq!(find("PHYSICS.GRAVITY").unwrap().0, gravity);
        assert!(astra_declarations().contains("\tGravity: number\n"));
        assert!(astra_declarations().contains("\tTransport: \"Auto\" | \"DirectUDP\"\n"));
    }
}
