use std::collections::BTreeMap;

use glam::{Quat, Vec3};

use super::*;
use crate::datamodel::{DataModel, RuntimeContext};
use crate::instance::{
    ClassId, InstanceArena, InstanceComponent, InstanceId, JointComponent, JointKind,
    KeyframeComponent, KeyframeSequenceComponent, PoseComponent,
};
use crate::serialize;
use crate::world::World;

struct Rig {
    arena: InstanceArena,
    model: InstanceId,
    root: InstanceId,
    upper: InstanceId,
    lower: InstanceId,
}

fn part(arena: &mut InstanceArena, parent: InstanceId, name: &str, at: Vec3) -> InstanceId {
    let mut component = crate::instance::object::Recipe::Block.object();
    component.frame = crate::instance::object::Pose::at(at);
    component.geometry.as_mut().unwrap().size = Vec3::splat(1.0);
    let id = arena.allocate(ClassId::Object, name, InstanceComponent::Object(component));
    arena.set_parent(id, Some(parent)).expect("parent the part");
    id
}

fn motor(
    arena: &mut InstanceArena,
    name: &str,
    object0: InstanceId,
    object1: InstanceId,
    c0: Vec3,
    c1: Vec3,
) -> InstanceId {
    let mut joint = JointComponent::new(JointKind::Motor6D);
    joint.object0 = Some(object0);
    joint.object1 = Some(object1);
    joint.c0_position = c0;
    joint.c1_position = c1;
    let id = arena.allocate(ClassId::Motor6D, name, InstanceComponent::Joint(joint));
    arena
        .set_parent(id, Some(object0))
        .expect("parent the motor");
    id
}

impl Rig {
    fn new() -> Self {
        let mut arena = DataModel::new(RuntimeContext::Studio).instances;
        let world_root = arena
            .iter()
            .find(|node| node.class == ClassId::World)
            .map(|node| node.id)
            .expect("a Studio DataModel has a world");
        let model = arena.allocate(
            ClassId::Object,
            "Dummy",
            InstanceComponent::Object(Default::default()),
        );
        arena
            .set_parent(model, Some(world_root))
            .expect("parent the model");
        let root = part(&mut arena, model, "Torso", Vec3::new(0.0, 3.0, 0.0));
        let upper = part(&mut arena, model, "Right Arm", Vec3::new(1.5, 3.0, 0.0));
        let lower = part(&mut arena, model, "Right Hand", Vec3::new(2.5, 3.0, 0.0));
        motor(
            &mut arena,
            "RightShoulder",
            root,
            upper,
            Vec3::new(1.5, 0.0, 0.0),
            Vec3::ZERO,
        );
        motor(
            &mut arena,
            "RightWrist",
            upper,
            lower,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::ZERO,
        );
        Self {
            arena,
            model,
            root,
            upper,
            lower,
        }
    }
}

fn sequence(
    arena: &mut InstanceArena,
    parent: InstanceId,
    keys: &[(f32, Quat, u8, u8)],
    track: &str,
) -> InstanceId {
    let id = arena.allocate(
        ClassId::KeyframeSequence,
        "Clip",
        InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
    );
    arena
        .set_parent(id, Some(parent))
        .expect("parent the sequence");
    for (index, (time, rotation, style, direction)) in keys.iter().enumerate() {
        let keyframe = arena.allocate(
            ClassId::Keyframe,
            format!("Keyframe{index}"),
            InstanceComponent::Keyframe(KeyframeComponent { time: *time }),
        );
        arena
            .set_parent(keyframe, Some(id))
            .expect("parent the keyframe");
        let pose = arena.allocate(
            ClassId::Pose,
            track,
            InstanceComponent::Pose(PoseComponent {
                rotation: *rotation,
                easing_style: *style,
                easing_direction: *direction,
                ..PoseComponent::default()
            }),
        );
        arena
            .set_parent(pose, Some(keyframe))
            .expect("parent the pose");
    }
    id
}

#[test]
fn skeleton_finds_root_and_orders_joints() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    assert_eq!(skeleton.root, Some(rig.root));
    assert_eq!(skeleton.root_name, "Torso");
    assert_eq!(skeleton.tracks(), vec!["Right Arm", "Right Hand"]);
    let wrist = skeleton.joint_by_track("Right Hand").expect("wrist");
    assert_eq!(skeleton.track_parent(wrist), "Right Arm");
    let shoulder = skeleton.joint_by_track("Right Arm").expect("shoulder");
    assert_eq!(skeleton.track_parent(shoulder), "Torso");
}

#[test]
fn rest_pose_applies_joint_offsets() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    let placed: BTreeMap<InstanceId, (Vec3, Quat)> = skeleton
        .pose(&BTreeMap::new(), None)
        .into_iter()
        .map(|(id, position, rotation)| (id, (position, rotation)))
        .collect();
    assert!((placed[&rig.root].0 - Vec3::new(0.0, 3.0, 0.0)).length() < 1e-5);
    assert!((placed[&rig.upper].0 - Vec3::new(1.5, 3.0, 0.0)).length() < 1e-5);
    assert!((placed[&rig.lower].0 - Vec3::new(2.5, 3.0, 0.0)).length() < 1e-5);
}

