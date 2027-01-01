use std::collections::HashMap;

use glam::{Quat, Vec3};

use crate::instance::InstanceId;
use crate::instance::object::{ComponentKind, Pose};
use crate::world::World;

pub const HAND_JOINT_NAMES: [&str; crate::vr::HAND_JOINT_COUNT] = [
    "palm",
    "wrist",
    "thumb-metacarpal",
    "thumb-phalanx-proximal",
    "thumb-phalanx-distal",
    "thumb-tip",
    "index-finger-metacarpal",
    "index-finger-phalanx-proximal",
    "index-finger-phalanx-intermediate",
    "index-finger-phalanx-distal",
    "index-finger-tip",
    "middle-finger-metacarpal",
    "middle-finger-phalanx-proximal",
    "middle-finger-phalanx-intermediate",
    "middle-finger-phalanx-distal",
    "middle-finger-tip",
    "ring-finger-metacarpal",
    "ring-finger-phalanx-proximal",
    "ring-finger-phalanx-intermediate",
    "ring-finger-phalanx-distal",
    "ring-finger-tip",
    "pinky-finger-metacarpal",
    "pinky-finger-phalanx-proximal",
    "pinky-finger-phalanx-intermediate",
    "pinky-finger-phalanx-distal",
    "pinky-finger-tip",
];

const JOINTS: usize = crate::vr::HAND_JOINT_COUNT;
const WRIST: usize = 1;

pub const fn hand_joint_parent(joint: usize) -> Option<usize> {
    match joint {
        WRIST => None,
        0 | 2 | 6 | 11 | 16 | 21 => Some(WRIST),
        _ => Some(joint - 1),
    }
}

fn bend(joint: usize) -> [f32; 2] {
    match joint {
        2 => [0.05, 0.30],
        3 => [0.08, 0.55],
        4 => [0.10, 0.80],
        7 | 12 | 17 | 22 => [0.10, 1.25],
        8 | 13 | 18 | 23 => [0.14, 1.45],
        9 | 14 | 19 | 24 => [0.08, 0.85],
        _ => [0.0, 0.0],
    }
}

fn finger(joint: usize) -> Option<usize> {
    match joint {
        2..=5 => Some(0),
        6..=25 => Some((joint - 6) / 5 + 1),
        _ => None,
    }
}

pub fn curled_hand(rest: &[Option<Pose>; JOINTS], curls: [f32; 5]) -> [Option<Pose>; JOINTS] {
    let mut posed: [Option<Pose>; JOINTS] = [None; JOINTS];
    posed[WRIST] = rest[WRIST];
    for joint in (0..JOINTS).filter(|joint| *joint != WRIST) {
        let Some(at) = rest[joint] else {
            continue;
        };
        let up = hand_joint_parent(joint).expect("only the wrist is a root");
        let (Some(rest_up), Some(posed_up)) = (rest[up], posed[up]) else {
            posed[joint] = Some(at);
            continue;
        };
        let [open, closed] = bend(joint);
        let curl = finger(joint).map_or(0.0, |finger| curls[finger].clamp(0.0, 1.0));
        let flex = Quat::from_rotation_x(-(open + (closed - open) * curl));
        let local = rest_up.inverse().mul(at);
        posed[joint] = Some(posed_up.mul(Pose::new(
            local.position,
            (local.rotation * flex).normalize(),
        )));
    }
    posed
}

