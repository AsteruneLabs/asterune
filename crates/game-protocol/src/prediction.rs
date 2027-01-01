use serde::{Deserialize, Serialize};

use crate::{RemoteValue, Vec3};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TickInput {
    pub tick: u32,
    pub direction: [i8; 3],
    pub flags: u8,
    pub camera_yaw: u16,
    pub room_step: [i16; 2],
    pub custom: Vec<(String, RemoteValue)>,
}

impl TickInput {
    pub const JUMP: u8 = 1 << 0;
    pub const RELATIVE: u8 = 1 << 1;
    pub const FACE_CAMERA: u8 = 1 << 2;

    pub fn jump(&self) -> bool {
        self.flags & Self::JUMP != 0
    }

    pub fn relative(&self) -> bool {
        self.flags & Self::RELATIVE != 0
    }

    pub fn face_camera(&self) -> bool {
        self.flags & Self::FACE_CAMERA != 0
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ObjectState {
    pub tick: u32,
    pub position: Vec3,
    pub velocity: [i16; 3],
    pub yaw: u16,
    pub flags: u8,
    pub state: u8,
    pub airtime: u16,
    pub fields: Vec<u8>,
    pub custom: Vec<(String, RemoteValue)>,
}

impl ObjectState {
    pub const GROUNDED: u8 = 1 << 0;

    pub fn grounded(&self) -> bool {
        self.flags & Self::GROUNDED != 0
    }
}

pub fn quantize_direction(direction: [f32; 3]) -> [i8; 3] {
    direction.map(|axis| (axis.clamp(-1.0, 1.0) * 127.0).round() as i8)
}

pub fn dequantize_direction(direction: [i8; 3]) -> [f32; 3] {
    direction.map(|axis| f32::from(axis) / 127.0)
}

pub fn quantize_room_step(step: [f32; 2]) -> [i16; 2] {
    step.map(|axis| {
        if axis.is_finite() {
            (axis.clamp(-2.0, 2.0) * 1000.0).round() as i16
        } else {
            0
        }
    })
}

pub fn dequantize_room_step(step: [i16; 2]) -> [f32; 2] {
    step.map(|axis| f32::from(axis) / 1000.0)
}

pub fn quantize_yaw(yaw: f32) -> u16 {
    let turns = (yaw / std::f32::consts::TAU).rem_euclid(1.0);
    (turns * 65536.0).round() as u32 as u16
}

pub fn dequantize_yaw(yaw: u16) -> f32 {
    let radians = f32::from(yaw) / 65536.0 * std::f32::consts::TAU;
    if radians > std::f32::consts::PI {
        radians - std::f32::consts::TAU
    } else {
        radians
    }
}

pub fn quantize_velocity(velocity: [f32; 3]) -> [i16; 3] {
    velocity.map(|axis| (axis * 100.0).round().clamp(-32767.0, 32767.0) as i16)
}

pub fn dequantize_velocity(velocity: [i16; 3]) -> [f32; 3] {
    velocity.map(|axis| f32::from(axis) / 100.0)
}