#[test]
fn parent_rotation_moves_children() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    let mut transforms = BTreeMap::new();
    transforms.insert(
        "Right Arm".to_owned(),
        (
            Vec3::ZERO,
            Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        ),
    );
    let placed: BTreeMap<InstanceId, (Vec3, Quat)> = skeleton
        .pose(&transforms, None)
        .into_iter()
        .map(|(id, position, rotation)| (id, (position, rotation)))
        .collect();
    assert!((placed[&rig.upper].0 - Vec3::new(1.5, 3.0, 0.0)).length() < 1e-5);
    assert!(
        (placed[&rig.lower].0 - Vec3::new(1.5, 3.0, -1.0)).length() < 1e-5,
        "hand landed at {:?}",
        placed[&rig.lower].0
    );
}

#[test]
fn unrooted_model_empty_pose() {
    let mut arena = DataModel::new(RuntimeContext::Studio).instances;
    let world_root = arena
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("world");
    let model = arena.allocate(
        ClassId::Object,
        "Empty",
        InstanceComponent::Object(Default::default()),
    );
    arena
        .set_parent(model, Some(world_root))
        .expect("parent the model");
    let skeleton = RigSkeleton::from_arena(&arena, model);
    assert!(skeleton.is_empty());
    assert_eq!(skeleton.root, None);
    assert!(skeleton.pose(&BTreeMap::new(), None).is_empty());
}

#[test]
fn clip_builds_tracks_from_keyframes() {
    let mut rig = Rig::new();
    let id = sequence(
        &mut rig.arena,
        rig.model,
        &[
            (0.0, Quat::IDENTITY, 0, 0),
            (0.5, Quat::from_rotation_y(1.0), 0, 0),
        ],
        "Right Arm",
    );
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    assert_eq!(clip.tracks.len(), 1);
    assert_eq!(clip.tracks[0].name, "Right Arm");
    assert_eq!(clip.tracks[0].parent, ROOT_POSE_PARENT);
    assert_eq!(clip.tracks[0].keys.len(), 2);
    assert_eq!(clip.markers.len(), 2);
    assert!((clip.length() - 0.5).abs() < 1e-6);
}

#[test]
fn empty_keyframe_sets_clip_length() {
    let mut rig = Rig::new();
    let id = sequence(
        &mut rig.arena,
        rig.model,
        &[(0.0, Quat::IDENTITY, 0, 0)],
        "Right Arm",
    );
    let marker = rig.arena.allocate(
        ClassId::Keyframe,
        "FootstepLeft",
        InstanceComponent::Keyframe(KeyframeComponent { time: 2.0 }),
    );
    rig.arena
        .set_parent(marker, Some(id))
        .expect("parent the cue");
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    assert!((clip.length() - 2.0).abs() < 1e-6);
    let empty = clip
        .markers
        .iter()
        .find(|entry| entry.name == "FootstepLeft")
        .expect("the named cue survives");
    assert_eq!(empty.poses, 0);
}

#[test]
fn sampling_outside_clip_clamps_to_nearest_key() {
    let mut rig = Rig::new();
    let first = Quat::from_rotation_y(0.25);
    let last = Quat::from_rotation_y(1.25);
    let id = sequence(
        &mut rig.arena,
        rig.model,
        &[(1.0, first, 0, 0), (2.0, last, 0, 0)],
        "Right Arm",
    );
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    let track = clip.track("Right Arm").expect("track");
    assert!(
        track
            .sample(0.0)
            .expect("before")
            .rotation
            .abs_diff_eq(first, 1e-6)
    );
    assert!(
        track
            .sample(9.0)
            .expect("after")
            .rotation
            .abs_diff_eq(last, 1e-6)
    );
}

#[test]
fn constant_easing_holds_previous_pose() {
    let mut rig = Rig::new();
    let first = Quat::IDENTITY;
    let last = Quat::from_rotation_y(1.0);
    let id = sequence(
        &mut rig.arena,
        rig.model,
        &[(0.0, first, 0, 0), (1.0, last, 1, 0)],
        "Right Arm",
    );
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    let track = clip.track("Right Arm").expect("track");
    for at in [0.01_f32, 0.5, 0.99] {
        assert!(
            track
                .sample(at)
                .expect("sample")
                .rotation
                .abs_diff_eq(first, 1e-6),
            "constant easing interpolated at {at}"
        );
    }
    assert!(
        track
            .sample(1.0)
            .expect("sample")
            .rotation
            .abs_diff_eq(last, 1e-6)
    );
}

