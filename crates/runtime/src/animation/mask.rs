use serde::{Deserialize, Serialize};

use super::character::{HumanBone, Side, classify};
use super::pose::RigLayout;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskJoint {
    pub joint: String,
    #[serde(default = "one")]
    pub weight: f32,
    #[serde(default = "yes")]
    pub below: bool,
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaskDef {
    pub name: String,
    #[serde(default)]
    pub joints: Vec<MaskJoint>,
}

impl MaskDef {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            joints: Vec::new(),
        }
    }

    pub fn with(mut self, joint: impl Into<String>, weight: f32, below: bool) -> Self {
        self.set(joint, weight, below);
        self
    }

    pub fn set(&mut self, joint: impl Into<String>, weight: f32, below: bool) {
        let joint = joint.into();
        let weight = if weight.is_finite() {
            weight.clamp(0.0, 1.0)
        } else {
            0.0
        };
        match self.joints.iter_mut().find(|entry| entry.joint == joint) {
            Some(entry) => {
                entry.weight = weight;
                entry.below = below;
            }
            None => self.joints.push(MaskJoint {
                joint,
                weight,
                below,
            }),
        }
    }

    pub fn remove(&mut self, joint: &str) -> bool {
        let before = self.joints.len();
        self.joints.retain(|entry| entry.joint != joint);
        self.joints.len() != before
    }

    pub fn entry(&self, joint: &str) -> Option<&MaskJoint> {
        self.joints.iter().find(|entry| entry.joint == joint)
    }

    pub fn resolve(&self, layout: &RigLayout) -> Vec<f32> {
        let mut weights = vec![0.0f32; layout.joints.len()];
        let mut handed: Vec<Option<f32>> = vec![None; layout.joints.len()];
        for (index, joint) in layout.joints.iter().enumerate() {
            let from_above = joint.up.and_then(|up| handed[up]);
            match self.entry(&joint.child) {
                Some(entry) => {
                    weights[index] = entry.weight;
                    handed[index] = if entry.below {
                        Some(entry.weight)
                    } else {
                        from_above
                    };
                }
                None => {
                    weights[index] = from_above.unwrap_or(0.0);
                    handed[index] = from_above;
                }
            }
        }
        weights
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaskPreset {
    FullBody,
    UpperBody,
    LowerBody,
    Arms,
    LeftArm,
    RightArm,
    Legs,
    Head,
}

impl MaskPreset {
    pub const ALL: &'static [MaskPreset] = &[
        Self::FullBody,
        Self::UpperBody,
        Self::LowerBody,
        Self::Arms,
        Self::LeftArm,
        Self::RightArm,
        Self::Legs,
        Self::Head,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::FullBody => "Full Body",
            Self::UpperBody => "Upper Body",
            Self::LowerBody => "Lower Body",
            Self::Arms => "Arms",
            Self::LeftArm => "Left Arm",
            Self::RightArm => "Right Arm",
            Self::Legs => "Legs",
            Self::Head => "Head",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|preset| preset.name().eq_ignore_ascii_case(name) || preset.key() == name)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::FullBody => "full",
            Self::UpperBody => "upper",
            Self::LowerBody => "lower",
            Self::Arms => "arms",
            Self::LeftArm => "leftArm",
            Self::RightArm => "rightArm",
            Self::Legs => "legs",
            Self::Head => "head",
        }
    }

    fn wants(self, bone: HumanBone) -> bool {
        match self {
            Self::FullBody => true,
            Self::UpperBody => {
                bone.is_arm()
                    || matches!(
                        bone,
                        HumanBone::Spine
                            | HumanBone::Chest
                            | HumanBone::UpperChest
                            | HumanBone::Neck
                            | HumanBone::Head
                    )
            }
            Self::LowerBody => bone.is_leg() || bone == HumanBone::Hips,
            Self::Arms => bone.is_arm(),
            Self::LeftArm => bone.is_arm() && bone.side() == Side::Left,
            Self::RightArm => bone.is_arm() && bone.side() == Side::Right,
            Self::Legs => bone.is_leg(),
            Self::Head => matches!(bone, HumanBone::Neck | HumanBone::Head),
        }
    }

    pub fn build(self, layout: &RigLayout) -> MaskDef {
        let mut mask = MaskDef::new(self.name());
        if self == Self::FullBody {
            for joint in &layout.joints {
                if joint.up.is_none() {
                    mask.set(joint.child.clone(), 1.0, true);
                }
            }
            return mask;
        }
        let bones = classify(layout);
        let mut chosen = vec![false; layout.joints.len()];
        for (index, bone) in bones.iter().enumerate() {
            let wanted = match bone {
                Some(bone) => self.wants(*bone),
                None => layout.joints[index].up.is_some_and(|up| chosen[up]),
            };
            chosen[index] = wanted;
        }
        for (index, joint) in layout.joints.iter().enumerate() {
            if !chosen[index] {
                continue;
            }
            let below = layout
                .children(index)
                .all(|child| bones[child].is_none_or(|bone| self.wants(bone)));
            mask.set(joint.child.clone(), 1.0, below);
        }
        mask
    }
}