const REST_LEFT: [([f32; 3], [f32; 4]); JOINTS] = [
    (
        [-0.03320, -0.00439, 0.00562],
        [-0.475765, 0.517914, 0.536281, 0.466707],
    ),
    (
        [-0.03732, 0.05599, 0.00811],
        [-0.500000, 0.500000, 0.500000, 0.500000],
    ),
    (
        [-0.01817, 0.02003, -0.01991],
        [-0.470325, -0.128226, 0.241300, 0.839123],
    ),
    (
        [-0.00302, -0.00323, -0.03684],
        [-0.418900, -0.030170, 0.255136, 0.870929],
    ),
    (
        [0.00639, -0.02714, -0.05880],
        [-0.341943, -0.108182, 0.211520, 0.909193],
    ),
    (
        [0.01159, -0.03569, -0.06978],
        [-0.344979, -0.112945, 0.208099, 0.908256],
    ),
    (
        [-0.03184, 0.01958, -0.00138],
        [-0.453265, 0.443597, 0.567029, 0.525594],
    ),
    (
        [-0.03001, -0.03601, -0.01544],
        [0.544424, -0.472279, -0.495467, -0.484839],
    ),
    (
        [-0.02677, -0.07777, -0.01391],
        [0.538232, -0.489196, -0.505236, -0.464469],
    ),
    (
        [-0.02456, -0.10193, -0.01258],
        [-0.513785, 0.540051, 0.461053, 0.481456],
    ),
    (
        [-0.02517, -0.11343, -0.01131],
        [-0.507647, 0.541658, 0.462514, 0.484750],
    ),
    (
        [-0.03162, 0.02688, 0.00485],
        [-0.475765, 0.517914, 0.536281, 0.466707],
    ),
    (
        [-0.03478, -0.03566, 0.00639],
        [0.542233, -0.500071, -0.505933, -0.447152],
    ),
    (
        [-0.03030, -0.08213, 0.01075],
        [0.539428, -0.510322, -0.505816, -0.439020],
    ),
    (
        [-0.02753, -0.10937, 0.01380],
        [-0.492846, 0.586054, 0.454965, 0.454589],
    ),
    (
        [-0.02856, -0.12142, 0.01542],
        [-0.483768, 0.579913, 0.466028, 0.460964],
    ),
    (
        [-0.03162, 0.02900, 0.01638],
        [-0.490272, 0.599352, 0.518919, 0.362123],
    ),
    (
        [-0.03079, -0.02871, 0.02558],
        [-0.553353, 0.557948, 0.486226, 0.382204],
    ),
    (
        [-0.02644, -0.07033, 0.03488],
        [-0.541336, 0.576459, 0.496761, 0.357601],
    ),
    (
        [-0.02316, -0.09590, 0.04131],
        [-0.515743, 0.580167, 0.502349, 0.380869],
    ),
    (
        [-0.02238, -0.10759, 0.04364],
        [-0.511453, 0.573781, 0.503820, 0.394152],
    ),
    (
        [-0.02790, 0.02191, 0.03111],
        [-0.472767, 0.638673, 0.533652, 0.289489],
    ),
    (
        [-0.02363, -0.01791, 0.04317],
        [-0.523980, 0.587587, 0.516337, 0.337020],
    ),
    (
        [-0.01921, -0.05142, 0.05048],
        [-0.518079, 0.627426, 0.497943, 0.299973],
    ),
    (
        [-0.01635, -0.07042, 0.05707],
        [-0.482038, 0.621573, 0.510483, 0.347410],
    ),
    (
        [-0.01556, -0.08192, 0.06004],
        [-0.478420, 0.619371, 0.515121, 0.349491],
    ),
];