#[test]
fn cubic_easing_differs_from_linear() {
    assert!((pose_alpha(3, 2, 0.5) - 0.125).abs() < 1e-6);
    assert!((pose_alpha(3, 0, 0.5) - 0.875).abs() < 1e-6);
    for direction in 0..=MAX_POSE_EASING_DIRECTION {
        assert!((pose_alpha(0, direction, 0.37) - 0.37).abs() < 1e-6);
    }
}

#[test]
fn pose_easing_directions_differ_from_tween() {
    assert_eq!(pose_easing_direction_name(0), "Out");
    assert_eq!(pose_easing_direction_name(2), "In");
    assert!(pose_alpha(3, 0, 0.5) > 0.5);
    assert!(pose_alpha(3, 2, 0.5) < 0.5);
    assert_eq!(pose_easing_style_name(1), "Constant");
    assert_eq!(pose_easing_style_value("bounce"), Some(4));
    assert_eq!(pose_easing_direction_value("InOut"), Some(1));
    assert_eq!(pose_easing_style_value("Quad"), None);
}

#[test]
fn pose_mask_limits_rotation() {
    let mut rig = Rig::new();
    let turn = Quat::from_rotation_y(1.0);
    let id = sequence(&mut rig.arena, rig.model, &[(0.0, turn, 0, 0)], "Right Arm");
    let pose = rig
        .arena
        .descendants(id)
        .into_iter()
        .find(|candidate| {
            rig.arena
                .get(*candidate)
                .is_some_and(|node| node.class == ClassId::Pose)
        })
        .expect("pose");
    if let Some(node) = rig.arena.get_mut(pose)
        && let InstanceComponent::Pose(component) = &mut node.component
    {
        component.mask_weight = 0.5;
    }
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    let transforms = joint_transforms(&clip, 0.0);
    let (_, rotation) = transforms["Right Arm"];
    let expected = Quat::IDENTITY.slerp(turn, 0.5);
    assert!(rotation.abs_diff_eq(expected, 1e-5), "got {rotation:?}");
}

#[test]
fn clip_from_non_sequence_returns_none() {
    let rig = Rig::new();
    assert!(Clip::from_arena(&rig.arena, rig.model).is_none());
}

#[test]
fn joint_transform_round_trips_through_pose() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    let shoulder = skeleton.joint_by_track("Right Arm").expect("shoulder");
    let parent = (Vec3::new(0.0, 3.0, 0.0), Quat::from_rotation_y(0.3));
    let child = (
        Vec3::new(2.2, 3.4, -0.7),
        Quat::from_euler(glam::EulerRot::XYZ, 0.2, -0.9, 0.4),
    );
    let transform = shoulder.local_transform(parent, child);
    let (position, rotation) = shoulder.place(parent, transform);
    assert!(
        (position - child.0).length() < 1e-4,
        "solved position landed at {position:?}, wanted {:?}",
        child.0
    );
    assert!(
        rotation.abs_diff_eq(child.1, 1e-4) || rotation.abs_diff_eq(-child.1, 1e-4),
        "solved rotation landed at {rotation:?}, wanted {:?}",
        child.1
    );
}

#[test]
fn rest_joint_has_identity_transform() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    let shoulder = skeleton.joint_by_track("Right Arm").expect("shoulder");
    let parent = (Vec3::new(0.0, 3.0, 0.0), Quat::IDENTITY);
    let rest = shoulder.place(parent, (Vec3::ZERO, Quat::IDENTITY));
    let (position, rotation) = shoulder.local_transform(parent, rest);
    assert!(position.length() < 1e-5);
    assert!(
        rotation.abs_diff_eq(Quat::IDENTITY, 1e-5) || rotation.abs_diff_eq(-Quat::IDENTITY, 1e-5)
    );
}

fn package_clip(name: &str) -> (std::sync::Arc<crate::scene::SceneTemplate>, InstanceId) {
    use crate::scene::live::SceneSource;
    let template = crate::scene::live::BundledScenes
        .read("@asterune/character:Animations")
        .expect("the character package's clips");
    let sequence = template
        .arena
        .find_first_child(template.root, name, false)
        .unwrap_or_else(|| panic!("the package has no clip {name}"));
    (template, sequence)
}

