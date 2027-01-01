use std::ops::Mul;

pub use glam::{Quat, Vec2, Vec3};

pub use crate::instance::ColorSequenceKeypointComponent as ColorKeypoint;
pub use crate::instance::NumberRangeComponent as NumberRange;
pub use crate::instance::NumberSequenceKeypointComponent as NumberKeypoint;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ray {
    pub origin: Vec3,
    pub direction: Vec3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub min: Vec2,
    pub max: Vec2,
}

impl Rect {
    #[doc(hidden)]
    pub fn from_array([min_x, min_y, max_x, max_y]: [f32; 4]) -> Self {
        Self {
            min: Vec2::new(min_x, min_y),
            max: Vec2::new(max_x, max_y),
        }
    }

    #[doc(hidden)]
    pub fn to_array(self) -> [f32; 4] {
        [self.min.x, self.min.y, self.max.x, self.max.y]
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Region3 {
    pub min: Vec3,
    pub max: Vec3,
}

pub type NumberSequence = Vec<NumberKeypoint>;
pub type ColorSequence = Vec<ColorKeypoint>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        position: Vec3::ZERO,
        rotation: Quat::IDENTITY,
    };

    pub fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    pub fn from_position(position: Vec3) -> Self {
        Self::new(position, Quat::IDENTITY)
    }

    pub fn rotation_y(angle: f32) -> Self {
        Self::new(Vec3::ZERO, Quat::from_rotation_y(angle))
    }

    pub fn rotation_x(angle: f32) -> Self {
        Self::new(Vec3::ZERO, Quat::from_rotation_x(angle))
    }

    pub fn rotation_z(angle: f32) -> Self {
        Self::new(Vec3::ZERO, Quat::from_rotation_z(angle))
    }

    pub fn looking_at(eye: Vec3, target: Vec3) -> Self {
        let forward = (target - eye).normalize_or_zero();
        if forward == Vec3::ZERO {
            return Self::from_position(eye);
        }
        let right = forward.cross(Vec3::Y).try_normalize().unwrap_or(Vec3::X);
        let up = right.cross(forward);
        let rotation = Quat::from_mat3(&glam::Mat3::from_cols(right, up, -forward));
        Self::new(eye, rotation)
    }

    pub fn inverse(self) -> Self {
        let rotation = self.rotation.inverse();
        Self::new(rotation * -self.position, rotation)
    }

    pub fn point_to_world(self, point: Vec3) -> Vec3 {
        self.position + self.rotation * point
    }

    pub fn point_to_object(self, point: Vec3) -> Vec3 {
        self.rotation.inverse() * (point - self.position)
    }

    pub fn look_vector(self) -> Vec3 {
        self.rotation * Vec3::NEG_Z
    }

    pub fn is_finite(self) -> bool {
        self.position.is_finite() && self.rotation.is_finite()
    }
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Mul for Transform {
    type Output = Transform;

    fn mul(self, other: Transform) -> Transform {
        Transform::new(
            self.point_to_world(other.position),
            (self.rotation * other.rotation).normalize(),
        )
    }
}

impl Mul<Vec3> for Transform {
    type Output = Vec3;

    fn mul(self, point: Vec3) -> Vec3 {
        self.point_to_world(point)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0)
    }

    pub(crate) fn from_linear(linear: [f32; 4]) -> Self {
        let channel =
            |value: f32| f32::from(crate::color::linear_channel_to_srgb_u8(value)) / 255.0;
        Self::new(channel(linear[0]), channel(linear[1]), channel(linear[2]))
    }

    pub fn to_array(self) -> [f32; 3] {
        [self.r, self.g, self.b]
    }

    pub const fn from_array([r, g, b]: [f32; 3]) -> Self {
        Self::new(r, g, b)
    }

    pub fn to_rgb8(self) -> [u8; 3] {
        [self.r, self.g, self.b].map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
    }
}
