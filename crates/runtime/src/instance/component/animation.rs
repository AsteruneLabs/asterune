use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

use crate::animation::{GraphDef, RetargetProfileDef};
use crate::instance::InstanceId;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimationComponent {
    pub animation_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<InstanceId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyframeSequenceComponent {
    pub looped: bool,
    pub priority: u32,
}

impl Default for KeyframeSequenceComponent {
    fn default() -> Self {
        Self {
            looped: true,
            priority: 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyframeComponent {
    pub time: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoseComponent {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
    pub weight: f32,
    pub mask_weight: f32,
    pub easing_style: u8,
    pub easing_direction: u8,
}

impl Serialize for PoseComponent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PoseSerde {
            position: self.position.to_array(),
            rotation: self.rotation.to_array(),
            scale: (self.scale != Vec3::ONE).then(|| self.scale.to_array()),
            weight: self.weight,
            mask_weight: self.mask_weight,
            easing_style: self.easing_style,
            easing_direction: self.easing_direction,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for PoseComponent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = PoseSerde::deserialize(deserializer)?;
        Ok(Self {
            position: Vec3::from_array(value.position),
            rotation: Quat::from_array(value.rotation),
            scale: value.scale.map_or(Vec3::ONE, Vec3::from_array),
            weight: value.weight,
            mask_weight: value.mask_weight,
            easing_style: value.easing_style,
            easing_direction: value.easing_direction,
        })
    }
}

impl Default for PoseComponent {
    fn default() -> Self {
        Self {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            weight: 1.0,
            mask_weight: 0.0,
            easing_style: 0,
            easing_direction: 0,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PoseSerde {
    position: [f32; 3],
    rotation: [f32; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scale: Option<[f32; 3]>,
    weight: f32,
    mask_weight: f32,
    #[serde(default)]
    easing_style: u8,
    #[serde(default)]
    easing_direction: u8,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationsComponent {
    pub next_clip_id: u32,
    pub clips: BTreeMap<String, InstanceId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationGraphComponent {
    pub graph: std::sync::Arc<GraphDef>,
}

impl Serialize for AnimationGraphComponent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.graph.as_ref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for AnimationGraphComponent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            graph: std::sync::Arc::new(GraphDef::deserialize(deserializer)?),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RetargetProfileComponent {
    pub profile: std::sync::Arc<RetargetProfileDef>,
}

impl Serialize for RetargetProfileComponent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.profile.as_ref().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RetargetProfileComponent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            profile: std::sync::Arc::new(RetargetProfileDef::deserialize(deserializer)?),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeyframeMarkerComponent {
    #[serde(default)]
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum RigControlKind {
    #[default]
    Ik,
    LookAt,
    FootPlacement,
    Spring,
}

impl RigControlKind {
    pub fn of_class(class: crate::instance::ClassId) -> Option<Self> {
        use crate::instance::ClassId;
        match class {
            ClassId::IKControl => Some(Self::Ik),
            ClassId::LookAtControl => Some(Self::LookAt),
            ClassId::FootPlacementControl => Some(Self::FootPlacement),
            ClassId::SpringControl => Some(Self::Spring),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RigControlComponent {
    pub kind: RigControlKind,
    pub enabled: bool,
    pub weight: f32,
    pub priority: i32,
    pub smooth_time: f32,
    pub chain_root: Option<InstanceId>,
    pub end_effector: Option<InstanceId>,
    pub end_effector_offset: Vec3,
    pub chain_length: u32,
    pub target: Option<InstanceId>,
    pub target_position: Vec3,
    pub pole: Option<InstanceId>,
    pub align_rotation: bool,
    pub solver: u8,
    pub axis: Vec3,
    pub max_yaw: f32,
    pub max_pitch: f32,
    pub left_foot: Option<InstanceId>,
    pub right_foot: Option<InstanceId>,
    pub step_height: f32,
    pub align_to_ground: bool,
    pub adjust_pelvis: bool,
    pub stiffness: f32,
    pub damping: f32,
    pub gravity: Vec3,
}

impl Default for RigControlComponent {
    fn default() -> Self {
        Self::new(RigControlKind::Ik)
    }
}

impl RigControlComponent {
    pub fn sanitized(mut self) -> Self {
        let fresh = Self::new(self.kind);
        let finite = |value: f32, fallback: f32| if value.is_finite() { value } else { fallback };
        let vector = |value: Vec3, fallback: Vec3| if value.is_finite() { value } else { fallback };
        self.weight = finite(self.weight, 1.0).clamp(0.0, 1.0);
        self.smooth_time = finite(self.smooth_time, 0.0).clamp(0.0, 10.0);
        self.end_effector_offset = vector(self.end_effector_offset, Vec3::ZERO);
        self.chain_length = self.chain_length.clamp(1, 32);
        self.target_position = vector(self.target_position, Vec3::ZERO);
        self.solver = self.solver.min(3);
        self.axis = vector(self.axis, fresh.axis);
        if self.axis.length_squared() <= 1.0e-8 {
            self.axis = fresh.axis;
        }
        self.max_yaw = finite(self.max_yaw, fresh.max_yaw).clamp(0.0, 180.0);
        self.max_pitch = finite(self.max_pitch, fresh.max_pitch).clamp(0.0, 90.0);
        self.step_height = finite(self.step_height, fresh.step_height).clamp(0.0, 5.0);
        self.stiffness = finite(self.stiffness, fresh.stiffness).clamp(0.0, 10_000.0);
        self.damping = finite(self.damping, fresh.damping).clamp(0.0, 1_000.0);
        self.gravity = vector(self.gravity, fresh.gravity);
        self
    }

    pub fn new(kind: RigControlKind) -> Self {
        Self {
            kind,
            enabled: true,
            weight: 1.0,
            priority: 0,
            smooth_time: 0.0,
            chain_root: None,
            end_effector: None,
            end_effector_offset: Vec3::ZERO,
            chain_length: match kind {
                RigControlKind::Ik => 2,
                RigControlKind::LookAt => 1,
                RigControlKind::FootPlacement => 2,
                RigControlKind::Spring => 1,
            },
            target: None,
            target_position: Vec3::ZERO,
            pole: None,
            align_rotation: false,
            solver: 0,
            axis: Vec3::NEG_Z,
            max_yaw: 75.0,
            max_pitch: 45.0,
            left_foot: None,
            right_foot: None,
            step_height: 0.42,
            align_to_ground: true,
            adjust_pelvis: true,
            stiffness: 120.0,
            damping: 8.0,
            gravity: Vec3::new(0.0, -5.0, 0.0),
        }
    }
}