#[test]
fn shipped_animations_load_as_clips() {
    for name in ["walk", "run", "idle-1", "climb", "wave", "swim"] {
        let (template, sequence) = package_clip(name);
        let arena = &template.arena;
        let clip = Clip::from_arena(arena, sequence)
            .unwrap_or_else(|| panic!("{name} does not read as a clip"));
        assert!(
            clip.markers.len() >= 2,
            "{name} has {} keyframes",
            clip.markers.len()
        );
        assert!(clip.length() > 0.0, "{name} has no length");
        let root = clip
            .track("RootPart")
            .unwrap_or_else(|| panic!("{name} has no RootPart pose"));
        assert_eq!(
            root.parent, ROOT_POSE_PARENT,
            "{name}'s root pose is nested"
        );
        let torso = clip
            .track("Torso")
            .unwrap_or_else(|| panic!("{name} does not move the Torso"));
        assert!(!torso.keys.is_empty());
        assert_eq!(torso.parent, "RootPart");
        for limb in ["Right Arm", "Left Arm", "Right Leg", "Left Leg", "Head"] {
            let track = clip
                .track(limb)
                .unwrap_or_else(|| panic!("{name} does not move the {limb}"));
            let parent = match limb {
                "Head" => "Neck_01",
                "Right Arm" => "RightShoulder",
                "Left Arm" => "LeftShoulder",
                _ => "Torso",
            };
            assert_eq!(track.parent, parent, "{name}/{limb}");
        }
        let names: std::collections::BTreeSet<&str> = clip
            .tracks
            .iter()
            .map(|track| track.name.as_str())
            .collect();
        for at in [0.0_f32, clip.length() * 0.5, clip.length()] {
            let transforms = joint_transforms(&clip, at);
            assert_eq!(
                transforms.len(),
                names.len(),
                "{name} lost a track at {at}s: {:?}",
                clip.tracks
                    .iter()
                    .map(|t| (t.parent.clone(), t.name.clone(), t.keys.len()))
                    .collect::<Vec<_>>()
            );
            for (track, (position, rotation)) in &transforms {
                assert!(
                    position.is_finite() && rotation.is_finite(),
                    "{name}'s {track} sampled to something that is not a number at {at}s"
                );
            }
        }
    }
}

#[test]
fn shipped_animation_astx_round_trip() {
    let (template, sequence) = package_clip("walk");
    let arena = &template.arena;
    let before = Clip::from_arena(arena, sequence).expect("a clip");
    let saved = serialize::save_astx(arena).unwrap();
    let reloaded = serialize::load_astx(&saved).expect("the save loads");
    let sequence = reloaded
        .iter()
        .find(|node| node.class == ClassId::KeyframeSequence && node.name == "walk")
        .map(|node| node.id)
        .expect("the sequence survives");
    let after = Clip::from_arena(&reloaded, sequence).expect("a clip");
    assert_eq!(before.looped, after.looped);
    assert_eq!(before.priority, after.priority);
    assert_eq!(before.markers.len(), after.markers.len());
    assert_eq!(before.tracks.len(), after.tracks.len());
    assert!((before.length() - after.length()).abs() < 1e-5);
    for track in &before.tracks {
        let same = after
            .track(&track.name)
            .unwrap_or_else(|| panic!("{} did not survive the save", track.name));
        assert_eq!(
            track.keys.len(),
            same.keys.len(),
            "{} lost keys",
            track.name
        );
        assert_eq!(track.parent, same.parent);
        for (one, two) in track.keys.iter().zip(&same.keys) {
            assert!((one.time - two.time).abs() < 1e-5);
            assert!(one.sample.rotation.abs_diff_eq(two.sample.rotation, 1e-5));
            assert!((one.sample.position - two.sample.position).length() < 1e-5);
            assert_eq!(
                one.easing_style, two.easing_style,
                "{} lost easing",
                track.name
            );
            assert_eq!(one.easing_direction, two.easing_direction);
        }
    }
}

#[test]
fn track_parent_matches_sampler_lookup() {
    let rig = Rig::new();
    let skeleton = RigSkeleton::from_arena(&rig.arena, rig.model);
    assert!(!skeleton.joints.is_empty());
    for joint in &skeleton.joints {
        let object0 = skeleton
            .parts
            .get(&joint.object0)
            .expect("a joint of the rig names a part of the rig");
        assert_eq!(
            skeleton.track_parent(joint),
            object0.name,
            "{} would be written somewhere the sampler does not look",
            joint.track()
        );
    }
    let shoulder = skeleton.joint_by_track("Right Arm").expect("shoulder");
    assert_eq!(skeleton.track_parent(shoulder), skeleton.root_name);
}

const BODY: &str = "@asterune/character:Body";

fn built() -> (World, BuiltRig) {
    let mut world = World::from_instance_arena(
        RuntimeContext::Studio,
        DataModel::new(RuntimeContext::Studio).instances,
    )
    .expect("a Studio world");
    let world_root = world.world_root_id();
    let rig = build_rig(
        &mut world,
        world_root,
        &RigOptions {
            scene: BODY,
            origin: Vec3::ZERO,
        },
    )
    .expect("the rig builds");
    (world, rig)
}

