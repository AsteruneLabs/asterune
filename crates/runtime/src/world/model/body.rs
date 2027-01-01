use std::collections::HashMap;

use glam::{Quat, Vec3};

use crate::instance::object::Pose;
use crate::instance::{BuildIdHasher, InstanceComponent, InstanceId, InstanceNode, JointKind};
use crate::world::model::World;
use crate::world::motor::CharacterColliderIndex;

struct RigLink {
    object0: InstanceId,
    object1: InstanceId,
    c0: (Vec3, Quat),
    c1: (Vec3, Quat),
    transform: (Vec3, Quat),
    scales: (Vec3, Vec3),
}

impl RigLink {
    fn of(node: &InstanceNode) -> Option<Self> {
        let InstanceComponent::Joint(joint) = &node.component else {
            return None;
        };
        if joint.kind != JointKind::Motor6D || !joint.enabled {
            return None;
        }
        Some(Self {
            object0: joint.object0?,
            object1: joint.object1?,
            c0: (joint.c0_position, joint.c0_rotation),
            c1: (joint.c1_position, joint.c1_rotation),
            transform: (joint.transform_position, joint.transform_rotation),
            scales: (Vec3::ONE, Vec3::ONE),
        })
    }

    fn place(&self, parent: (Vec3, Quat)) -> (Vec3, Quat) {
        let (above, own) = self.scales;
        crate::animation::rig::place_joint(
            parent,
            (self.c0.0 * above, self.c0.1),
            (self.transform.0 * above, self.transform.1),
            (self.c1.0 * own, self.c1.1),
        )
    }
}

type RigPlacement = HashMap<InstanceId, (Vec3, Quat), BuildIdHasher>;

fn place_rig(
    joints: &[RigLink],
    root: InstanceId,
    placed: &mut RigPlacement,
    frontier: &mut Vec<InstanceId>,
) {
    frontier.clear();
    frontier.push(root);
    while let Some(parent_id) = frontier.pop() {
        let Some(parent) = placed.get(&parent_id).copied() else {
            continue;
        };
        let first = joints.partition_point(|link| link.object0 < parent_id);
        for link in joints[first..]
            .iter()
            .take_while(|link| link.object0 == parent_id)
        {
            if let std::collections::hash_map::Entry::Vacant(slot) = placed.entry(link.object1) {
                slot.insert(link.place(parent));
                frontier.push(link.object1);
            }
        }
    }
}

pub fn facing(yaw: f32) -> Quat {
    Quat::from_rotation_y(yaw + std::f32::consts::PI)
}

pub fn yaw_facing(rotation: Quat) -> f32 {
    let front = rotation * Vec3::NEG_Z;
    front.x.atan2(front.z)
}

pub(crate) fn up_and_yaw(rotation: Quat) -> (Vec3, f32) {
    let up = (rotation * Vec3::Y).normalize_or(Vec3::Y);
    let about_up = Quat::from_rotation_arc(Vec3::Y, up).inverse() * rotation;
    (up, yaw_facing(about_up))
}

impl World {
    pub(super) fn refresh_movement_collider_index(&mut self) {
        if let Some(index) = self.movement_collider_index.as_mut() {
            index.detach();
        }
        let colliders = self.primitive_colliders();
        let version = self.primitive_collider_version();
        let changes = self
            .movement_collider_index
            .as_ref()
            .and_then(|index| self.primitive_collider_changes_since(index.version()));
        match self.movement_collider_index.as_mut() {
            Some(index) => index.refresh(colliders, version, changes),
            None => {
                self.movement_collider_index =
                    Some(CharacterColliderIndex::versioned(colliders, version));
            }
        }
        let ground = self.ground();
        if let Some(index) = self.movement_collider_index.as_mut() {
            index.set_ground(ground);
        }
    }

    pub fn pose_rig(&mut self, model: InstanceId) {
        let mut joints: Vec<RigLink> = self
            .instances()
            .walk_descendants(model)
            .filter_map(|id| RigLink::of(self.node(id)?))
            .map(|mut link| {
                let scale = |id| self.object(id).map_or(Vec3::ONE, |part| part.pose_scale);
                link.scales = (scale(link.object0), scale(link.object1));
                link
            })
            .collect();
        if joints.is_empty() {
            return;
        }
        let skeleton = self
            .object(model)
            .and_then(|object| object.animator())
            .and_then(|rig| rig.skeleton_root);
        let root = skeleton
            .filter(|part| self.object(*part).is_some())
            .or_else(|| {
                joints
                    .iter()
                    .map(|link| link.object0)
                    .find(|part| !joints.iter().any(|link| link.object1 == *part))
            });
        let Some(root) = root else {
            return;
        };
        let Some(root_pose) = self.world_pose(root) else {
            return;
        };
        joints.sort_by_key(|link| link.object0);
        let mut placed = RigPlacement::default();
        placed.insert(root, root_pose.into());
        place_rig(&joints, root, &mut placed, &mut Vec::new());
        placed.remove(&root);
        for (id, (position, orientation)) in placed {
            self.instances_mut()
                .set_world_frame(id, Pose::new(position, orientation));
        }
    }
}
