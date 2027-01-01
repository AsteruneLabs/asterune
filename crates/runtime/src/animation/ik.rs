use std::collections::BTreeMap;

use glam::{Quat, Vec3};

use super::rig::{RigJoint, RigSkeleton};
use crate::instance::InstanceId;

pub const DEFAULT_CHAIN: usize = 2;

pub const ITERATIONS: usize = 10;

pub const TOLERANCE: f32 = 0.014;

const MAX_CHAIN: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct IkGoal {
    pub track: String,
    pub position: Vec3,
    pub rotation: Option<Quat>,
    pub length: usize,
}

impl IkGoal {
    pub fn new(track: impl Into<String>, position: Vec3) -> Self {
        Self {
            track: track.into(),
            position,
            rotation: None,
            length: DEFAULT_CHAIN,
        }
    }

    pub fn with_rotation(mut self, rotation: Option<Quat>) -> Self {
        self.rotation = rotation;
        self
    }

    pub fn with_length(mut self, length: usize) -> Self {
        self.length = length;
        self
    }
}

pub fn chain_to<'a>(skeleton: &'a RigSkeleton, track: &str, length: usize) -> Vec<&'a RigJoint> {
    let mut chain: Vec<&RigJoint> = Vec::new();
    let mut at = track;
    for _ in 0..MAX_CHAIN.min(length) {
        let Some(joint) = skeleton.joint_by_track(at) else {
            break;
        };
        if chain.iter().any(|seen| seen.id == joint.id) {
            break;
        }
        chain.push(joint);
        at = &joint.part0_name;
    }
    chain.reverse();
    chain
}

pub fn solve(
    skeleton: &RigSkeleton,
    transforms: &BTreeMap<String, (Vec3, Quat)>,
    origin: Option<(Vec3, Quat)>,
    goal: &IkGoal,
) -> Option<BTreeMap<String, (Vec3, Quat)>> {
    if !goal.position.is_finite() {
        return None;
    }
    let chain = chain_to(skeleton, &goal.track, goal.length);
    let tip = *chain.last()?;
    let mut pose = transforms.clone();
    let mut moved: BTreeMap<String, (Vec3, Quat)> = BTreeMap::new();

    for _ in 0..ITERATIONS {
        let placed = placement(skeleton, &pose, origin);
        let &(at, _) = placed.get(&tip.object1)?;
        if at.distance(goal.position) <= TOLERANCE {
            break;
        }
        let mut turned = false;
        for joint in chain.iter().rev() {
            let placed = placement(skeleton, &pose, origin);
            let Some(&tip_at) = placed.get(&tip.object1) else {
                break;
            };
            let Some(&parent_at) = placed.get(&joint.object0) else {
                continue;
            };
            let pivot = compose(parent_at, joint.c0);
            let from = tip_at.0 - pivot.0;
            let to = goal.position - pivot.0;
            if from.length_squared() <= f32::EPSILON || to.length_squared() <= f32::EPSILON {
                continue;
            }
            let swing = Quat::from_rotation_arc(from.normalize(), to.normalize());
            if swing.w.abs() >= 1.0 - f32::EPSILON {
                continue;
            }
            let local = (pivot.1.inverse() * swing * pivot.1).normalize();
            let current = pose
                .get(joint.track())
                .copied()
                .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
            let next = (local * current.0, (local * current.1).normalize());
            pose.insert(joint.track().to_owned(), next);
            moved.insert(joint.track().to_owned(), next);
            turned = true;
        }
        if !turned {
            break;
        }
    }

    if let Some(rotation) = goal.rotation.filter(|rotation| rotation.is_finite()) {
        let placed = placement(skeleton, &pose, origin);
        if let (Some(&parent_at), Some(&(at, _))) =
            (placed.get(&tip.object0), placed.get(&tip.object1))
        {
            let next = tip.local_transform(parent_at, (at, rotation.normalize()));
            pose.insert(tip.track().to_owned(), next);
            moved.insert(tip.track().to_owned(), next);
        }
    }

    if moved.is_empty() { None } else { Some(moved) }
}

fn placement(
    skeleton: &RigSkeleton,
    transforms: &BTreeMap<String, (Vec3, Quat)>,
    origin: Option<(Vec3, Quat)>,
) -> BTreeMap<InstanceId, (Vec3, Quat)> {
    skeleton
        .pose(transforms, origin)
        .into_iter()
        .map(|(id, position, rotation)| (id, (position, rotation)))
        .collect()
}

fn compose(a: (Vec3, Quat), b: (Vec3, Quat)) -> (Vec3, Quat) {
    (a.0 + a.1 * b.0, (a.1 * b.1).normalize())
}