fn jointed() -> (World, InstanceId) {
    let mut arena = DataModel::new(RuntimeContext::Studio).instances;
    let world_root = arena
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("a Studio DataModel has a world");
    let model = arena.allocate(
        ClassId::Object,
        "Crane",
        InstanceComponent::Object(Default::default()),
    );
    arena
        .set_parent(model, Some(world_root))
        .expect("parent the model");

    let mut sized = |name: &str, centre: Vec3, size: Vec3| {
        let mut component = crate::instance::object::Recipe::Block.object();
        component.frame = crate::instance::object::Pose::at(centre);
        component.geometry.as_mut().unwrap().size = size;
        let id = arena.allocate(ClassId::Object, name, InstanceComponent::Object(component));
        arena.set_parent(id, Some(model)).expect("parent the part");
        (id, centre)
    };

    let placed: Vec<(&str, (InstanceId, Vec3))> = vec![
        (
            "RootPart",
            sized(
                "RootPart",
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(2.0, 2.0, 1.0),
            ),
        ),
        (
            "LowerTorso",
            sized(
                "LowerTorso",
                Vec3::new(0.0, 3.2, 0.0),
                Vec3::new(2.0, 0.4, 1.0),
            ),
        ),
        (
            "UpperTorso",
            sized(
                "UpperTorso",
                Vec3::new(0.0, 4.2, 0.0),
                Vec3::new(2.0, 1.6, 1.0),
            ),
        ),
        (
            "Head",
            sized("Head", Vec3::new(0.0, 5.5, 0.0), Vec3::new(2.0, 1.0, 1.0)),
        ),
        (
            "RightUpperArm",
            sized(
                "RightUpperArm",
                Vec3::new(1.5, 4.3, 0.0),
                Vec3::new(1.0, 1.4, 1.0),
            ),
        ),
        (
            "RightLowerArm",
            sized(
                "RightLowerArm",
                Vec3::new(1.5, 3.0, 0.0),
                Vec3::new(1.0, 1.2, 1.0),
            ),
        ),
        (
            "RightHand",
            sized(
                "RightHand",
                Vec3::new(1.5, 2.2, 0.0),
                Vec3::new(1.0, 0.4, 1.0),
            ),
        ),
        (
            "LeftUpperArm",
            sized(
                "LeftUpperArm",
                Vec3::new(-1.5, 4.3, 0.0),
                Vec3::new(1.0, 1.4, 1.0),
            ),
        ),
    ];
    let at = |name: &str| {
        placed
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, slot)| *slot)
            .unwrap_or_else(|| panic!("{name} is in the rig"))
    };

    for (name, object0, object1, pivot) in [
        ("Root", "RootPart", "LowerTorso", Vec3::new(0.0, 3.0, 0.0)),
        (
            "Waist",
            "LowerTorso",
            "UpperTorso",
            Vec3::new(0.0, 3.4, 0.0),
        ),
        ("Neck", "UpperTorso", "Head", Vec3::new(0.0, 5.0, 0.0)),
        (
            "RightShoulder",
            "UpperTorso",
            "RightUpperArm",
            Vec3::new(1.0, 5.0, 0.0),
        ),
        (
            "RightElbow",
            "RightUpperArm",
            "RightLowerArm",
            Vec3::new(1.5, 3.6, 0.0),
        ),
        (
            "RightWrist",
            "RightLowerArm",
            "RightHand",
            Vec3::new(1.5, 2.4, 0.0),
        ),
        (
            "LeftShoulder",
            "UpperTorso",
            "LeftUpperArm",
            Vec3::new(-1.0, 5.0, 0.0),
        ),
    ] {
        let (id0, centre0) = at(object0);
        let (id1, centre1) = at(object1);
        motor(&mut arena, name, id0, id1, pivot - centre0, pivot - centre1);
    }

    let world = World::from_instance_arena(RuntimeContext::Studio, arena).expect("a Studio world");
    (world, model)
}

#[test]
fn extra_rig_joints_read() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);
    assert_eq!(
        skeleton.joints.len(),
        7,
        "every Motor6D under the model is a joint"
    );
    assert_eq!(skeleton.root_name, "RootPart");
    for limb in [
        "LowerTorso",
        "UpperTorso",
        "RightUpperArm",
        "RightLowerArm",
        "RightHand",
        "LeftUpperArm",
        "Head",
    ] {
        assert!(
            skeleton.joint_by_track(limb).is_some(),
            "no joint for {limb}: the skeleton is not reading the whole rig"
        );
    }
}

#[test]
fn mannequin_binds_both_surfaces() {
    let (world, built) = built();
    assert_eq!(built.parts, 25);
    assert_eq!(built.joints, 22);

    let skeleton = RigSkeleton::from_arena(world.instances(), built.model);
    assert_eq!(skeleton.joints.len(), 22);
    for (name, gray) in [("Shell", 0.39), ("Joints", 0.009)] {
        let id = world
            .instances()
            .find_first_child(built.root, name, false)
            .unwrap();
        let part = world.object(id).unwrap();
        assert_eq!(
            part.renderable.as_ref().unwrap().color,
            [gray, gray, gray, 1.0]
        );
        let pose = world.skin_pose(id).expect("skin data");
        assert_eq!(pose.skin.len(), 22);
        assert!(
            pose.skin
                .iter()
                .all(|matrix| matrix.abs_diff_eq(glam::Mat4::IDENTITY, 1e-4))
        );
        for bone in pose.binding.names.keys() {
            assert!(skeleton.joint_by_track(bone).is_some(), "{bone}");
        }
    }
    assert_eq!(skeleton.root, Some(built.root));
    assert_eq!(skeleton.root_name, "RootPart");
    assert_eq!(skeleton.tracks()[0], "Torso");
    for limb in ["Head", "Right Arm", "Left Arm", "Right Leg", "Left Leg"] {
        assert!(
            skeleton.joint_by_track(limb).is_some(),
            "{limb} has no joint"
        );
    }
    assert!(
        world
            .object(built.model)
            .is_some_and(|object| object.animator().is_some()),
        "a rig is played animations on by its Animator"
    );
}

