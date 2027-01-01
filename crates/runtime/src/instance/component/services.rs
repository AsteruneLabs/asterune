use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::instance::InstanceId;
use crate::physics::DEFAULT_WATER_VISCOSITY;
use crate::world::DEFAULT_GRAVITY;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WorldRecord {
    pub gravity: f32,
    pub touches_use_collision_groups: bool,
    pub streaming_enabled: bool,
    pub streaming_min_radius: f32,
    pub streaming_target_radius: f32,
    pub global_wind: [f32; 3],
    #[serde(default = "down")]
    pub gravity_direction: [f32; 3],
}

fn down() -> [f32; 3] {
    [0.0, -1.0, 0.0]
}

impl Default for WorldRecord {
    fn default() -> Self {
        Self {
            gravity: DEFAULT_GRAVITY,
            touches_use_collision_groups: false,
            streaming_enabled: false,
            streaming_min_radius: 20.0,
            streaming_target_radius: 300.0,
            global_wind: [0.0; 3],
            gravity_direction: down(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CameraComponent {
    pub position: Vec3,
    pub rotation: Quat,
    pub focus_position: Vec3,
    pub focus_rotation: Quat,
    pub field_of_view: f32,
    pub head_locked: bool,
    pub view_distance: f32,
    pub interpolation: Option<CameraInterpolation>,
    pub projection_type: u8,
    pub orthographic_size: f32,
    pub near_clip: f32,
    pub culling_mask: u32,
    pub channel_mask: u32,
    pub default_blend_time: f32,
    pub default_blend_style: u8,
    pub custom_projection: Option<[f32; 16]>,
    pub components: crate::instance::EnvironmentComponents,
}

pub use crate::enums::CAMERA_PROJECTIONS;
pub const DEFAULT_NEAR_CLIP: f32 = 0.014;

fn all_channels() -> u32 {
    u32::MAX
}

fn default_blend_time() -> f32 {
    0.5
}

fn ease_in_out() -> u8 {
    2
}

impl Serialize for CameraComponent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        CameraSerde {
            position: self.position.to_array(),
            rotation: self.rotation.to_array(),
            focus_position: self.focus_position.to_array(),
            focus_rotation: self.focus_rotation.to_array(),
            field_of_view: self.field_of_view,
            head_locked: self.head_locked,
            view_distance: self.view_distance,
            projection_type: self.projection_type,
            orthographic_size: self.orthographic_size,
            near_clip: self.near_clip,
            culling_mask: self.culling_mask,
            channel_mask: self.channel_mask,
            default_blend_time: self.default_blend_time,
            default_blend_style: self.default_blend_style,
            custom_projection: self.custom_projection.map(|m| m.to_vec()),
            components: self.components.clone(),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CameraComponent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = CameraSerde::deserialize(deserializer)?;
        Ok(Self {
            position: Vec3::from_array(value.position),
            rotation: Quat::from_array(value.rotation),
            focus_position: Vec3::from_array(value.focus_position),
            focus_rotation: Quat::from_array(value.focus_rotation),
            field_of_view: value.field_of_view,
            head_locked: value.head_locked,
            view_distance: value.view_distance,
            interpolation: None,
            projection_type: value.projection_type.min(1),
            orthographic_size: value.orthographic_size,
            near_clip: value.near_clip,
            culling_mask: value.culling_mask,
            channel_mask: value.channel_mask,
            default_blend_time: value.default_blend_time,
            default_blend_style: value.default_blend_style,
            custom_projection: value
                .custom_projection
                .and_then(|m| <[f32; 16]>::try_from(m.as_slice()).ok()),
            components: value.components,
        })
    }
}

impl Default for CameraComponent {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 1.5, -3.5),
            rotation: Quat::IDENTITY,
            focus_position: Vec3::ZERO,
            focus_rotation: Quat::IDENTITY,
            field_of_view: 70.0,
            head_locked: true,
            view_distance: DEFAULT_VIEW_DISTANCE,
            interpolation: None,
            projection_type: 0,
            orthographic_size: 14.0,
            near_clip: DEFAULT_NEAR_CLIP,
            culling_mask: u32::MAX,
            channel_mask: u32::MAX,
            default_blend_time: 0.5,
            default_blend_style: 2,
            custom_projection: None,
            components: crate::instance::EnvironmentComponents::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraInterpolation {
    pub start_position: Vec3,
    pub start_rotation: Quat,
    pub start_focus_position: Vec3,
    pub start_focus_rotation: Quat,
    pub end_position: Vec3,
    pub end_rotation: Quat,
    pub end_focus_position: Vec3,
    pub end_focus_rotation: Quat,
    pub elapsed: f32,
    pub duration: f32,
}

#[derive(Serialize, Deserialize)]
struct CameraSerde {
    position: [f32; 3],
    rotation: [f32; 4],
    focus_position: [f32; 3],
    focus_rotation: [f32; 4],
    field_of_view: f32,
    head_locked: bool,
    #[serde(
        default = "default_view_distance",
        skip_serializing_if = "is_default_view_distance"
    )]
    view_distance: f32,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    projection_type: u8,
    #[serde(default = "default_orthographic_size")]
    orthographic_size: f32,
    #[serde(default = "default_near_clip")]
    near_clip: f32,
    #[serde(default = "all_layers")]
    culling_mask: u32,
    #[serde(default = "all_channels")]
    channel_mask: u32,
    #[serde(default = "default_blend_time")]
    default_blend_time: f32,
    #[serde(default = "ease_in_out")]
    default_blend_style: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    custom_projection: Option<Vec<f32>>,
    #[serde(
        default,
        skip_serializing_if = "crate::instance::EnvironmentComponents::is_empty"
    )]
    components: crate::instance::EnvironmentComponents,
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

