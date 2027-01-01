use std::hash::{Hash, Hasher};

use crate::instance::{InstanceComponent, InstanceId, JointKind};
use crate::world::model::World;

pub const MAX_RIG_JOINTS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RigJoint {
    pub motor: InstanceId,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RigDefinition {
    pub joints: Vec<RigJoint>,
    pub hash: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RigError {
    DuplicateJoint(String),
    TooManyJoints(usize),
    Escapes(String),
}

impl std::fmt::Display for RigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateJoint(key) => write!(
                f,
                "two Motor6Ds are both {key}: give each joint a name its part does not share"
            ),
            Self::TooManyJoints(count) => write!(
                f,
                "the rig has {count} Motor6Ds; a character replicates at most {MAX_RIG_JOINTS}"
            ),
            Self::Escapes(key) => write!(f, "the joint {key} drives a part outside the character"),
        }
    }
}

impl RigDefinition {
    pub fn index_of(&self, key: &str) -> Option<usize> {
        self.joints.iter().position(|joint| joint.key == key)
    }
}

impl World {
    pub fn rig_definition(&self, model: InstanceId) -> Result<RigDefinition, RigError> {
        let instances = self.instances();
        let inside: std::collections::HashSet<InstanceId> =
            instances.descendants(model).into_iter().collect();
        let mut joints = Vec::new();
        for id in instances.descendants(model) {
            let Some(node) = instances.get(id) else {
                continue;
            };
            let InstanceComponent::Joint(joint) = &node.component else {
                continue;
            };
            if joint.kind != JointKind::Motor6D {
                continue;
            }
            let object1 = joint
                .object1
                .and_then(|part| instances.get(part))
                .map(|part| (part.id, part.name.clone()));
            let key = match &object1 {
                Some((_, part)) => format!("{part}/{}", node.name),
                None => format!("?/{}", node.name),
            };
            if object1.is_none_or(|(part, _)| !inside.contains(&part))
                || joint.object0.is_none_or(|part| !inside.contains(&part))
            {
                return Err(RigError::Escapes(key));
            }
            joints.push(RigJoint { motor: id, key });
        }
        joints.sort_by(|a, b| a.key.cmp(&b.key));
        if let Some(pair) = joints.windows(2).find(|pair| pair[0].key == pair[1].key) {
            return Err(RigError::DuplicateJoint(pair[0].key.clone()));
        }
        if joints.len() > MAX_RIG_JOINTS {
            return Err(RigError::TooManyJoints(joints.len()));
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for joint in &joints {
            joint.key.hash(&mut hasher);
        }
        Ok(RigDefinition {
            joints,
            hash: hasher.finish() as u32,
        })
    }

    pub fn set_rig_joint(
        &mut self,
        rig: &RigDefinition,
        index: usize,
        position: glam::Vec3,
        rotation: glam::Quat,
    ) -> bool {
        let Some(joint) = rig.joints.get(index) else {
            return false;
        };
        if !(position.is_finite() && rotation.is_finite()) || rotation.length_squared() < 1e-8 {
            return false;
        }
        match self.node_mut(joint.motor).map(|node| &mut node.component) {
            Some(InstanceComponent::Joint(motor)) => {
                motor.transform_position = position;
                motor.transform_rotation = rotation.normalize();
                true
            }
            _ => false,
        }
    }
}