#[test]
fn mannequin_shell_faces_follow_vertex_normals() {
    let (world, built) = built();
    let id = world
        .instances()
        .find_first_child(built.root, "Shell", false)
        .unwrap();
    let geometry = world.object(id).unwrap().geometry.as_ref().unwrap();
    let shell = geometry.source.mesh().unwrap().baked();
    assert!(!shell.indices.is_empty());
    for triangle in shell.indices.as_chunks::<3>().0 {
        let vertices = triangle.map(|i| shell.vertices[i as usize]);
        let [a, b, c] = vertices.map(|v| Vec3::from(v.position));
        let face = (b - a).cross(c - a);
        for v in vertices {
            assert!(
                face.dot(Vec3::from(v.normal)) > 0.0,
                "inverted shell triangle {triangle:?}"
            );
        }
    }
}

#[test]
fn template_rest_pose_matches_authored_positions() {
    let (world, built) = built();
    let skeleton = RigSkeleton::from_arena(world.instances(), built.model);
    for (id, position, rotation) in skeleton.pose(&BTreeMap::new(), None) {
        let authored = skeleton.parts.get(&id).expect("a placed part of the rig");
        assert!(
            (position - authored.position).length() < 1e-4,
            "{} rests at {position:?} rather than {:?}",
            authored.name,
            authored.position,
        );
        assert!(rotation.angle_between(authored.rotation).abs() < 1e-4);
    }
}

#[test]
fn built_rig_origin_at_floor() {
    let mut world = World::from_instance_arena(
        RuntimeContext::Studio,
        DataModel::new(RuntimeContext::Studio).instances,
    )
    .expect("a Studio world");
    let world_root = world.world_root_id();
    let rig = build_rig(
        &mut world,
        world_root,
        &RigOptions {
            scene: BODY,
            origin: Vec3::new(10.0, 4.0, -2.0),
        },
    )
    .expect("the rig builds");
    let skeleton = RigSkeleton::from_arena(world.instances(), rig.model);
    let lowest = skeleton
        .parts
        .values()
        .map(|part| part.position.y - part.size.y * 0.5)
        .fold(f32::INFINITY, f32::min);
    assert!(
        (lowest - 4.0).abs() < 1e-4,
        "the rig's underside is at {lowest}, not at the origin's 4.0"
    );
    for part in skeleton.parts.values() {
        assert!(part.position.x >= 8.0 && part.position.x <= 12.0);
    }
}

#[test]
fn ik_chain_respects_length() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);

    let two = chain_to(&skeleton, "RightHand", 2);
    let names: Vec<&str> = two.iter().map(|joint| joint.track()).collect();
    assert_eq!(names, vec!["RightLowerArm", "RightHand"]);

    let three = chain_to(&skeleton, "RightHand", 3);
    let names: Vec<&str> = three.iter().map(|joint| joint.track()).collect();
    assert_eq!(names, vec!["RightUpperArm", "RightLowerArm", "RightHand"]);

    let all = chain_to(&skeleton, "RightHand", 40);
    assert_eq!(all.first().map(|joint| joint.track()), Some("LowerTorso"));

    assert!(chain_to(&skeleton, "Nothing", 2).is_empty());

    assert!(chain_to(&skeleton, "RightHand", 0).is_empty());
    assert!(
        solve_ik(
            &skeleton,
            &BTreeMap::new(),
            None,
            &IkGoal::new("RightHand", Vec3::new(9.0, 9.0, 9.0)).with_length(0),
        )
        .is_none(),
        "a zero-length goal solves nothing"
    );
}

#[test]
fn ik_reaches_reachable_goal() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);
    let hand = skeleton
        .joint_by_track("RightHand")
        .expect("a hand")
        .object1;
    let rest = skeleton
        .parts
        .get(&hand)
        .map(|part| part.position)
        .expect("the hand rests somewhere");
    let goal = rest + Vec3::new(0.0, 1.0, 1.0);

    let solved = ik::solve(
        &skeleton,
        &BTreeMap::new(),
        None,
        &IkGoal::new("RightHand", goal).with_length(3),
    )
    .expect("a chain to solve");

    let placed: BTreeMap<InstanceId, Vec3> = skeleton
        .pose(&solved, None)
        .into_iter()
        .map(|(id, position, _)| (id, position))
        .collect();
    let landed = placed.get(&hand).copied().expect("the hand is placed");
    assert!(
        landed.distance(goal) <= ik::TOLERANCE,
        "the hand landed at {landed:?}, {:.3} metres from {goal:?}",
        landed.distance(goal)
    );
}