const REST_RIGHT: [([f32; 3], [f32; 4]); JOINTS] = [
    (
        [0.03483, -0.00460, 0.00658],
        [0.462260, 0.513635, 0.541776, -0.478512],
    ),
    (
        [0.03913, 0.05578, 0.00916],
        [0.500000, 0.500000, 0.500000, -0.500000],
    ),
    (
        [0.01997, 0.01982, -0.01887],
        [-0.464330, 0.158257, -0.209365, 0.845883],
    ),
    (
        [0.00482, -0.00344, -0.03580],
        [-0.418267, 0.035194, -0.255945, 0.870808],
    ),
    (
        [-0.00459, -0.02735, -0.05776],
        [-0.344972, 0.108748, -0.208582, 0.908659],
    ),
    (
        [-0.00979, -0.03590, -0.06874],
        [-0.343486, 0.114166, -0.214832, 0.907100],
    ),
    (
        [0.03206, 0.02656, -0.00101],
        [-0.480212, -0.454859, -0.521946, 0.538584],
    ),
    (
        [0.03181, -0.03277, -0.01439],
        [0.542580, 0.463695, 0.502931, -0.487499],
    ),
    (
        [0.02858, -0.07798, -0.01286],
        [0.537272, 0.486956, 0.507620, -0.465333],
    ),
    (
        [0.02636, -0.10214, -0.01153],
        [0.507597, 0.542286, 0.463131, -0.483510],
    ),
    (
        [0.02697, -0.11364, -0.01027],
        [0.512512, 0.547705, 0.458035, -0.477026],
    ),
    (
        [0.03307, 0.02667, 0.00573],
        [0.462260, 0.513635, 0.541776, -0.478512],
    ),
    (
        [0.03658, -0.03587, 0.00743],
        [0.545212, 0.501496, 0.505165, -0.442780],
    ),
    (
        [0.03210, -0.08234, 0.01180],
        [0.547738, 0.518615, 0.496014, -0.430108],
    ),
    (
        [0.02933, -0.10958, 0.01484],
        [0.484146, 0.578653, 0.464074, -0.464111],
    ),
    (
        [0.03036, -0.12163, 0.01646],
        [0.480411, 0.576434, 0.468972, -0.465827],
    ),
    (
        [0.03307, 0.02878, 0.01725],
        [0.470717, 0.585441, 0.530684, -0.392504],
    ),
    (
        [0.03260, -0.02892, 0.02662],
        [0.554501, 0.553794, 0.488066, -0.384229],
    ),
    (
        [0.02824, -0.07054, 0.03592],
        [0.545993, 0.578631, 0.491282, -0.354569],
    ),
    (
        [0.02496, -0.09611, 0.04235],
        [0.512239, 0.576574, 0.503119, -0.389929],
    ),
    (
        [0.02418, -0.10780, 0.04468],
        [0.510669, 0.577271, 0.505771, -0.387519],
    ),
    (
        [0.02971, 0.02170, 0.03216],
        [0.459375, 0.642968, 0.534767, -0.299319],
    ),
    (
        [0.02543, -0.01812, 0.04421],
        [0.518028, 0.580733, 0.524518, -0.345365],
    ),
    (
        [0.02101, -0.05163, 0.05152],
        [0.515963, 0.626419, 0.499638, -0.302893],
    ),
    (
        [0.01815, -0.07063, 0.05811],
        [0.484381, 0.621213, 0.509596, -0.346094],
    ),
    (
        [0.01736, -0.08213, 0.06109],
        [0.498105, 0.631593, 0.496324, -0.326564],
    ),
];

pub fn simulated_hand(
    left: bool,
    grip: (Vec3, Quat),
    world_scale: f32,
    curls: [f32; 5],
) -> [Pose; JOINTS] {
    let table = if left { &REST_LEFT } else { &REST_RIGHT };
    let rest: [Option<Pose>; JOINTS] = std::array::from_fn(|joint| {
        let (position, rotation) = table[joint];
        Some(Pose::new(
            Vec3::from_array(position),
            Quat::from_array(rotation).normalize(),
        ))
    });
    let held = Pose::new(grip.0, grip.1);
    let curled = curled_hand(&rest, curls);
    std::array::from_fn(|joint| {
        let joint = curled[joint].expect("the stock hand has every joint");
        held.mul(Pose::new(joint.position * world_scale, joint.rotation))
    })
}

#[derive(Default)]
pub struct TrackedPoses {
    revision: u64,
    hands: HashMap<InstanceId, HandBones>,
}

#[derive(Clone)]
struct HandBones {
    ids: [Option<InstanceId>; JOINTS],
    rest: [Option<Pose>; JOINTS],
    holder: [Pose; JOINTS],
}

