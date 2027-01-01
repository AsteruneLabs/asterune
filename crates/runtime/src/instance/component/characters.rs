use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::instance::InstanceId;
use crate::world::motor::{MotorTuning, Mover};

#[derive(Clone, Debug, PartialEq)]
pub struct FaceAppearanceComponent {
    pub texture: String,
    pub face: u8,
    pub transparency: f32,
    pub metres_per_tile_u: f32,
    pub metres_per_tile_v: f32,
    pub tiled: bool,
}

impl FaceAppearanceComponent {
    pub fn new(tiled: bool) -> Self {
        Self {
            texture: String::new(),
            face: 5,
            transparency: 0.0,
            metres_per_tile_u: 0.5,
            metres_per_tile_v: 0.5,
            tiled,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MovementComponent {
    #[serde(skip)]
    pub stamp: u64,
    pub enabled: bool,
    pub root: Option<InstanceId>,
    pub auto_rotate: bool,
    pub tuning: MotorTuning,
    pub up_direction: [f32; 3],
    #[serde(skip)]
    pub input: ControllerInput,
    #[serde(skip)]
    pub runtime: ControllerRuntime,
}

#[derive(Clone, Debug, Default)]
pub struct ControllerRuntime {
    pub motor: Option<Box<Mover>>,
    pub root: Option<InstanceId>,
    pub carried: Vec<(InstanceId, Vec3, Quat)>,
    pub topology: u64,
    pub impulse: Vec3,
    pub airtime: f32,
    pub teleport: Option<(Vec3, f32)>,
    pub placed: bool,
    pub custom_input: Vec<(String, asterune_game_protocol::RemoteValue)>,
    pub custom_state: Vec<(String, asterune_game_protocol::RemoteValue)>,
    pub moves: Vec<LayeredMove>,
    pub launch: Option<crate::world::motor::MoveLaunch>,
    pub next_move: u32,
    pub custom_move: Option<crate::world::CustomMove>,
    pub custom_mode: Option<std::sync::Arc<str>>,
    pub goal: Option<crate::world::MovementGoalState>,
    pub next_goal: u32,
    /// How much of the room steps it was given its steps took (walls stop
    /// the rest), since [`crate::world::World::take_room_step_taken`] last
    /// asked: what the headset's origin must not follow again.
    pub room_step_taken: Vec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayeredMove {
    pub id: u32,
    pub name: String,
    pub velocity: Vec3,
    pub mix: MoveMix,
    pub duration: f32,
    pub elapsed: f32,
    pub gravity: bool,
    pub control: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoveMix {
    Override,
    Add,
}

impl MoveMix {
    pub fn name(self) -> &'static str {
        match self {
            Self::Override => "Override",
            Self::Add => "Add",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "Override" => Some(Self::Override),
            "Add" => Some(Self::Add),
            _ => None,
        }
    }
}

pub fn layer_moves(
    moves: &mut Vec<LayeredMove>,
    dt: f32,
) -> (crate::world::motor::MoveLayer, Vec<LayeredMove>) {
    let mut layer = crate::world::motor::MoveLayer::default();
    for active in moves.iter() {
        match active.mix {
            MoveMix::Override => layer.velocity = Some(active.velocity),
            MoveMix::Add => layer.add += active.velocity,
        }
        layer.control = layer.control.min(active.control.clamp(0.0, 1.0));
        layer.gravity &= active.gravity;
    }
    for active in moves.iter_mut() {
        active.elapsed += dt;
    }
    let (ended, kept): (Vec<_>, Vec<_>) = std::mem::take(moves)
        .into_iter()
        .partition(|active| active.elapsed >= active.duration);
    *moves = kept;
    (layer, ended)
}

impl PartialEq for ControllerRuntime {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControllerInput {
    pub direction: Vec3,
    pub camera_relative: bool,
    pub jump: bool,
    pub camera_yaw: Option<f32>,
    pub face_camera: bool,
    pub room_step: Vec3,
}

impl Default for MovementComponent {
    fn default() -> Self {
        Self {
            stamp: 0,
            enabled: true,
            root: None,
            auto_rotate: true,
            tuning: MotorTuning::default(),
            up_direction: [0.0; 3],
            input: ControllerInput::default(),
            runtime: ControllerRuntime::default(),
        }
    }
}

pub struct NumberProperty<T: 'static> {
    pub name: &'static str,
    pub get: fn(&T) -> f32,
    pub set: fn(&mut T, f32),
}

pub struct FlagProperty<T: 'static> {
    pub name: &'static str,
    pub get: fn(&T) -> bool,
    pub set: fn(&mut T, bool),
}

macro_rules! numbers {
    ($ty:ty; $($name:literal => |$v:ident| $get:expr, |$w:ident, $x:ident| $set:expr;)*) => {
        &[$(NumberProperty::<$ty> {
            name: $name,
            get: |$v: &$ty| $get,
            set: |$w: &mut $ty, $x: f32| { $set; },
        }),*]
    };
}

macro_rules! flags {
    ($ty:ty; $($name:literal => |$v:ident| $get:expr, |$w:ident, $x:ident| $set:expr;)*) => {
        &[$(FlagProperty::<$ty> {
            name: $name,
            get: |$v: &$ty| $get,
            set: |$w: &mut $ty, $x: bool| { $set; },
        }),*]
    };
}

pub static CONTROLLER_NUMBERS: &[NumberProperty<MovementComponent>] = numbers![
    MovementComponent;
    "HipHeight" => |c| c.tuning.hip_height, |c, x| c.tuning.hip_height = x;
    "TurnSpeed" => |c| c.tuning.turn_speed, |c, x| c.tuning.turn_speed = x;
    "Mass" => |c| c.tuning.mass, |c, x| c.tuning.mass = x.max(0.0);
    "PushStrength" => |c| c.tuning.push_strength, |c, x| c.tuning.push_strength = x.max(0.0);
];

pub static CONTROLLER_FLAGS: &[FlagProperty<MovementComponent>] = flags![
    MovementComponent;
    "Enabled" => |c| c.enabled, |c, x| c.enabled = x;
    "AutoRotate" => |c| c.auto_rotate, |c, x| c.auto_rotate = x;
];