#[test]
fn ik_solve_scope() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);
    let hand = skeleton
        .joint_by_track("RightHand")
        .expect("a hand")
        .object1;
    let goal = skeleton.parts[&hand].position + Vec3::new(0.5, -1.0, 1.0);

    let solved = ik::solve(
        &skeleton,
        &BTreeMap::new(),
        None,
        &IkGoal::new("RightHand", goal).with_length(2),
    )
    .expect("a chain to solve");

    let touched: Vec<&str> = solved.keys().map(String::as_str).collect();
    for track in &touched {
        assert!(
            ["RightLowerArm", "RightHand"].contains(track),
            "the solve moved {track}, which is not in a two-joint chain from the hand"
        );
    }
    assert!(!touched.is_empty());
}

#[test]
fn ik_unreachable_goal_extends_chain() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);
    let hand = skeleton
        .joint_by_track("RightHand")
        .expect("a hand")
        .object1;
    let goal = Vec3::new(400.0, 3.0, 0.0);

    let solved = ik::solve(
        &skeleton,
        &BTreeMap::new(),
        None,
        &IkGoal::new("RightHand", goal).with_length(3),
    )
    .expect("a chain to solve");
    let placed = skeleton.pose(&solved, None);
    let lookup: BTreeMap<InstanceId, (Vec3, Quat)> = placed
        .iter()
        .map(|(id, position, rotation)| (*id, (*position, *rotation)))
        .collect();

    for joint in &skeleton.joints {
        let (Some(parent), Some(child)) = (lookup.get(&joint.object0), lookup.get(&joint.object1))
        else {
            continue;
        };
        let transform = solved
            .get(joint.track())
            .copied()
            .unwrap_or((Vec3::ZERO, Quat::IDENTITY));
        let (position, _) = joint.place(*parent, transform);
        assert!(
            (position - child.0).length() < 1e-3,
            "{} is not where its joint puts it",
            joint.track()
        );
    }

    let reached = lookup[&hand].0.distance(goal);
    let before = skeleton.parts[&hand].position.distance(goal);
    assert!(
        reached < before,
        "the solve left the hand {reached:.2} away, no nearer than the {before:.2} it started at"
    );
}

#[test]
fn ik_goal_rotation_orients_tip() {
    let (world, model) = jointed();
    let skeleton = RigSkeleton::from_arena(world.instances(), model);
    let hand = skeleton
        .joint_by_track("RightHand")
        .expect("a hand")
        .object1;
    let goal = skeleton.parts[&hand].position + Vec3::new(0.0, 0.5, 0.5);
    let facing = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);

    let solved = ik::solve(
        &skeleton,
        &BTreeMap::new(),
        None,
        &IkGoal::new("RightHand", goal)
            .with_length(3)
            .with_rotation(Some(facing)),
    )
    .expect("a chain to solve");

    let landed = skeleton
        .pose(&solved, None)
        .into_iter()
        .find(|(id, _, _)| *id == hand)
        .expect("the hand is placed");
    assert!(
        landed.2.angle_between(facing).abs() < 1e-3,
        "the hand faces {:?} rather than the requested {facing:?}",
        landed.2
    );
}

#[test]
fn ik_invalid_goal_returns_none() {
    let (world, built) = built();
    let skeleton = RigSkeleton::from_arena(world.instances(), built.model);
    assert!(
        ik::solve(
            &skeleton,
            &BTreeMap::new(),
            None,
            &IkGoal::new("A Wall", Vec3::new(1.0, 1.0, 1.0)),
        )
        .is_none()
    );
    assert!(
        ik::solve(
            &skeleton,
            &BTreeMap::new(),
            None,
            &IkGoal::new("Right Arm", Vec3::new(f32::NAN, 0.0, 0.0)),
        )
        .is_none()
    );
}