impl World {
    pub fn step_tracked_poses(&mut self) {
        let ids = self.instances().builtin_ids(ComponentKind::TrackedPose);
        if ids.is_empty() {
            return;
        }
        if !self.vr.enabled {
            return;
        }
        let revision = self.instances().topology_revision();
        if self.tracked_poses.revision != revision {
            self.tracked_poses.revision = revision;
            self.tracked_poses.hands.retain(|id, _| ids.contains(id));
            let known = std::mem::take(&mut self.tracked_poses.hands);
            for id in ids.iter() {
                let bones = self.hand_bones(*id, known.get(id));
                self.tracked_poses.hands.insert(*id, bones);
            }
        }
        for id in ids.iter().copied() {
            let Some(source) = self
                .instances()
                .object(id)
                .and_then(|object| object.tracked_pose())
                .map(|c| c.source)
            else {
                continue;
            };
            let vr = &self.vr;
            let scale = vr.frame.world_scale.max(1.0e-3);
            match source {
                0 => {
                    if let Some(head) = vr.frame.head {
                        let (position, rotation) = vr.to_world(head);
                        self.instances_mut()
                            .set_world_frame(id, Pose::new(position, rotation));
                    }
                }
                hand @ (1 | 2) => {
                    let input = &vr.frame.hands[usize::from(hand) - 1];
                    let joints = input
                        .joints
                        .as_deref()
                        .filter(|joints| joints.len() == JOINTS);
                    let bones = self.tracked_poses.hands.get(&id).cloned();
                    let place = match (
                        input.grip,
                        joints,
                        bones.as_ref().and_then(|bones| bones.rest[WRIST]),
                    ) {
                        (Some(grip), _, _) => Some(grip),
                        (None, Some(joints), Some(rest)) => {
                            let wrist = Pose::new(joints[WRIST].position, joints[WRIST].rotation);
                            let at = wrist
                                .mul(Pose::new(rest.position * scale, rest.rotation).inverse());
                            Some((at.position, at.rotation))
                        }
                        _ => None,
                    };
                    let Some(place) = place else {
                        continue;
                    };
                    let (position, rotation) = vr.to_world(place);
                    let Some(bones) = bones else {
                        self.instances_mut()
                            .set_world_frame(id, Pose::new(position, rotation));
                        continue;
                    };
                    let posed: [Option<Pose>; JOINTS] = match joints {
                        Some(joints) => {
                            let hand = Pose::new(place.0, place.1).inverse();
                            std::array::from_fn(|joint| {
                                bones.ids[joint]?;
                                let at = hand
                                    .mul(Pose::new(joints[joint].position, joints[joint].rotation));
                                Some(Pose::new(at.position / scale, at.rotation))
                            })
                        }
                        None => {
                            let curls = input
                                .fingers
                                .unwrap_or_else(|| crate::vr::estimated_fingers(input));
                            curled_hand(&bones.rest, curls)
                        }
                    };
                    let instances = self.instances_mut();
                    instances.set_world_frame(id, Pose::new(position, rotation));
                    for joint in 0..JOINTS {
                        if let (Some(bone), Some(pose)) = (bones.ids[joint], posed[joint]) {
                            instances
                                .set_local_frame(bone, bones.holder[joint].inverse().mul(pose));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn hand_bones(&self, id: InstanceId, known: Option<&HandBones>) -> HandBones {
        let instances = self.instances();
        let mut bones = HandBones {
            ids: [None; JOINTS],
            rest: [None; JOINTS],
            holder: [Pose::IDENTITY; JOINTS],
        };
        let Some(hand) = instances.world_pose(id) else {
            return bones;
        };
        let into_hand = hand.inverse();
        let mut stack: Vec<InstanceId> = instances.child_ids(id).iter().rev().copied().collect();
        while let Some(child) = stack.pop() {
            stack.extend(instances.child_ids(child).iter().rev().copied());
            let Some(node) = instances.get(child) else {
                continue;
            };
            let Some(joint) = HAND_JOINT_NAMES.iter().position(|name| *name == node.name) else {
                continue;
            };
            if bones.ids[joint].is_some() {
                continue;
            }
            let (Some(world), Some(parent)) = (instances.world_pose(child), node.parent) else {
                continue;
            };
            bones.ids[joint] = Some(child);
            bones.holder[joint] = into_hand.mul(instances.world_pose(parent).unwrap_or(hand));
            bones.rest[joint] = match known {
                Some(known) if known.ids[joint] == Some(child) => known.rest[joint],
                _ => Some(into_hand.mul(world)),
            };
        }
        bones
    }
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec3};

    use super::*;
    use crate::instance::object::{BuiltinComponent, ObjectComponent, TrackedPose};
    use crate::instance::{ClassId, InstanceComponent};
    use crate::vr::{VrFrameInput, VrHandInput, VrJoint};

    fn object(world: &mut World, name: &str, parent: InstanceId, local: Pose) -> InstanceId {
        let instances = world.instances_mut();
        let id = instances.allocate(
            ClassId::Object,
            name,
            InstanceComponent::Object(ObjectComponent::default()),
        );
        instances.set_parent(id, Some(parent)).unwrap();
        instances.set_local_frame(id, local);
        id
    }

    fn hand(world: &mut World, source: u8) -> (InstanceId, [InstanceId; JOINTS]) {
        let root = world.world_root_id();
        let hand = object(world, "LeftHand", root, Pose::IDENTITY);
        world
            .instances_mut()
            .add_builtin(
                hand,
                BuiltinComponent::TrackedPose(TrackedPose { stamp: 0, source }),
            )
            .unwrap();
        let offset = Pose::new(Vec3::new(0.0, 0.03, 0.01), Quat::IDENTITY);
        let mesh = object(world, "Mesh", hand, offset);
        let bones = std::array::from_fn(|joint| {
            let (position, rotation) = REST_LEFT[joint];
            let rest = Pose::new(Vec3::from_array(position), Quat::from_array(rotation));
            object(
                world,
                HAND_JOINT_NAMES[joint],
                mesh,
                offset.inverse().mul(rest),
            )
        });
        (hand, bones)
    }

    fn headset(world: &mut World, frame: VrFrameInput) {
        world.set_vr_device(Some("Test"));
        world.set_vr_frame(frame);
    }

    fn frame(
        grip: Option<(Vec3, Quat)>,
        fingers: Option<[f32; 5]>,
        joints: Option<Vec<VrJoint>>,
    ) -> VrFrameInput {
        let mut hands: [VrHandInput; 2] = Default::default();
        hands[0] = VrHandInput {
            connected: true,
            grip,
            fingers,
            joints,
            ..Default::default()
        };
        VrFrameInput {
            head: Some((Vec3::new(0.0, 1.6, 0.0), Quat::from_rotation_y(0.4))),
            hands,
            origin: (Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(1.0)),
            world_scale: 1.0,
            ..Default::default()
        }
    }

    fn near(a: Pose, b: Pose) -> bool {
        a.position.distance(b.position) < 1.0e-4 && a.rotation.dot(b.rotation).abs() > 0.99999
    }

    #[test]
    fn controller_input_drives_finger_curl() {
        let mut world = World::new();
        let (hand, bones) = hand(&mut world, 1);
        let grip = (Vec3::new(-0.2, 1.1, -0.3), Quat::from_rotation_x(0.5));
        let curls = [0.2, 1.0, 0.6, 0.0, 0.3];
        headset(&mut world, frame(Some(grip), Some(curls), None));
        world.step_tracked_poses();
        let origin = Pose::new(Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(1.0));
        let at = world.world_pose(hand).unwrap();
        assert!(
            near(at, origin.mul(Pose::new(grip.0, grip.1))),
            "the hand is at the grip: {at:?}"
        );
        let expected = simulated_hand(true, grip, 1.0, curls);
        for joint in 1..JOINTS {
            let bone = world.world_pose(bones[joint]).unwrap();
            assert!(
                near(bone, origin.mul(expected[joint])),
                "{}: {bone:?}",
                HAND_JOINT_NAMES[joint]
            );
        }
        let tip = |world: &World| {
            world
                .world_pose(hand)
                .unwrap()
                .inverse()
                .mul(world.world_pose(bones[10]).unwrap())
                .position
        };
        let closed = tip(&world);
        headset(&mut world, frame(Some(grip), Some([0.0; 5]), None));
        world.step_tracked_poses();
        let open = tip(&world);
        assert!(
            open.distance(closed) > 0.04,
            "the index finger opened: {closed} -> {open}"
        );
    }

    #[test]
    fn tracked_hand_uses_joint_poses() {
        let mut world = World::new();
        let (hand, bones) = hand(&mut world, 1);
        let held = (Vec3::new(0.1, 1.0, -0.4), Quat::from_rotation_z(0.7));
        let tracked: Vec<VrJoint> = simulated_hand(true, held, 1.0, [0.9, 0.1, 0.5, 1.0, 0.0])
            .iter()
            .map(|pose| VrJoint {
                position: pose.position,
                rotation: pose.rotation,
                radius: 0.01,
            })
            .collect();
        headset(&mut world, frame(None, None, Some(tracked.clone())));
        world.step_tracked_poses();
        let origin = Pose::new(Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(1.0));
        for joint in 1..JOINTS {
            let bone = world.world_pose(bones[joint]).unwrap();
            let want = origin.mul(Pose::new(tracked[joint].position, tracked[joint].rotation));
            assert!(
                near(bone, want),
                "{}: {bone:?} not {want:?}",
                HAND_JOINT_NAMES[joint]
            );
        }
        assert!(near(
            world.world_pose(hand).unwrap(),
            origin.mul(Pose::new(held.0, held.1))
        ));
    }

    #[test]
    fn head_motion_requires_headset() {
        let mut world = World::new();
        let root = world.world_root_id();
        let start = Pose::new(Vec3::new(1.0, 2.0, 3.0), Quat::IDENTITY);
        let head = object(&mut world, "Helmet", root, start);
        world
            .instances_mut()
            .add_builtin(
                head,
                BuiltinComponent::TrackedPose(TrackedPose {
                    stamp: 0,
                    source: 0,
                }),
            )
            .unwrap();
        world.step_tracked_poses();
        assert!(near(world.world_pose(head).unwrap(), start), "no headset");
        headset(&mut world, frame(None, None, None));
        world.step_tracked_poses();
        let origin = Pose::new(Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(1.0));
        let want = origin.mul(Pose::new(
            Vec3::new(0.0, 1.6, 0.0),
            Quat::from_rotation_y(0.4),
        ));
        assert!(near(world.world_pose(head).unwrap(), want));
    }

    #[test]
    fn stock_hand_bends_mesh_with_fingers() {
        let mut world = World::new();
        world.set_scene_source(std::sync::Arc::new(crate::scene::live::BundledScenes));
        let root = world.world_root_id();
        let hand = world
            .instantiate_scene("@asterune/vr:Hands/Left", Some(root), None)
            .unwrap();
        let mesh = world
            .instances()
            .find_first_child(hand, "Mesh", false)
            .expect("its mesh");
        let grip = (Vec3::new(0.0, 1.2, -0.3), Quat::IDENTITY);
        let pose = |world: &mut World, curls: [f32; 5]| {
            headset(world, frame(Some(grip), Some(curls), None));
            world.step_tracked_poses();
            world.posed_geometry(mesh).expect("a skinned mesh poses")
        };
        let open = pose(&mut world, [0.0; 5]);
        let tip = world
            .instances()
            .find_first_child(mesh, "index-finger-tip", false)
            .unwrap();
        let origin = Pose::new(Vec3::new(10.0, 0.0, -4.0), Quat::from_rotation_y(1.0));
        let expected = origin.mul(simulated_hand(true, grip, 1.0, [0.0; 5])[10]);
        assert!(
            world
                .world_pose(tip)
                .unwrap()
                .position
                .distance(expected.position)
                < 1.0e-4
        );
        let fist = pose(&mut world, [1.0; 5]);
        assert_eq!(open.len(), fist.len());
        let moved = open
            .iter()
            .zip(fist.iter())
            .map(|(a, b)| Vec3::from_array(a.position).distance(Vec3::from_array(b.position)))
            .fold(0.0f32, f32::max);
        assert!(moved > 0.05, "a fist moves the fingertips' skin: {moved} m");
    }
}
