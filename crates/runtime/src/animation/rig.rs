use std::collections::{BTreeMap, BTreeSet};

use glam::{Quat, Vec3};

use crate::instance::{InstanceArena, InstanceComponent, InstanceId, JointKind};

pub const ROOT_POSE_PARENT: &str = "__Root";

#[derive(Clone, Debug, PartialEq)]
pub struct RigJoint {
    pub id: InstanceId,
    pub name: String,
    pub object0: InstanceId,
    pub object1: InstanceId,
    pub part0_name: String,
    pub part1_name: String,
    pub c0: (Vec3, Quat),
    pub c1: (Vec3, Quat),
}

impl RigJoint {
    pub fn track(&self) -> &str {
        &self.part1_name
    }

    pub fn local_transform(&self, parent: (Vec3, Quat), child: (Vec3, Quat)) -> (Vec3, Quat) {
        let base = compose(parent, self.c0);
        compose(compose(invert(base), child), self.c1)
    }

    pub fn place(&self, parent: (Vec3, Quat), transform: (Vec3, Quat)) -> (Vec3, Quat) {
        place_joint(parent, self.c0, transform, self.c1)
    }
}

pub fn place_joint(
    parent: (Vec3, Quat),
    c0: (Vec3, Quat),
    transform: (Vec3, Quat),
    c1: (Vec3, Quat),
) -> (Vec3, Quat) {
    let (mut position, mut orientation) = parent;
    for (offset, turn) in [c0, transform] {
        position += orientation * offset;
        orientation = (orientation * turn).normalize();
    }
    let (c1_position, c1_rotation) = c1;
    let inverse = c1_rotation.inverse();
    position += orientation * (inverse * -c1_position);
    (position, (orientation * inverse).normalize())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RigSkeleton {
    pub model: InstanceId,
    pub root: Option<InstanceId>,
    pub root_name: String,
    pub joints: Vec<RigJoint>,
    pub parts: BTreeMap<InstanceId, RigPart>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RigPart {
    pub id: InstanceId,
    pub name: String,
    pub position: Vec3,
    pub rotation: Quat,
    pub size: Vec3,
}

impl RigSkeleton {
    pub fn from_arena(arena: &InstanceArena, model: InstanceId) -> Self {
        let mut parts = BTreeMap::new();
        let mut joints: Vec<RigJoint> = Vec::new();
        let mut ids = vec![model];
        ids.extend(arena.descendants(model));
        for id in &ids {
            let Some(node) = arena.get(*id) else {
                continue;
            };
            match &node.component {
                InstanceComponent::Object(object) if *id != model => {
                    let Some(pose) = arena.world_pose(*id) else {
                        continue;
                    };
                    parts.insert(
                        *id,
                        RigPart {
                            id: *id,
                            name: node.name.clone(),
                            position: pose.position,
                            rotation: pose.rotation,
                            size: object.size(),
                        },
                    );
                }
                InstanceComponent::Joint(joint) => {
                    if joint.kind != JointKind::Motor6D || !joint.enabled {
                        continue;
                    }
                    let (Some(object0), Some(object1)) = (joint.object0, joint.object1) else {
                        continue;
                    };
                    joints.push(RigJoint {
                        id: *id,
                        name: node.name.clone(),
                        object0,
                        object1,
                        part0_name: String::new(),
                        part1_name: String::new(),
                        c0: (joint.c0_position, joint.c0_rotation),
                        c1: (joint.c1_position, joint.c1_rotation),
                    });
                }
                _ => {}
            }
        }
        joints.retain_mut(|joint| {
            let (Some(object0), Some(object1)) =
                (parts.get(&joint.object0), parts.get(&joint.object1))
            else {
                return false;
            };
            joint.part0_name = object0.name.clone();
            joint.part1_name = object1.name.clone();
            true
        });
        let root = root_part(arena, model, &parts, &joints);
        let root_name = root
            .and_then(|id| parts.get(&id))
            .map(|part| part.name.clone())
            .unwrap_or_default();
        let joints = depth_first(joints, root);
        Self {
            model,
            root,
            root_name,
            joints,
            parts,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    pub fn joint_by_track(&self, track: &str) -> Option<&RigJoint> {
        self.joints.iter().find(|joint| joint.track() == track)
    }

    pub fn tracks(&self) -> Vec<&str> {
        self.joints.iter().map(RigJoint::track).collect()
    }

    pub fn track_parent<'a>(&self, joint: &'a RigJoint) -> &'a str {
        &joint.part0_name
    }

    pub fn pose(
        &self,
        transforms: &BTreeMap<String, (Vec3, Quat)>,
        origin: Option<(Vec3, Quat)>,
    ) -> Vec<(InstanceId, Vec3, Quat)> {
        let mut placed: BTreeMap<InstanceId, (Vec3, Quat)> = BTreeMap::new();
        if let Some(root) = self.root {
            let at = origin.or_else(|| {
                self.parts
                    .get(&root)
                    .map(|part| (part.position, part.rotation))
            });
            if let Some(at) = at {
                placed.insert(root, at);
            }
        }
        loop {
            let mut progressed = false;
            for joint in &self.joints {
                if placed.contains_key(&joint.object1) {
                    continue;
                }
                let Some(parent) = placed.get(&joint.object0).copied() else {
                    continue;
                };
                let transform = transforms
                    .get(joint.track())
                    .copied()
                    .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
                placed.insert(joint.object1, joint.place(parent, transform));
                progressed = true;
            }
            if !progressed {
                break;
            }
        }
        placed
            .into_iter()
            .map(|(id, (position, rotation))| (id, position, rotation))
            .collect()
    }
}

fn compose(a: (Vec3, Quat), b: (Vec3, Quat)) -> (Vec3, Quat) {
    (a.0 + a.1 * b.0, (a.1 * b.1).normalize())
}

fn invert(a: (Vec3, Quat)) -> (Vec3, Quat) {
    let rotation = a.1.inverse();
    (rotation * -a.0, rotation)
}

fn root_part(
    arena: &InstanceArena,
    model: InstanceId,
    parts: &BTreeMap<InstanceId, RigPart>,
    joints: &[RigJoint],
) -> Option<InstanceId> {
    let driven: BTreeSet<InstanceId> = joints.iter().map(|joint| joint.object1).collect();
    let free = || parts.keys().copied().filter(|id| !driven.contains(id));
    if let Some(primary) = arena
        .object(model)
        .and_then(|object| object.animator())
        .and_then(|rig| rig.skeleton_root)
        && parts.contains_key(&primary)
        && !driven.contains(&primary)
    {
        return Some(primary);
    }
    let attached: BTreeSet<InstanceId> = joints.iter().map(|joint| joint.object0).collect();
    free()
        .find(|id| attached.contains(id))
        .or_else(|| free().next())
}

fn depth_first(joints: Vec<RigJoint>, root: Option<InstanceId>) -> Vec<RigJoint> {
    let Some(root) = root else {
        return joints;
    };
    let mut remaining = joints;
    let mut ordered: Vec<RigJoint> = Vec::with_capacity(remaining.len());
    let mut frontier = take_children(&mut remaining, root);
    frontier.reverse();
    while let Some(joint) = frontier.pop() {
        let mut children = take_children(&mut remaining, joint.object1);
        ordered.push(joint);
        children.reverse();
        frontier.extend(children);
    }
    ordered.extend(remaining);
    ordered
}

fn take_children(joints: &mut Vec<RigJoint>, part: InstanceId) -> Vec<RigJoint> {
    let mut taken = Vec::new();
    joints.retain(|joint| {
        if joint.object0 == part {
            taken.push(joint.clone());
            false
        } else {
            true
        }
    });
    taken
}