#[test]
fn pose_scale_reaches_part() {
    let mut rig = Rig::new();
    let id = sequence(
        &mut rig.arena,
        rig.model,
        &[(0.0, Quat::IDENTITY, 0, 0), (1.0, Quat::IDENTITY, 0, 0)],
        "Right Arm",
    );
    let last_key = rig.arena.children(id).last().copied().unwrap();
    let pose = rig.arena.children(last_key)[0];
    if let Some(InstanceComponent::Pose(pose)) =
        rig.arena.get_mut(pose).map(|node| &mut node.component)
    {
        pose.scale = Vec3::new(3.0, 1.0, 1.0);
    }
    let clip = Clip::from_arena(&rig.arena, id).expect("clip");
    let layout = RigLayout::from_arena(&rig.arena, rig.model);
    let arm = layout.index_of("Right Arm").expect("the arm is a joint");
    let mut sampled = Pose::default();
    sample_clip(
        &clip,
        &ClipBinding::native(&clip, &layout),
        0.5,
        layout.len(),
        &mut SampleScratch::default(),
        &mut sampled,
    );
    assert_eq!(
        sampled.scale_of(arm),
        Vec3::new(2.0, 1.0, 1.0),
        "halfway from 1 to 3"
    );

    let mut blended = Pose::rest(layout.len());
    blended.overlay(&sampled, 0.5, None);
    assert_eq!(
        blended.scale_of(arm),
        Vec3::new(1.5, 1.0, 1.0),
        "half of it over rest"
    );

    write_pose(&mut rig.arena, &layout, &sampled);
    assert_eq!(
        rig.arena.object(rig.upper).unwrap().pose_scale,
        Vec3::new(2.0, 1.0, 1.0)
    );
    assert_eq!(
        rig.arena.object(rig.lower).unwrap().pose_scale,
        Vec3::new(2.0, 1.0, 1.0),
        "the hand inherits the arm's"
    );
}

#[test]
fn parent_scale_updates_child_position() {
    let rig = Rig::new();
    let mut world =
        World::from_instance_arena(RuntimeContext::Studio, rig.arena).expect("a Studio world");
    let shoulder = world
        .instances()
        .descendants(rig.model)
        .into_iter()
        .find(|id| {
            world
                .instances()
                .get(*id)
                .is_some_and(|node| node.name == "RightShoulder")
        })
        .expect("the shoulder");
    if let Some(InstanceComponent::Joint(joint)) = world
        .instances_mut()
        .get_mut(shoulder)
        .map(|node| &mut node.component)
    {
        joint.c1_position = Vec3::new(-0.5, 0.0, 0.0);
    }
    let layout = RigLayout::from_arena(world.instances(), rig.model);
    let arm = layout.index_of("Right Arm").expect("the arm is a joint");
    let mut pose = Pose::rest(layout.len());
    pose.scale[arm] = Vec3::new(2.0, 1.0, 1.0);
    write_pose(world.instances_mut(), &layout, &pose);
    world.pose_rig(rig.model);

    let at = |id| world.world_pose(id).expect("placed").position;
    assert!(
        (at(rig.upper) - Vec3::new(2.5, 3.0, 0.0)).length() < 1e-4,
        "{:?}",
        at(rig.upper)
    );
    assert!(
        (at(rig.lower) - Vec3::new(4.5, 3.0, 0.0)).length() < 1e-4,
        "{:?}",
        at(rig.lower)
    );
}

#[test]
fn pose_scale_resizes_collider() {
    let rig = Rig::new();
    let mut world =
        World::from_instance_arena(RuntimeContext::Studio, rig.arena).expect("a Studio world");
    let layout = RigLayout::from_arena(world.instances(), rig.model);
    let arm = layout.index_of("Right Arm").expect("the arm is a joint");
    let size = |world: &World, id| {
        world
            .physics_scene()
            .collider(id)
            .expect("the part collides")
            .shape
            .size
    };
    assert_eq!(size(&world, rig.upper), Vec3::ONE);

    let mut pose = Pose::rest(layout.len());
    pose.scale[arm] = Vec3::new(2.0, 1.0, 0.5);
    write_pose(world.instances_mut(), &layout, &pose);
    let near = |got: Vec3, want: Vec3| (got / want - Vec3::ONE).abs().max_element() < 0.01;
    let grown = size(&world, rig.upper);
    assert!(near(grown, Vec3::new(2.0, 1.0, 0.5)), "{grown}");
    let hand = size(&world, rig.lower);
    assert!(
        near(hand, Vec3::new(2.0, 1.0, 0.5)),
        "the hand inherits: {hand}"
    );

    let resolved = world.physics_scene().revision();
    pose.scale[arm] = Vec3::new(2.004, 1.0, 0.5);
    write_pose(world.instances_mut(), &layout, &pose);
    let part = world.instances().object(rig.upper).expect("the arm");
    assert_eq!(
        part.pose_scale,
        Vec3::new(2.004, 1.0, 0.5),
        "it draws at the new scale"
    );
    assert_eq!(size(&world, rig.upper), grown);
    let changed: Vec<_> = world
        .physics_scene()
        .colliders_changed_since(resolved)
        .expect("logged")
        .collect();
    assert!(changed.is_empty(), "no collider rebuilt: {changed:?}");

    pose.scale[arm] = Vec3::ONE;
    write_pose(world.instances_mut(), &layout, &pose);
    assert_eq!(
        size(&world, rig.upper),
        Vec3::ONE,
        "back to its own size exactly"
    );
}