fn default_orthographic_size() -> f32 {
    14.0
}

fn default_near_clip() -> f32 {
    DEFAULT_NEAR_CLIP
}

fn all_layers() -> u32 {
    u32::MAX
}

pub const DEFAULT_VIEW_DISTANCE: f32 = 2400.0;

pub const VIEW_DISTANCE_RANGE: std::ops::RangeInclusive<f32> = 3.0..=280_000.0;

fn default_view_distance() -> f32 {
    DEFAULT_VIEW_DISTANCE
}

fn is_default_view_distance(value: &f32) -> bool {
    *value == DEFAULT_VIEW_DISTANCE
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettingsComponent {
    pub default_transport: NetworkTransportChoice,
    pub replication_rate: u16,
    pub max_players_default: u16,
    pub join_in_progress: bool,
    pub connection_timeout: f32,
    pub keepalive_interval: f32,
    pub default_bandwidth_budget: u32,
}

impl Default for NetworkSettingsComponent {
    fn default() -> Self {
        Self {
            default_transport: NetworkTransportChoice::Auto,
            replication_rate: 20,
            max_players_default: 16,
            join_in_progress: true,
            connection_timeout: 10.0,
            keepalive_interval: 1.0,
            default_bandwidth_budget: 0,
        }
    }
}

impl NetworkSettingsComponent {
    pub fn from_settings(values: &crate::project_settings::ResolvedSettings) -> Self {
        use crate::project_settings as settings;
        Self {
            default_transport: if values.get(settings::NETWORK_TRANSPORT) == "DirectUDP" {
                NetworkTransportChoice::DirectUdp
            } else {
                NetworkTransportChoice::Auto
            },
            replication_rate: values.get(settings::NETWORK_REPLICATION_RATE) as u16,
            max_players_default: values.get(settings::PLAYERS_MAX_PLAYERS) as u16,
            join_in_progress: values.get(settings::NETWORK_JOIN_IN_PROGRESS),
            connection_timeout: values.get(settings::NETWORK_CONNECTION_TIMEOUT),
            keepalive_interval: values.get(settings::NETWORK_KEEPALIVE_INTERVAL),
            default_bandwidth_budget: values.get(settings::NETWORK_BANDWIDTH_BUDGET) as u32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkTransportChoice {
    #[default]
    Auto,
    DirectUdp,
}

impl NetworkTransportChoice {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::DirectUdp => "DirectUDP",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "directudp" | "direct-udp" | "udp" => Some(Self::DirectUdp),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkMutability {
    BuildTime,
    ServerStartup,
    Runtime,
}

impl NetworkMutability {
    pub const fn key(self) -> &'static str {
        match self {
            Self::BuildTime => "BuildTime",
            Self::ServerStartup => "ServerStartup",
            Self::Runtime => "Runtime",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhysicsSettingsComponent {
    pub allow_sleep: bool,
    pub water_viscosity: f32,
    #[serde(default)]
    pub collision_groups: Vec<String>,
    #[serde(default)]
    pub apart: Vec<[String; 2]>,
    #[serde(default)]
    pub groups_stamp: u64,
}

impl Default for PhysicsSettingsComponent {
    fn default() -> Self {
        Self {
            allow_sleep: true,
            water_viscosity: DEFAULT_WATER_VISCOSITY,
            collision_groups: Vec::new(),
            apart: Vec::new(),
            groups_stamp: 0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TranslationTableComponent {
    pub entries: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
}

impl TranslationTableComponent {
    pub fn lookup(&self, key: &str, locale: &str) -> Option<&str> {
        let values = self.entries.get(key)?;
        if let Some(text) = values.get(locale) {
            return Some(text.as_str());
        }
        let language = locale.split(['-', '_']).next().unwrap_or(locale);
        if language != locale
            && let Some(text) = values.get(language)
        {
            return Some(text.as_str());
        }
        None
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum StatsMetric {
    #[default]
    None,
    InstanceCount,
    PartCount,
    PlayerCount,
    SleepingPartCount,
    LuaHeapBytes,
    ProcessResidentBytes,
    ActiveScriptCount,
    ActiveAnimationCount,
    ActiveTweenCount,
    PendingRequestCount,
    PhysicsStepTimeMs,
    ScriptStepTimeMs,
    StepTimeMs,
    FramesPerSecond,
    AwakePartCount,
    ConstraintCount,
    TaggedInstanceCount,
    ParallelGroupCount,
    ParallelItemCount,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatsItemComponent {
    pub value: f64,
    pub string_value: String,
    #[serde(skip)]
    pub metric: StatsMetric,
}

impl Default for StatsItemComponent {
    fn default() -> Self {
        Self {
            value: 0.0,
            string_value: "0".to_owned(),
            metric: StatsMetric::None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectionServiceComponent {
    pub selected: Vec<InstanceId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiComponent {
    pub screen_resolution: [f32; 2],
    pub gui_inset: [f32; 4],
    pub touch_controls_enabled: bool,
    pub focused_object: Option<InstanceId>,
    pub focus_visible: bool,
    pub screen_reader: bool,
    pub menu_open: bool,
    pub keyboard_navigation: bool,
    pub focus_ring_color: [f32; 3],
    pub focus_ring_thickness: f32,
    pub built_in_enabled: [bool; crate::gui::BUILT_IN_UI_COUNT],
}

impl Default for UiComponent {
    fn default() -> Self {
        Self {
            screen_resolution: DEFAULT_VIEWPORT,
            gui_inset: [0.0; 4],
            touch_controls_enabled: true,
            focused_object: None,
            focus_visible: false,
            screen_reader: false,
            menu_open: false,
            keyboard_navigation: true,
            focus_ring_color: FOCUS_RING_COLOR,
            focus_ring_thickness: 2.0,
            built_in_enabled: [true; crate::gui::BUILT_IN_UI_COUNT],
        }
    }
}

pub const FOCUS_RING_COLOR: [f32; 3] = [0.231, 0.510, 0.965];

pub const DEFAULT_VIEWPORT: [f32; 2] = [1920.0, 1080.0];
