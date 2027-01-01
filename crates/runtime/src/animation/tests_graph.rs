use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

use glam::{Quat, Vec2, Vec3};

use super::character::{HumanBone, Side, bone_of, classify};
use super::controls::{
    ControlSpec, ControlState, Floor, FootSpec, IkSolver, NoGround, apply_control, fabrik, two_bone,
};
use super::graph::{
    ConditionOp, GraphDef, LayerBlend, Motion, ParameterKind, Point1D, Point2D, StateDef,
    TransitionDef,
};
use super::graph_eval::{ClipSet, GraphEvent, GraphRuntime};
use super::mask::{MaskDef, MaskPreset};
use super::player::AnimationTarget;
use super::pose::{LayoutJoint, Pose, PoseMix, RigLayout, Transform};
use super::retarget::{RetargetBinding, SourceSkeleton, auto_map, build_profile};
use super::*;
use crate::datamodel::{DataModel, RuntimeContext};
use crate::instance::InstanceId;
use crate::world::World;

fn stock_rig() -> (World, RigLayout) {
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
            scene: "@asterune/character:Body",
            origin: Vec3::ZERO,
        },
    )
    .expect("the rig builds");
    let layout = RigLayout::from_arena(world.instances(), rig.model);
    (world, layout)
}

fn chain_layout(rows: &[(&str, Option<usize>, Vec3, Quat)]) -> RigLayout {
    let mut joints: Vec<LayoutJoint> = Vec::new();
    for (index, (name, up, offset, turn)) in rows.iter().enumerate() {
        let depth = up.map_or(0, |up| joints[up].depth + 1);
        joints.push(LayoutJoint {
            motor: 100 + index as InstanceId,
            name: format!("{name}Joint"),
            parent: up.map_or("Root".to_owned(), |up| rows[up].0.to_owned()),
            child: (*name).to_owned(),
            object0: up.map_or(1, |up| 200 + up as InstanceId),
            object1: 200 + index as InstanceId,
            up: *up,
            c0: Transform::new(*offset, *turn),
            c1: Transform::new(Vec3::ZERO, *turn),
            depth,
        });
    }
    let mut layout = RigLayout::from_joints(joints);
    layout.root = Some(1);
    layout.root_name = "Root".to_owned();
    layout
}

fn key(time: f32, rotation: Quat, position: Vec3) -> ClipKey {
    ClipKey {
        pose: 0,
        keyframe: 0,
        time,
        sample: PoseSample {
            position,
            rotation,
            ..PoseSample::default()
        },
        easing_style: 0,
        easing_direction: 0,
    }
}

fn clip(name: &str, looped: bool, tracks: Vec<(&str, &str, Vec<ClipKey>)>) -> Clip {
    let mut out = Clip {
        name: name.to_owned(),
        looped,
        ..Clip::default()
    };
    let mut times: Vec<f32> = Vec::new();
    for (parent, child, keys) in tracks {
        for key in &keys {
            if !times.contains(&key.time) {
                times.push(key.time);
            }
        }
        out.tracks.push(ClipTrack {
            name: child.to_owned(),
            parent: parent.to_owned(),
            keys,
        });
    }
    times.sort_by(f32::total_cmp);
    out.markers = times
        .into_iter()
        .map(|time| ClipMarker {
            id: 0,
            name: "Keyframe".to_owned(),
            time,
            poses: 1,
        })
        .collect();
    out
}

fn arm_clip(name: &str, angle: f32, looped: bool) -> Clip {
    clip(
        name,
        looped,
        vec![(
            "Torso",
            "Right Arm",
            vec![
                key(0.0, Quat::IDENTITY, Vec3::ZERO),
                key(1.0, Quat::from_rotation_x(angle), Vec3::ZERO),
            ],
        )],
    )
}

fn hold(name: &str, angle: f32) -> Clip {
    clip(
        name,
        true,
        vec![(
            "Torso",
            "Right Arm",
            vec![
                key(0.0, Quat::from_rotation_x(angle), Vec3::ZERO),
                key(1.0, Quat::from_rotation_x(angle), Vec3::ZERO),
            ],
        )],
    )
}

fn arm_angle(layout: &RigLayout, pose: &Pose) -> f32 {
    let index = layout.index_of("Right Arm").expect("an arm");
    let (axis, angle) = pose.local[index].rotation.to_axis_angle();
    if axis.x < 0.0 { -angle } else { angle }
}

fn graph(states: Vec<StateDef>, transitions: Vec<TransitionDef>) -> GraphDef {
    let mut def = GraphDef::default();
    def.layers[0].machine.states = states;
    def.layers[0].machine.transitions = transitions;
    def.layers[0].machine.entry = def.layers[0]
        .machine
        .states
        .first()
        .map(|state| state.name.clone());
    def
}

fn step(runtime: &mut GraphRuntime, clips: &ClipSet, layout: &RigLayout, seconds: f32) -> Pose {
    let mut pose = Pose::default();
    let steps = (seconds / (1.0 / 60.0)).round().max(1.0) as usize;
    for _ in 0..steps {
        runtime.advance(seconds / steps as f32, clips);
        runtime.evaluate(clips, layout, None, &mut pose);
    }
    pose
}

#[test]
fn names_from_many_rigs_read_as_body_parts() {
    let cases = [
        ("Right Arm", Some(HumanBone::UpperArm(Side::Right))),
        ("Left Leg", Some(HumanBone::UpperLeg(Side::Left))),
        ("Torso", Some(HumanBone::Hips)),
        ("LeftUpperArm", Some(HumanBone::UpperArm(Side::Left))),
        ("RightLowerLeg", Some(HumanBone::LowerLeg(Side::Right))),
        ("UpperTorso", Some(HumanBone::Chest)),
        (
            "mixamorig:LeftForeArm",
            Some(HumanBone::LowerArm(Side::Left)),
        ),
        (
            "mixamorig:RightUpLeg",
            Some(HumanBone::UpperLeg(Side::Right)),
        ),
        ("mixamorig:Head", Some(HumanBone::Head)),
        ("upperarm_r", Some(HumanBone::UpperArm(Side::Right))),
        ("calf_l", Some(HumanBone::LowerLeg(Side::Left))),
        ("upper_arm.L", Some(HumanBone::UpperArm(Side::Left))),
        ("thigh.R", Some(HumanBone::UpperLeg(Side::Right))),
        ("hand_l", Some(HumanBone::Hand(Side::Left))),
        ("clavicle_r", Some(HumanBone::Shoulder(Side::Right))),
        ("neck_01", Some(HumanBone::Neck)),
        ("RootPart", None),
        ("Sword", None),
    ];
    for (name, expected) in cases {
        assert_eq!(bone_of(name), expected, "{name}");
    }
    assert_eq!(HumanBone::UpperArm(Side::Left).name(), "LeftUpperArm");
    assert_eq!(
        HumanBone::from_name("RightFoot"),
        Some(HumanBone::Foot(Side::Right))
    );
    assert_eq!(
        HumanBone::Hand(Side::Left).mirrored(),
        HumanBone::Hand(Side::Right)
    );
}

#[test]
fn mixamo_legs_and_numbered_spines_classify_by_position() {
    let layout = chain_layout(&[
        ("mixamorig:Hips", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("mixamorig:Spine", Some(0), Vec3::Y * 0.3, Quat::IDENTITY),
        ("mixamorig:Spine1", Some(1), Vec3::Y * 0.3, Quat::IDENTITY),
        ("mixamorig:Spine2", Some(2), Vec3::Y * 0.3, Quat::IDENTITY),
        (
            "mixamorig:LeftUpLeg",
            Some(0),
            Vec3::new(-0.3, -0.1, 0.0),
            Quat::IDENTITY,
        ),
        ("mixamorig:LeftLeg", Some(4), Vec3::Y * -1.2, Quat::IDENTITY),
        (
            "mixamorig:LeftArm",
            Some(3),
            Vec3::new(-0.5, 0.3, 0.0),
            Quat::IDENTITY,
        ),
        (
            "mixamorig:LeftForeArm",
            Some(6),
            Vec3::X * -0.8,
            Quat::IDENTITY,
        ),
    ]);
    let bones = classify(&layout);
    assert_eq!(bones[0], Some(HumanBone::Hips));
    assert_eq!(bones[1], Some(HumanBone::Spine));
    assert_eq!(bones[2], Some(HumanBone::Chest));
    assert_eq!(bones[3], Some(HumanBone::UpperChest));
    assert_eq!(bones[4], Some(HumanBone::UpperLeg(Side::Left)));
    assert_eq!(bones[5], Some(HumanBone::LowerLeg(Side::Left)));
    assert_eq!(bones[6], Some(HumanBone::UpperArm(Side::Left)));
    assert_eq!(bones[7], Some(HumanBone::LowerArm(Side::Left)));
}

#[test]
fn mannequin_layout_is_parent_first() {
    let (world, layout) = stock_rig();

    assert_eq!(layout.root_name, "RootPart");
    let torso = layout.index_of("Torso").unwrap();
    assert_eq!(layout.joints[torso].up, None);
    for (parent, child) in [
        ("Torso", "Spine"),
        ("UpperChest", "Neck_01"),
        ("Neck_01", "Head"),
        ("Left Arm", "LeftLowerArm"),
        ("LeftLowerArm", "LeftHand"),
        ("Right Leg", "RightLowerLeg"),
        ("RightLowerLeg", "RightFoot"),
    ] {
        let up = layout.index_of(parent).unwrap();
        let index = layout.index_of(child).unwrap();
        assert_eq!(layout.joints[index].up, Some(up));
        assert!(index > up);
        assert_eq!(layout.joints[index].depth, layout.joints[up].depth + 1);
    }
    assert_eq!(layout.subtree(torso).len(), 22);
    let root = layout.root_transform(world.instances());
    let placed = layout.world(&Pose::rest(layout.len()).local, root);
    let head = layout.index_of("Head").unwrap();
    let built = world
        .instances()
        .iter()
        .find(|node| node.name == "Head")
        .and_then(|node| world.world_pose(node.id))
        .expect("the head");
    assert!(placed[head].translation.abs_diff_eq(built.position, 1e-4));
}

#[test]
fn overlay_preserves_unmasked_pose() {
    let mut base = Pose::rest(2);
    base.local[0] = Transform::new(Vec3::X, Quat::IDENTITY);
    base.cover[0] = 1.0;
    let mut top = Pose::rest(2);
    top.local[1] = Transform::new(Vec3::Y, Quat::from_rotation_z(1.0));
    top.cover[1] = 1.0;
    base.overlay(&top, 1.0, None);
    assert_eq!(
        base.local[0].translation,
        Vec3::X,
        "the uncovered joint keeps its pose"
    );
    assert!(base.local[1].translation.abs_diff_eq(Vec3::Y, 1e-6));
    let mut half = Pose::rest(2);
    half.overlay(&top, 0.5, Some(&[1.0, 0.5]));
    assert!(half.local[1].translation.abs_diff_eq(Vec3::Y * 0.25, 1e-5));
}

#[test]
fn additive_poses_add_on_top() {
    let mut base = Pose::rest(1);
    base.local[0] = Transform::new(Vec3::X, Quat::from_rotation_y(0.5));
    base.cover[0] = 1.0;
    let mut delta = Pose::rest(1);
    delta.local[0] = Transform::new(Vec3::Y, Quat::from_rotation_y(0.25));
    delta.cover[0] = 1.0;
    base.add(&delta, 1.0, None);
    assert!(
        base.local[0]
            .translation
            .abs_diff_eq(Vec3::new(1.0, 1.0, 0.0), 1e-5)
    );
    assert!(
        base.local[0]
            .rotation
            .abs_diff_eq(Quat::from_rotation_y(0.75), 1e-5)
    );
    let mut sample = Pose::rest(1);
    sample.local[0] = Transform::new(Vec3::Z, Quat::from_rotation_x(0.4));
    let mut reference = Pose::rest(1);
    reference.local[0] = Transform::new(Vec3::Z, Quat::from_rotation_x(0.1));
    sample.subtract(&reference);
    assert!(sample.local[0].translation.abs_diff_eq(Vec3::ZERO, 1e-6));
    assert!(
        sample.local[0]
            .rotation
            .abs_diff_eq(Quat::from_rotation_x(0.3), 1e-5)
    );
}

#[test]
fn mixing_averages_and_reports_cover() {
    let mut a = Pose::rest(2);
    a.local[0] = Transform::new(Vec3::X, Quat::IDENTITY);
    a.cover[0] = 1.0;
    let mut b = Pose::rest(2);
    b.local[0] = Transform::new(Vec3::NEG_X, Quat::IDENTITY);
    b.cover = vec![1.0, 1.0];
    let mut mix = PoseMix::new(2);
    mix.add(&a, 0.75);
    mix.add(&b, 0.25);
    let mut out = Pose::default();
    mix.finish(&mut out);
    assert!(out.local[0].translation.abs_diff_eq(Vec3::X * 0.5, 1e-5));
    assert!((out.cover[0] - 1.0).abs() < 1e-5);
    assert!(
        (out.cover[1] - 0.25).abs() < 1e-5,
        "only b spoke for joint 1"
    );
}

#[test]
fn mask_weights_propagate_to_descendants() {
    let (_, layout) = stock_rig();
    let mask = MaskDef::new("Arm")
        .with("Torso", 0.5, true)
        .with("Left Arm", 0.0, false);
    let weights = mask.resolve(&layout);
    let at = |name: &str| weights[layout.index_of(name).unwrap()];
    assert_eq!(at("Torso"), 0.5);
    assert_eq!(at("Head"), 0.5);
    assert_eq!(at("Left Arm"), 0.0);
    assert_eq!(at("Right Leg"), 0.5);
    let only = MaskDef::new("Only")
        .with("Torso", 1.0, false)
        .resolve(&layout);
    assert_eq!(only.iter().filter(|weight| **weight > 0.0).count(), 1);
}

fn r6_layout() -> RigLayout {
    chain_layout(&[
        ("Torso", None, Vec3::Y, Quat::IDENTITY),
        ("Head", Some(0), Vec3::Y, Quat::IDENTITY),
        ("Left Arm", Some(0), Vec3::NEG_X, Quat::IDENTITY),
        ("Right Arm", Some(0), Vec3::X, Quat::IDENTITY),
        (
            "Left Leg",
            Some(0),
            Vec3::new(-0.5, -1.0, 0.0),
            Quat::IDENTITY,
        ),
        (
            "Right Leg",
            Some(0),
            Vec3::new(0.5, -1.0, 0.0),
            Quat::IDENTITY,
        ),
    ])
}

#[test]
fn mask_presets_pick_regions_of_r6_rig() {
    let layout = r6_layout();
    let names = |preset: MaskPreset| {
        let weights = preset.build(&layout).resolve(&layout);
        let mut names: Vec<String> = layout
            .joints
            .iter()
            .zip(weights)
            .filter(|(_, weight)| *weight > 0.0)
            .map(|(joint, _)| joint.child.clone())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        names(MaskPreset::UpperBody),
        vec!["Head", "Left Arm", "Right Arm"]
    );
    assert_eq!(
        names(MaskPreset::LowerBody),
        vec!["Left Leg", "Right Leg", "Torso"]
    );
    assert_eq!(names(MaskPreset::RightArm), vec!["Right Arm"]);
    assert_eq!(names(MaskPreset::FullBody).len(), 6);
    assert_eq!(MaskPreset::from_name("upper"), Some(MaskPreset::UpperBody));
}

#[test]
fn one_dimensional_blends_are_piecewise_linear() {
    let at = [0.0, 4.0, 16.0];
    assert_eq!(weights_1d(&at, -1.0), vec![1.0, 0.0, 0.0]);

    assert_eq!(weights_1d(&at, 2.0), vec![0.5, 0.5, 0.0]);
    assert_eq!(weights_1d(&at, 10.0), vec![0.0, 0.5, 0.5]);
    assert_eq!(weights_1d(&at, 20.0), vec![0.0, 0.0, 1.0]);
    assert_eq!(weights_1d(&[16.0, 0.0], 4.0), vec![0.25, 0.75]);
    assert_eq!(weights_1d(&[1.0, 1.0], 1.0), vec![0.5, 0.5]);
}

#[test]
fn two_dimensional_blends_are_exact_at_samples_and_sum_to_one() {
    let samples = [
        Vec2::ZERO,
        Vec2::new(0.0, 1.0),
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, -1.0),
        Vec2::new(-1.0, 0.0),
        Vec2::new(0.0, 2.0),
    ];
    for mode in [Blend2DMode::Cartesian, Blend2DMode::Directional] {
        for (index, sample) in samples.iter().enumerate() {
            let weights = weights_2d(&samples, *sample, mode);
            assert!(
                (weights[index] - 1.0).abs() < 1e-4,
                "{mode:?} at sample {index}: {weights:?}"
            );
        }
        for point in [
            Vec2::new(0.3, 0.4),
            Vec2::new(-0.8, 1.7),
            Vec2::new(5.0, 5.0),
        ] {
            let weights = weights_2d(&samples, point, mode);
            let total: f32 = weights.iter().sum();
            assert!(
                (total - 1.0).abs() < 1e-4,
                "{mode:?} at {point}: {weights:?}"
            );
            assert!(weights.iter().all(|weight| *weight >= 0.0));
        }
    }
    let weights = weights_2d(
        &samples,
        Vec2::splat(std::f32::consts::FRAC_1_SQRT_2),
        Blend2DMode::Directional,
    );
    assert!(weights[1] > 0.3 && weights[2] > 0.3, "{weights:?}");
    assert!(weights[0] < 0.2, "{weights:?}");
}

#[test]
fn rig_retargeted_onto_itself_is_unchanged() {
    let (_, layout) = stock_rig();
    let source = SourceSkeleton::capture("R6", &layout);
    let profile = build_profile(source, &layout);

    assert_eq!(profile.entries.len(), 22);
    assert!(profile.facing().abs_diff_eq(Quat::IDENTITY, 1e-4));
    assert!((profile.scale - 1.0).abs() < 1e-4);
    let binding = RetargetBinding::new(&profile, &layout);
    let mut source_pose = Pose::rest(layout.len());
    for (index, local) in source_pose.local.iter_mut().enumerate() {
        *local = Transform::new(
            Vec3::new(0.0, 0.1 * index as f32, 0.0),
            Quat::from_euler(glam::EulerRot::XYZ, 0.3, -0.2 * index as f32, 0.1),
        );
    }
    source_pose.cover = vec![1.0; layout.len()];
    let mut out = Pose::default();
    binding.apply(&source_pose, &mut out);
    for index in 0..layout.len() {
        assert!(
            out.local[index]
                .rotation
                .abs_diff_eq(source_pose.local[index].rotation, 1e-4)
                || out.local[index]
                    .rotation
                    .abs_diff_eq(-source_pose.local[index].rotation, 1e-4),
            "joint {index}: {:?} vs {:?}",
            out.local[index].rotation,
            source_pose.local[index].rotation
        );
        assert!(
            out.local[index]
                .translation
                .abs_diff_eq(source_pose.local[index].translation, 1e-4)
        );
    }
}

#[test]
fn retargeting_carries_motion_across_turned_joint_frames() {
    let source_layout = chain_layout(&[
        ("Torso", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("Right Arm", Some(0), Vec3::X, Quat::IDENTITY),
    ]);
    let turn = Quat::from_rotation_y(FRAC_PI_2);
    let target = chain_layout(&[
        ("UpperTorso", None, Vec3::Y * 3.0, turn),
        ("RightUpperArm", Some(0), Vec3::X, turn),
    ]);
    let source = SourceSkeleton::capture("Source", &source_layout);
    let mut profile = build_profile(source, &target);
    profile.facing = Quat::IDENTITY.to_array();
    assert!(
        profile
            .entries
            .iter()
            .any(|entry| entry.source == "Right Arm" && entry.target == "RightUpperArm")
    );
    let binding = RetargetBinding::new(&profile, &target);
    let mut pose = Pose::rest(2);
    pose.local[1] = Transform::new(Vec3::ZERO, Quat::from_rotation_z(FRAC_PI_2));
    pose.cover[1] = 1.0;
    let mut out = Pose::default();
    binding.apply(&pose, &mut out);
    // Where the arm's tip ends up must match: raised straight up.
    let source_world = source_layout.world(&pose.local, Transform::IDENTITY);
    let target_world = target.world(&out.local, Transform::IDENTITY);
    let source_up = source_world[1].rotation * Vec3::X;
    let target_up = target_world[1].rotation * Vec3::X;
    assert!(
        source_up.abs_diff_eq(target_up, 1e-4),
        "{source_up} vs {target_up}"
    );
}

#[test]
fn retargeting_carries_scale_onto_turned_axes() {
    let source_layout = chain_layout(&[
        ("Torso", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("Right Arm", Some(0), Vec3::X, Quat::IDENTITY),
    ]);
    let turn = Quat::from_rotation_y(FRAC_PI_2);
    let mut target = chain_layout(&[
        ("UpperTorso", None, Vec3::Y * 3.0, turn),
        ("RightUpperArm", Some(0), Vec3::X, turn),
    ]);
    target.joints[1].c1 = Transform::IDENTITY;
    let mut profile = build_profile(SourceSkeleton::capture("Source", &source_layout), &target);
    profile.facing = Quat::IDENTITY.to_array();
    let binding = RetargetBinding::new(&profile, &target);
    let mut pose = Pose::rest(2);
    pose.local[1] = Transform::new(Vec3::ZERO, Quat::from_rotation_z(FRAC_PI_2));
    pose.scale[1] = Vec3::new(2.0, 1.0, 1.0);
    pose.cover[1] = 1.0;
    let mut out = Pose::default();
    binding.apply(&pose, &mut out);

    let source_world = source_layout.world(&pose.local, Transform::IDENTITY);
    let target_world = target.world(&out.local, Transform::IDENTITY);
    let along = (target_world[1].rotation.inverse() * (source_world[1].rotation * Vec3::X)).abs();
    let expected = Vec3::ONE + along;
    assert!(
        !target_world[1]
            .rotation
            .abs_diff_eq(source_world[1].rotation, 1e-3),
        "the target's part is turned from the source's"
    );
    assert!(
        out.scale[1].abs_diff_eq(expected, 1e-4),
        "{} vs {expected}",
        out.scale[1]
    );
    assert_eq!(out.scale[0], Vec3::ONE, "the unscaled torso");
}

#[test]
fn rest_pose_alignment_handles_different_bind_poses() {
    let source_layout = chain_layout(&[
        ("Torso", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("Right Arm", Some(0), Vec3::X, Quat::IDENTITY),
        ("Right Hand", Some(1), Vec3::X, Quat::IDENTITY),
    ]);
    let down = Quat::from_rotation_z(-PI / 4.0);
    let target = chain_layout(&[
        ("Torso", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("Right Arm", Some(0), Vec3::X, Quat::IDENTITY),
        ("Right Hand", Some(1), down * Vec3::X, Quat::IDENTITY),
    ]);
    let profile = build_profile(SourceSkeleton::capture("T", &source_layout), &target);
    let binding = RetargetBinding::new(&profile, &target);
    let mut out = Pose::default();
    let mut rest = Pose::rest(3);
    rest.cover = vec![1.0; 3];
    binding.apply(&rest, &mut out);
    let world = target.world(&out.local, Transform::IDENTITY);
    let elbow = target.pivot(&world, 1, Transform::IDENTITY);
    let wrist = target.pivot(&world, 2, Transform::IDENTITY);
    let direction = (wrist - elbow).normalize();
    assert!(
        direction.abs_diff_eq(Vec3::X, 1e-3),
        "the arm lies along +X: {direction}"
    );
}

#[test]
fn auto_mapping_pairs_r6_with_r15_style_rig() {
    let r6_layout = r6_layout();
    let target = chain_layout(&[
        ("LowerTorso", None, Vec3::Y * 3.0, Quat::IDENTITY),
        ("UpperTorso", Some(0), Vec3::Y * 0.5, Quat::IDENTITY),
        ("Head", Some(1), Vec3::Y, Quat::IDENTITY),
        (
            "RightUpperArm",
            Some(1),
            Vec3::new(1.0, 0.5, 0.0),
            Quat::IDENTITY,
        ),
        ("RightLowerArm", Some(3), Vec3::Y * -0.8, Quat::IDENTITY),
        (
            "LeftUpperArm",
            Some(1),
            Vec3::new(-1.0, 0.5, 0.0),
            Quat::IDENTITY,
        ),
        (
            "RightUpperLeg",
            Some(0),
            Vec3::new(0.5, -0.2, 0.0),
            Quat::IDENTITY,
        ),
        (
            "LeftUpperLeg",
            Some(0),
            Vec3::new(-0.5, -0.2, 0.0),
            Quat::IDENTITY,
        ),
    ]);
    let entries = auto_map(&SourceSkeleton::capture("R6", &r6_layout), &target);
    let pair = |target_name: &str| {
        entries
            .iter()
            .find(|entry| entry.target == target_name)
            .map(|entry| entry.source.as_str())
    };
    assert_eq!(pair("LowerTorso"), Some("Torso"));
    assert_eq!(pair("Head"), Some("Head"));
    assert_eq!(pair("RightUpperArm"), Some("Right Arm"));
    assert_eq!(pair("LeftUpperLeg"), Some("Left Leg"));
    assert_eq!(pair("RightLowerArm"), None, "R6 has no forearm");
}

#[test]
fn facing_is_detected_from_body() {
    let r6_layout = r6_layout();
    let source = SourceSkeleton::capture("R6", &r6_layout);
    let turned = Quat::from_rotation_y(PI);
    let mut joints = r6_layout.joints.clone();
    for joint in &mut joints {
        if joint.up.is_none() {
            joint.c0 = Transform::new(turned * joint.c0.translation, turned * joint.c0.rotation);
        }
    }
    let mut layout = RigLayout::from_joints(joints);
    layout.root = r6_layout.root;
    let facing = retarget::detect_facing(&source, &layout).expect("both read as bodies");
    assert!(
        facing.abs_diff_eq(turned, 1e-3) || facing.abs_diff_eq(-turned, 1e-3),
        "{facing:?}"
    );
}

fn clips() -> ClipSet {
    let mut set = ClipSet::default();
    set.insert("Idle", hold("Idle", 0.0));
    set.insert("Walk", hold("Walk", 1.0));
    set.insert("Run", hold("Run", 2.0));
    set.insert("Swing", arm_clip("Swing", 1.0, false));
    set
}

#[test]
fn float_condition_moves_between_states_with_cross_fade() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Walk", Motion::clip("Walk")),
        ],
        vec![
            TransitionDef::new(Some("Idle"), "Walk")
                .when("Speed", ConditionOp::Greater, 0.5)
                .over(0.25),
            TransitionDef::new(Some("Walk"), "Idle")
                .when("Speed", ConditionOp::Less, 0.5)
                .over(0.25),
        ],
    );
    def.add_parameter("Speed", ParameterKind::Float).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    let pose = step(&mut runtime, &clips, &layout, 0.1);
    assert_eq!(runtime.state(0), Some("Idle"));
    assert!(arm_angle(&layout, &pose).abs() < 1e-3);
    runtime.set("Speed", 3.0).unwrap();
    let pose = step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Walk"));
    assert!(runtime.is_fading(0));
    let events = runtime.take_events();
    assert!(events.iter().any(|event| matches!(
        event,
        GraphEvent::StateChanged { to, from: Some(from), .. } if to == "Walk" && from == "Idle"
    )));
    let early = arm_angle(&layout, &pose);
    assert!(early < 0.2, "the fade has barely begun: {early}");
    let pose = step(&mut runtime, &clips, &layout, 0.12);
    let middle = arm_angle(&layout, &pose);
    assert!(middle > 0.2 && middle < 0.9, "half-way: {middle}");
    let pose = step(&mut runtime, &clips, &layout, 0.3);
    assert!(!runtime.is_fading(0));
    assert!((arm_angle(&layout, &pose) - 1.0).abs() < 1e-3);
}

#[test]
fn triggers_fire_once_and_exit_times_wait_for_clip() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Swing", Motion::clip("Swing")),
        ],
        vec![
            TransitionDef::new(Some("Idle"), "Swing")
                .when("Attack", ConditionOp::IsTrue, 0.0)
                .over(0.0),
            TransitionDef::new(Some("Swing"), "Idle")
                .after(1.0)
                .over(0.0),
        ],
    );
    def.add_parameter("Attack", ParameterKind::Trigger).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    runtime.fire("Attack").unwrap();
    step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Swing"));
    assert_eq!(
        runtime.get("Attack"),
        Some(0.0),
        "a trigger is used up by the transition that took it"
    );
    step(&mut runtime, &clips, &layout, 0.5);
    assert_eq!(runtime.state(0), Some("Swing"), "still swinging half-way");
    step(&mut runtime, &clips, &layout, 0.6);
    assert_eq!(
        runtime.state(0),
        Some("Idle"),
        "back once the swing played out"
    );
}

#[test]
fn any_state_transitions_interrupt_from_frozen_pose() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Walk", Motion::clip("Walk")),
            StateDef::new("Run", Motion::clip("Run")),
        ],
        vec![
            TransitionDef::new(Some("Idle"), "Walk")
                .when("Go", ConditionOp::IsTrue, 0.0)
                .over(1.0),
            TransitionDef::new(None, "Run")
                .when("Panic", ConditionOp::IsTrue, 0.0)
                .over(1.0),
        ],
    );
    def.add_parameter("Go", ParameterKind::Bool).unwrap();
    def.add_parameter("Panic", ParameterKind::Bool).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    step(&mut runtime, &clips, &layout, 0.1);
    runtime.set("Go", 1.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.5);
    assert_eq!(runtime.state(0), Some("Walk"));
    runtime.set("Panic", 1.0).unwrap();
    let pose = step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Run"));
    let debug = runtime.debug();
    assert!(
        debug.layers[0].frozen,
        "cutting a fade short freezes its pose"
    );
    let angle = arm_angle(&layout, &pose);
    assert!(
        angle > 0.2 && angle < 0.8,
        "starts from where the fade was: {angle}"
    );
    step(&mut runtime, &clips, &layout, 0.5);
    assert!(
        runtime
            .take_events()
            .iter()
            .filter(|event| matches!(event, GraphEvent::StateChanged { to, .. } if to == "Run"))
            .count()
            == 1
    );
}

#[test]
fn blend_trees_mix_motions_by_parameters() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let mut def = graph(
        vec![StateDef::new(
            "Move",
            Motion::Blend1D {
                param: "Speed".to_owned(),
                points: vec![
                    Point1D {
                        at: 0.0,
                        motion: Motion::clip("Idle"),
                        speed: 1.0,
                    },
                    Point1D {
                        at: 4.0,
                        motion: Motion::clip("Walk"),
                        speed: 1.0,
                    },
                    Point1D {
                        at: 8.0,
                        motion: Motion::clip("Run"),
                        speed: 1.0,
                    },
                ],
            },
        )],
        vec![],
    );
    def.add_parameter("Speed", ParameterKind::Float).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    runtime.set("Speed", 6.0).unwrap();
    let pose = step(&mut runtime, &clips, &layout, 0.1);
    assert!(
        (arm_angle(&layout, &pose) - 1.5).abs() < 0.02,
        "{}",
        arm_angle(&layout, &pose)
    );
    let debug = runtime.debug();
    let leaves = &debug.layers[0].current.as_ref().unwrap().leaves;
    assert_eq!(leaves.len(), 2);

    let mut def = graph(
        vec![StateDef::new(
            "Strafe",
            Motion::Blend2D {
                x: "X".to_owned(),
                y: "Y".to_owned(),
                mode: Blend2DMode::Cartesian,
                points: vec![
                    Point2D {
                        at: [0.0, 0.0],
                        motion: Motion::clip("Idle"),
                        speed: 1.0,
                    },
                    Point2D {
                        at: [0.0, 1.0],
                        motion: Motion::clip("Walk"),
                        speed: 1.0,
                    },
                    Point2D {
                        at: [0.0, 2.0],
                        motion: Motion::clip("Run"),
                        speed: 1.0,
                    },
                ],
            },
        )],
        vec![],
    );
    def.add_parameter("X", ParameterKind::Float).unwrap();
    def.add_parameter("Y", ParameterKind::Float).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    runtime.set("Y", 2.0).unwrap();
    let pose = step(&mut runtime, &clips, &layout, 0.1);
    assert!((arm_angle(&layout, &pose) - 2.0).abs() < 0.02);
}

#[test]
fn layers_with_masks_and_additive_blending() {
    let (_, layout) = stock_rig();
    let mut clips = clips();
    clips.insert(
        "Legs",
        clip(
            "Legs",
            true,
            vec![(
                "Torso",
                "Right Leg",
                vec![
                    key(0.0, Quat::from_rotation_x(0.7), Vec3::ZERO),
                    key(1.0, Quat::from_rotation_x(0.7), Vec3::ZERO),
                ],
            )],
        ),
    );
    clips.insert(
        "Nod",
        clip(
            "Nod",
            true,
            vec![(
                "Torso",
                "Right Arm",
                vec![
                    key(0.0, Quat::IDENTITY, Vec3::ZERO),
                    key(1.0, Quat::from_rotation_x(0.25), Vec3::ZERO),
                ],
            )],
        ),
    );
    let mut def = graph(vec![StateDef::new("Walk", Motion::clip("Walk"))], vec![]);
    def.add_mask(MaskPreset::UpperBody.build(&layout)).unwrap();
    let upper = def.add_layer("Upper").unwrap();
    def.add_state(&upper, StateDef::new("Run", Motion::clip("Run")))
        .unwrap();
    def.layer_mut(&upper).unwrap().mask = Some("Upper Body".to_owned());
    def.layer_mut(&upper).unwrap().weight = 0.5;
    let additive = def.add_layer("Breath").unwrap();
    def.add_state(&additive, StateDef::new("Nod", Motion::clip("Nod")))
        .unwrap();
    def.layer_mut(&additive).unwrap().blend = LayerBlend::Additive;
    let base = def.add_layer("Legs").unwrap();
    def.add_state(&base, StateDef::new("Legs", Motion::clip("Legs")))
        .unwrap();
    def.add_mask(MaskDef::new("Head only").with("Head", 1.0, true))
        .unwrap();
    def.layer_mut(&base).unwrap().mask = Some("Head only".to_owned());
    let mut runtime = GraphRuntime::new(Arc::new(def));
    let mut pose = Pose::default();
    runtime.advance(0.0, &clips);
    runtime.evaluate(&clips, &layout, None, &mut pose);
    assert!(
        (arm_angle(&layout, &pose) - 1.5).abs() < 1e-3,
        "{}",
        arm_angle(&layout, &pose)
    );
    runtime.advance(0.5, &clips);
    runtime.evaluate(&clips, &layout, None, &mut pose);
    assert!(
        (arm_angle(&layout, &pose) - 1.625).abs() < 0.01,
        "nod adds 0.125: {}",
        arm_angle(&layout, &pose)
    );
    let leg = layout.index_of("Right Leg").unwrap();
    assert!(pose.local[leg].rotation.abs_diff_eq(Quat::IDENTITY, 1e-5));
    runtime.set_layer_weight(1, 0.0, 0.0);
    runtime.advance(0.0, &clips);
    runtime.evaluate(&clips, &layout, None, &mut pose);
    assert!(
        (arm_angle(&layout, &pose) - 1.125).abs() < 0.01,
        "{}",
        arm_angle(&layout, &pose)
    );
}

#[test]
fn sync_groups_keep_phase_across_transition() {
    let (_, layout) = stock_rig();
    let mut clips = ClipSet::default();
    clips.insert("Walk", arm_clip("Walk", 1.0, true));
    let mut long = arm_clip("Run", 1.0, true);
    for track in &mut long.tracks {
        track.keys[1].time = 2.0;
    }
    long.markers.last_mut().unwrap().time = 2.0;
    clips.insert("Run", long);
    let mut walk = StateDef::new("Walk", Motion::clip("Walk"));
    walk.sync = Some("Feet".to_owned());
    let mut run = StateDef::new("Run", Motion::clip("Run"));
    run.sync = Some("Feet".to_owned());
    let mut def = graph(
        vec![walk, run],
        vec![
            TransitionDef::new(Some("Walk"), "Run")
                .when("Fast", ConditionOp::IsTrue, 0.0)
                .over(0.5),
        ],
    );
    def.add_parameter("Fast", ParameterKind::Bool).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    step(&mut runtime, &clips, &layout, 0.3);
    let walked = runtime.progress(0).unwrap().rem_euclid(1.0);
    runtime.set("Fast", 1.0).unwrap();
    step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Run"));
    let ran = runtime.progress(0).unwrap().rem_euclid(1.0);
    assert!(
        (ran - walked).abs() < 0.05,
        "Run starts where Walk was: {walked} vs {ran}"
    );
}

#[test]
fn playback_emits_markers_at_clip_offsets() {
    let (_, layout) = stock_rig();
    let mut clips = ClipSet::default();
    let mut walk = arm_clip("Walk", 1.0, true);
    walk.events = vec![
        ClipEvent {
            name: "Footstep".into(),
            value: "Left".into(),
            time: 0.25,
        },
        ClipEvent {
            name: "Footstep".into(),
            value: "Right".into(),
            time: 0.75,
        },
    ];
    clips.insert("Walk", walk);
    let def = graph(vec![StateDef::new("Walk", Motion::clip("Walk"))], vec![]);
    let mut runtime = GraphRuntime::new(Arc::new(def));
    step(&mut runtime, &clips, &layout, 2.0);
    let steps: Vec<String> = runtime
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            GraphEvent::Marker { name, value, .. } if name == "Footstep" => Some(value),
            _ => None,
        })
        .collect();
    assert_eq!(steps, vec!["Left", "Right", "Left", "Right"]);
}

#[test]
fn travel_follows_transitions_and_play_skips_them() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Walk", Motion::clip("Walk")),
            StateDef::new("Run", Motion::clip("Run")),
        ],
        vec![
            TransitionDef::new(Some("Idle"), "Walk")
                .when("Never", ConditionOp::IsTrue, 0.0)
                .over(0.1),
            TransitionDef::new(Some("Walk"), "Run")
                .when("Never", ConditionOp::IsTrue, 0.0)
                .over(0.1),
        ],
    );
    let mut def = def;
    def.add_parameter("Never", ParameterKind::Bool).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def));
    runtime.travel(0, "Run").unwrap();
    step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Walk"), "travel goes through Walk");
    step(&mut runtime, &clips, &layout, 1.0 / 60.0);
    assert_eq!(runtime.state(0), Some("Run"));
    runtime.play(0, "Idle", 0.0).unwrap();
    assert_eq!(runtime.state(0), Some("Idle"));
    assert!(runtime.play(0, "Nowhere", 0.0).is_err());
}

#[test]
fn root_motion_extraction_removes_pose_translation() {
    let (_, layout) = stock_rig();
    let torso = layout.index_of("Torso").unwrap();
    let frame = layout.joints[torso].c0.rotation;
    let joint_space = |rig: Vec3| frame.inverse() * rig;
    let mut clips = ClipSet::default();
    clips.insert(
        "Stride",
        clip(
            "Stride",
            true,
            vec![(
                "RootPart",
                "Torso",
                vec![
                    key(0.0, Quat::IDENTITY, joint_space(Vec3::new(0.0, 0.2, 0.0))),
                    key(1.0, Quat::IDENTITY, joint_space(Vec3::new(0.0, 0.2, -4.0))),
                ],
            )],
        ),
    );
    let mut def = graph(
        vec![StateDef::new("Stride", Motion::clip("Stride"))],
        vec![],
    );
    def.root_motion = RootMotion::Extract;
    let mut runtime = GraphRuntime::new(Arc::new(def));
    let mut pose = Pose::default();
    let mut travelled = Vec3::ZERO;
    for _ in 0..30 {
        runtime.advance(1.0 / 60.0, &clips);
        runtime.evaluate(&clips, &layout, None, &mut pose);
        travelled += runtime.root_motion().translation;
    }
    assert!(
        (travelled.z + 2.0).abs() < 0.05,
        "half a second of a 4 m stride: {travelled}"
    );
    let rest = frame * pose.local[torso].translation;
    assert!(rest.z.abs() < 1e-4, "the pose stays in place: {rest}");
    assert!((rest.y - 0.2).abs() < 1e-4, "but keeps its bob: {rest}");
}

#[test]
fn edited_graph_keeps_parameters_and_state() {
    let (_, layout) = stock_rig();
    let clips = clips();
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Walk", Motion::clip("Walk")),
        ],
        vec![TransitionDef::new(Some("Idle"), "Walk").when("Speed", ConditionOp::Greater, 1.0)],
    );
    def.add_parameter("Speed", ParameterKind::Float).unwrap();
    let mut runtime = GraphRuntime::new(Arc::new(def.clone()));
    runtime.set("Speed", 2.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.5);
    assert_eq!(runtime.state(0), Some("Walk"));
    def.add_state("Base", StateDef::new("Run", Motion::clip("Run")))
        .unwrap();
    runtime.set_def(Arc::new(def));
    assert_eq!(runtime.state(0), Some("Walk"));
    assert_eq!(runtime.get("Speed"), Some(2.0));
}

#[test]
fn parameters_preserve_value_types() {
    let mut def = GraphDef::default();
    def.add_parameter("Count", ParameterKind::Int).unwrap();
    def.add_parameter("On", ParameterKind::Bool).unwrap();
    let limited = def.add_parameter("Lean", ParameterKind::Float).unwrap();
    def.parameters
        .iter_mut()
        .find(|param| param.name == limited)
        .unwrap()
        .min = Some(-1.0);
    def.parameters
        .iter_mut()
        .find(|param| param.name == limited)
        .unwrap()
        .max = Some(1.0);
    let mut runtime = GraphRuntime::new(Arc::new(def));
    runtime.set("Count", 2.6).unwrap();
    runtime.set("On", 5.0).unwrap();
    runtime.set("Lean", -3.0).unwrap();
    assert_eq!(runtime.get("Count"), Some(3.0));
    assert_eq!(runtime.get("On"), Some(1.0));
    assert_eq!(runtime.get("Lean"), Some(-1.0));
    assert!(runtime.set("Missing", 1.0).is_err());
}

#[test]
fn graph_edits_update_references() {
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Walk", Motion::clip("Walk")),
        ],
        vec![TransitionDef::new(Some("Idle"), "Walk").when("Speed", ConditionOp::Greater, 1.0)],
    );
    def.add_parameter("Speed", ParameterKind::Float).unwrap();
    def.layers[0].machine.states[1].speed_param = Some("Speed".to_owned());
    def.rename_parameter("Speed", "Pace").unwrap();
    assert_eq!(
        def.layers[0].machine.transitions[0].conditions[0].param,
        "Pace"
    );
    assert_eq!(
        def.layers[0].machine.states[1].speed_param.as_deref(),
        Some("Pace")
    );
    def.rename_state("Base", "Walk", "Stroll").unwrap();
    assert_eq!(def.layers[0].machine.transitions[0].to, "Stroll");
    assert!(def.rename_state("Base", "Idle", "Stroll").is_err());
    def.remove_state("Base", "Stroll").unwrap();
    assert!(def.layers[0].machine.transitions.is_empty());
    assert_eq!(
        def.add_parameter("Pace", ParameterKind::Float).unwrap(),
        "Pace 2"
    );
    def.remove_parameter("Pace").unwrap();
    assert!(def.parameter("Pace").is_none());
    assert!(def.remove_layer("Base").is_err(), "a graph keeps one layer");
    let text = def.to_json();
    assert_eq!(GraphDef::from_json(&text).unwrap(), def);
}

#[test]
fn validation_reports_broken_graphs() {
    let mut def = graph(
        vec![
            StateDef::new("Idle", Motion::clip("Idle")),
            StateDef::new("Lost", Motion::clip("Missing")),
            StateDef::new(
                "Blend",
                Motion::Blend1D {
                    param: "Nope".to_owned(),
                    points: vec![],
                },
            ),
        ],
        vec![
            TransitionDef::new(Some("Idle"), "Blend").when("Ghost", ConditionOp::IsTrue, 0.0),
            TransitionDef::new(Some("Blend"), "Idle"),
        ],
    );
    def.add_parameter("Flag", ParameterKind::Bool).unwrap();
    let issues = def.validate(&|name: &str| name == "Idle");
    let text: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
    assert!(
        text.iter()
            .any(|message| message.contains("no clip called Missing")),
        "{text:?}"
    );
    assert!(
        text.iter().any(|message| message.contains("Nope")),
        "{text:?}"
    );
    assert!(
        text.iter().any(|message| message.contains("no motions")),
        "{text:?}"
    );
    assert!(
        text.iter().any(|message| message.contains("Ghost")),
        "{text:?}"
    );
    assert!(
        text.iter().any(|message| message.contains("fires at once")),
        "{text:?}"
    );
    assert!(
        text.iter()
            .any(|message| message.contains("nothing leads here")),
        "{text:?}"
    );
}

#[test]
fn two_bone_ik_reaches_and_bends_toward_pole() {
    let points = [
        Vec3::ZERO,
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::new(0.0, -2.0, 0.0),
    ];
    let target = Vec3::new(0.0, -1.2, 0.5);
    let solved = two_bone(&points, target, Some(Vec3::new(0.0, -1.0, -3.0)));
    assert!(solved[2].abs_diff_eq(target, 1e-4));
    assert!((solved[1] - solved[0]).length() - 1.0 < 1e-4);
    assert!(((solved[2] - solved[1]).length() - 1.0).abs() < 1e-4);

    assert!(
        solved[1].z < 0.0,
        "the knee bends toward the pole: {}",
        solved[1]
    );
    let reached = fabrik(
        &[Vec3::ZERO, Vec3::X, Vec3::X * 2.0, Vec3::X * 3.0],
        Vec3::new(1.0, 1.5, 0.0),
        None,
    );
    assert!(reached[3].distance(Vec3::new(1.0, 1.5, 0.0)) < 1e-2);
}

#[test]
fn ik_controls_move_limb_to_target() {
    let layout = chain_layout(&[
        ("Upper", None, Vec3::ZERO, Quat::IDENTITY),
        ("Lower", Some(0), Vec3::NEG_Y, Quat::IDENTITY),
        ("Hand", Some(1), Vec3::NEG_Y, Quat::IDENTITY),
    ]);
    let target = Vec3::new(0.8, -1.2, 0.0);
    let spec = ControlSpec::Ik {
        chain: vec![0, 1],
        end_offset: Vec3::NEG_Y,
        target,
        rotation: None,
        pole: None,
        solver: IkSolver::Auto,
    };
    let mut pose = Pose::rest(3);
    let mut state = ControlState::default();
    apply_control(
        &layout,
        Transform::IDENTITY,
        &mut pose,
        &spec,
        1.0,
        0.0,
        1.0 / 60.0,
        &mut state,
        &mut NoGround,
    );
    let world = layout.world(&pose.local, Transform::IDENTITY);
    let wrist = layout.pivot(&world, 2, Transform::IDENTITY);
    assert!(wrist.distance(target) < 1e-3, "{wrist}");
    let mut half = Pose::rest(3);
    apply_control(
        &layout,
        Transform::IDENTITY,
        &mut half,
        &spec,
        0.5,
        0.0,
        1.0 / 60.0,
        &mut ControlState::default(),
        &mut NoGround,
    );
    let angle = half.local[0].rotation.angle_between(Quat::IDENTITY);
    let full = pose.local[0].rotation.angle_between(Quat::IDENTITY);
    assert!((angle - full * 0.5).abs() < 0.05, "{angle} vs {full}");
}

#[test]
fn look_at_turns_head_within_limits() {
    let layout = chain_layout(&[
        ("Torso", None, Vec3::ZERO, Quat::IDENTITY),
        ("Head", Some(0), Vec3::Y, Quat::IDENTITY),
    ]);
    let mut pose = Pose::rest(2);
    let spec = ControlSpec::LookAt {
        chain: vec![1],
        axis: Vec3::NEG_Z,
        target: Vec3::new(-5.0, 1.0, -5.0),
        max_yaw: 80f32.to_radians(),
        max_pitch: 45f32.to_radians(),
    };
    apply_control(
        &layout,
        Transform::IDENTITY,
        &mut pose,
        &spec,
        1.0,
        0.0,
        0.1,
        &mut ControlState::default(),
        &mut NoGround,
    );
    let world = layout.world(&pose.local, Transform::IDENTITY);
    let facing = world[1].rotation * Vec3::NEG_Z;
    assert!(
        facing.abs_diff_eq(Vec3::new(-1.0, 0.0, -1.0).normalize(), 1e-3),
        "{facing}"
    );
    let mut pose = Pose::rest(2);
    let spec = ControlSpec::LookAt {
        chain: vec![1],
        axis: Vec3::NEG_Z,
        target: Vec3::new(1.0, 1.0, 5.0),
        max_yaw: 60f32.to_radians(),
        max_pitch: 45f32.to_radians(),
    };
    apply_control(
        &layout,
        Transform::IDENTITY,
        &mut pose,
        &spec,
        1.0,
        0.0,
        0.1,
        &mut ControlState::default(),
        &mut NoGround,
    );
    let world = layout.world(&pose.local, Transform::IDENTITY);
    let facing = world[1].rotation * Vec3::NEG_Z;
    let yaw = (-facing.x).atan2(-facing.z).to_degrees().abs();
    assert!((yaw - 60.0).abs() < 0.5, "{yaw}");
}

#[test]
fn foot_ik_lowers_pelvis_to_reach_floor() {
    let layout = chain_layout(&[
        ("Hips", None, Vec3::Y * 2.0, Quat::IDENTITY),
        (
            "LeftUpperLeg",
            Some(0),
            Vec3::new(-0.5, 0.0, 0.0),
            Quat::IDENTITY,
        ),
        ("LeftLowerLeg", Some(1), Vec3::NEG_Y, Quat::IDENTITY),
        ("LeftFoot", Some(2), Vec3::NEG_Y * 0.9, Quat::IDENTITY),
    ]);
    let spec = ControlSpec::Feet {
        feet: vec![FootSpec {
            chain: vec![1, 2],
            foot: Some(3),
            sole: Vec3::ZERO,
        }],
        height: 1.0,
        align: true,
        pelvis: true,
    };
    let mut pose = Pose::rest(4);
    let mut state = ControlState::default();
    apply_control(
        &layout,
        Transform::IDENTITY,
        &mut pose,
        &spec,
        1.0,
        0.0,
        1.0 / 60.0,
        &mut state,
        &mut Floor(-0.4),
    );
    let world = layout.world(&pose.local, Transform::IDENTITY);
    let foot = world[3].translation;
    assert!((foot.y + 0.4).abs() < 0.02, "{foot}");
    assert!(
        pose.local[0].translation.y < -0.4,
        "the hips come down: {}",
        pose.local[0].translation
    );
}

#[test]
fn springs_lag_and_settle() {
    let layout = chain_layout(&[
        ("Base", None, Vec3::ZERO, Quat::IDENTITY),
        ("Tail", Some(0), Vec3::Y, Quat::IDENTITY),
        ("Tip", Some(1), Vec3::Y, Quat::IDENTITY),
    ]);
    let spec = ControlSpec::Spring {
        chain: vec![1],
        stiffness: 80.0,
        damping: 12.0,
        gravity: Vec3::ZERO,
    };
    let mut state = ControlState::default();
    let mut root = Transform::IDENTITY;
    let mut pose = Pose::rest(3);
    apply_control(
        &layout,
        root,
        &mut pose,
        &spec,
        1.0,
        0.0,
        1.0 / 60.0,
        &mut state,
        &mut NoGround,
    );
    root.translation = Vec3::X * 0.5;
    let mut pose = Pose::rest(3);
    apply_control(
        &layout,
        root,
        &mut pose,
        &spec,
        1.0,
        0.0,
        1.0 / 60.0,
        &mut state,
        &mut NoGround,
    );
    assert!(
        pose.local[1].rotation.angle_between(Quat::IDENTITY) > 0.05,
        "the tail lags behind a jump"
    );
    for _ in 0..240 {
        pose = Pose::rest(3);
        apply_control(
            &layout,
            root,
            &mut pose,
            &spec,
            1.0,
            0.0,
            1.0 / 60.0,
            &mut state,
            &mut NoGround,
        );
    }
    assert!(
        pose.local[1].rotation.angle_between(Quat::IDENTITY) < 0.01,
        "and settles"
    );
}

fn character_scene(key: &str) -> Arc<crate::scene::SceneTemplate> {
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../engine/packages/asterune/character");
    crate::layout::read_package_scene(&package, "@asterune/character", key)
        .expect("the package scene reads")
}

fn character_graph() -> (Arc<GraphDef>, ClipSet) {
    let template = character_scene("Animations");
    let def = match &template.arena.get(template.root).expect("a root").component {
        crate::instance::InstanceComponent::AnimationGraph(graph) => Arc::clone(&graph.graph),
        _ => panic!("the scene is the character's graph"),
    };
    let mut clips = ClipSet::default();
    for id in template.arena.descendants(template.root) {
        let Some(node) = template.arena.get(id) else {
            continue;
        };
        if node.class == crate::instance::ClassId::KeyframeSequence {
            clips.insert(
                node.name.clone(),
                Clip::from_arena(&template.arena, id).expect("a clip"),
            );
        }
    }
    (def, clips)
}

fn markers(runtime: &mut GraphRuntime) -> Vec<String> {
    runtime
        .take_events()
        .into_iter()
        .filter_map(|event| match event {
            GraphEvent::Marker { name, .. } => Some(name),
            _ => None,
        })
        .collect()
}

#[test]
fn mannequin_blends_gaits_by_speed() {
    let (def, clips) = character_graph();
    let body = character_scene("Body");
    let layout = RigLayout::from_arena(&body.arena, body.root);
    let mut runtime = GraphRuntime::new(def);
    for (speed, expected_run) in [(1.0, 0.0), (2.45, 0.5), (4.5, 1.0)] {
        runtime.set("Speed", speed).unwrap();
        step(&mut runtime, &clips, &layout, 0.3);
        let debug = runtime.debug();
        let current = debug.layers[0].current.as_ref().unwrap();
        let weight = |name: &str| {
            current
                .leaves
                .iter()
                .find(|(clip, _)| clip == name)
                .map_or(0.0, |(_, w)| *w)
        };
        assert!((weight("run") - expected_run).abs() < 0.001);
        assert!((weight("walk") - (1.0 - expected_run)).abs() < 0.001);
    }
}

#[test]
fn mannequin_walks_backwards_at_same_pace() {
    let (def, clips) = character_graph();
    let body = character_scene("Body");
    let layout = RigLayout::from_arena(&body.arena, body.root);
    let travelled = |backwards: f32| {
        let mut runtime = GraphRuntime::new(Arc::clone(&def));
        runtime.set("Speed", 2.0).unwrap();
        runtime.set("Backwards", backwards).unwrap();
        step(&mut runtime, &clips, &layout, 0.5);
        assert_eq!(runtime.state(0), Some("Walk"));
        let from = runtime.progress(0).unwrap();
        step(&mut runtime, &clips, &layout, 0.1);
        let cycles = runtime.progress(0).unwrap() - from;
        cycles - cycles.round()
    };
    let (ahead, back) = (travelled(0.0), travelled(1.0));
    assert!(ahead > 0.02, "{ahead}");
    assert!((ahead + back).abs() < 1.0e-3, "{ahead} {back}");
}

#[test]
fn mannequin_graph_drives_movement_and_actions() {
    let (def, clips) = character_graph();
    let issues = def.validate(&|name| clips.clip(name).is_some());
    assert!(issues.iter().all(|issue| !issue.error), "{issues:?}");
    let body = character_scene("Body");
    let layout = RigLayout::from_arena(&body.arena, body.root);
    let mut runtime = GraphRuntime::new(Arc::clone(&def));
    let pose = step(&mut runtime, &clips, &layout, 0.5);
    assert_eq!(runtime.state(0), Some("Idle"));
    assert!(
        pose.cover.iter().any(|cover| *cover > 0.99),
        "the idle poses the limbs"
    );

    runtime.set("Speed", 4.06).unwrap();
    runtime.take_events();
    step(&mut runtime, &clips, &layout, 2.0);
    assert_eq!(runtime.state(0), Some("Walk"));
    let feet = markers(&mut runtime);
    let count = |foot: &str| feet.iter().filter(|name| *name == foot).count();
    assert!((2..=4).contains(&count("LeftFoot")), "{feet:?}");
    assert!((2..=4).contains(&count("RightFoot")), "{feet:?}");
    runtime.set("Speed", 8.12).unwrap();
    runtime.take_events();
    step(&mut runtime, &clips, &layout, 2.0);
    assert!(
        count("LeftFoot") * 2 - 1
            <= markers(&mut runtime)
                .iter()
                .filter(|name| *name == "LeftFoot")
                .count(),
        "twice as fast, twice the steps"
    );

    runtime.fire("Jump").unwrap();
    runtime.set("Mode", 1.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.1);
    assert_eq!(runtime.state(0), Some("Jump"));
    step(&mut runtime, &clips, &layout, 0.6);
    assert_eq!(runtime.state(0), Some("Fall"));
    runtime.set("Speed", 0.0).unwrap();
    runtime.set("Mode", 0.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.1);
    assert_eq!(runtime.state(0), Some("Land"));
    step(&mut runtime, &clips, &layout, 0.3);
    assert_eq!(runtime.state(0), Some("Idle"));
    runtime.set("Mode", 2.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.3);
    assert_eq!(runtime.state(0), Some("Swim"));
    runtime.set("Mode", 3.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.2);
    assert_eq!(runtime.state(0), Some("Climb"));
    runtime.set("Mode", 5.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.6);
    assert_eq!(runtime.state(0), Some("Sit"));
    runtime.set("Mode", 0.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.2);
    assert_eq!(runtime.state(0), Some("Idle"));

    runtime.fire("Wave").unwrap();
    step(&mut runtime, &clips, &layout, 0.2);
    assert_eq!(runtime.state(1), Some("Wave"));
    step(&mut runtime, &clips, &layout, 1.6);
    assert_eq!(runtime.state(1), Some("None"), "a wave plays once");
    runtime.fire("Dance1").unwrap();
    step(&mut runtime, &clips, &layout, 3.0);
    assert_eq!(runtime.state(1), Some("Dance1"), "a dance loops");
    runtime.set("Speed", 2.0).unwrap();
    step(&mut runtime, &clips, &layout, 0.2);
    assert_eq!(runtime.state(1), Some("None"), "moving ends it");
    assert_eq!(runtime.state(0), Some("Walk"));
}

#[test]
fn graph_restore_resumes_playback_position() {
    let (def, clips) = character_graph();
    let body = character_scene("Body");
    let layout = RigLayout::from_arena(&body.arena, body.root);
    let mut runtime = GraphRuntime::new(Arc::clone(&def));
    runtime.set("DanceVariant", 2.0).unwrap();
    runtime.fire("Dance1").unwrap();
    step(&mut runtime, &clips, &layout, 0.2);
    step(&mut runtime, &clips, &layout, 12.0);
    let state = runtime.capture();
    let back = GraphRuntime::restored(Arc::clone(&def), &state);
    assert_eq!(back.capture(), state);
    assert_eq!(back.state(0), Some("Idle"));
    assert_eq!(back.state(1), Some("Dance1"));
    assert_eq!(back.get("DanceVariant"), Some(2.0));
    assert!(
        back.progress(1).unwrap() > 1.0,
        "a looping state's count is kept"
    );
}

fn graph_states(world: &World, target: InstanceId) -> Vec<Vec<Option<String>>> {
    world
        .animations
        .active_graphs()
        .filter(|(_, graph)| graph.target == AnimationTarget::Model(target))
        .map(|(_, graph)| {
            (0..graph.runtime.layer_count())
                .map(|layer| graph.runtime.state(layer).map(str::to_owned))
                .collect()
        })
        .collect()
}

#[test]
fn graph_tracks_animating_peer() {
    use crate::animation::replica::FOLLOW_FADE;
    use asterune_game_protocol::GraphSource;
    const KEY: &str = "@asterune/character:Animations";
    let peer = || {
        let mut world = World::new();
        world.set_scene_source(Arc::new(crate::scene::live::BundledScenes));
        let body = world.add_body("Npc", Vec3::ZERO, false).expect("a body");
        (world, body)
    };
    let (mut server, npc) = peer();
    let (mut client, copy) = peer();
    server.set_serving(true);
    client.set_networked(true);
    let to_client = |mut updates: Vec<asterune_game_protocol::GraphUpdate>| {
        for update in &mut updates {
            assert_eq!(update.target, npc);
            update.target = copy;
        }
        updates
    };

    let graph = server.instantiate_scene(KEY, None, None).unwrap();
    let id = server
        .load_graph(AnimationTarget::Model(npc), graph)
        .unwrap();
    server
        .animations
        .graph_mut(id)
        .unwrap()
        .runtime
        .set("Speed", 4.0)
        .unwrap();
    for _ in 0..10 {
        server.step_animations(1.0 / 30.0);
    }
    let first = server.graph_changes();
    assert_eq!(first.len(), 1);
    assert_eq!(
        first[0].source,
        Some(GraphSource::Scene(KEY.into())),
        "a package graph is named by its scene"
    );
    assert!(server.graph_changes().is_empty(), "nothing changed since");
    assert!(!client.animated_elsewhere(copy));
    client.apply_graph_updates(to_client(first));
    assert_eq!(
        graph_states(&client, copy)[0][0].as_deref(),
        Some("Walk"),
        "it starts where the server stands"
    );
    assert!(client.animated_elsewhere(copy));

    server
        .animations
        .graph_mut(id)
        .unwrap()
        .runtime
        .set("Speed", 0.0)
        .unwrap();
    for _ in 0..10 {
        server.step_animations(1.0 / 30.0);
    }
    let stop = server.graph_changes();
    assert_eq!(stop.len(), 1);
    assert!(stop[0].source.is_none());
    assert_eq!(stop[0].params.len(), 1, "{:?}", stop[0].params);
    assert_eq!(stop[0].layers.len(), 1, "{:?}", stop[0].layers);
    client.apply_graph_updates(to_client(stop));
    client.step_animations(FOLLOW_FADE + 0.05);
    assert_eq!(graph_states(&client, copy)[0][0].as_deref(), Some("Idle"));

    server
        .animations
        .graph_mut(id)
        .unwrap()
        .runtime
        .fire("Wave")
        .unwrap();
    server.step_animations(1.0 / 30.0);
    client.apply_graph_updates(to_client(server.graph_changes()));
    assert_eq!(graph_states(&client, copy)[0][1].as_deref(), Some("Wave"));

    server.destroy_graph(id);
    let end = server.graph_changes();
    assert!(end.len() == 1 && end[0].ended, "{end:?}");
    client.apply_graph_updates(to_client(end));
    assert!(graph_states(&client, copy).is_empty());
    assert!(!client.animated_elsewhere(copy));

    let (mut late, _) = peer();
    late.set_networked(true);
    let id = server
        .load_graph(AnimationTarget::Model(npc), graph)
        .unwrap();
    server.step_animations(1.0 / 30.0);
    let mut updates = server.graph_changes();
    let missing = copy + 1_000_000;
    updates[0].target = missing;
    late.apply_graph_updates(updates);
    assert!(graph_states(&late, missing).is_empty());
    server.destroy_graph(id);

    let (mut alone, body) = peer();
    let graph = alone.instantiate_scene(KEY, None, None).unwrap();
    alone
        .load_graph(AnimationTarget::Model(body), graph)
        .unwrap();
    alone.step_animations(1.0 / 30.0);
    assert!(alone.graph_changes().is_empty());
}

#[test]
fn head_tracks_graph_look_target() {
    let mut world = World::new();
    world.set_scene_source(Arc::new(crate::scene::live::BundledScenes));
    let body = world.add_body("Npc", Vec3::ZERO, false).expect("a body");
    let graph = world
        .instantiate_scene("@asterune/character:Animations", None, None)
        .unwrap();
    let id = world
        .load_graph(AnimationTarget::Model(body), graph)
        .unwrap();
    let head = world
        .instances()
        .find_first_child(body, "Head", true)
        .expect("a head");
    let facing = |world: &World| world.world_pose(head).unwrap().rotation * Vec3::NEG_Z;
    let settle = |world: &mut World| {
        for _ in 0..150 {
            world.step_animations(1.0 / 60.0);
        }
    };
    settle(&mut world);
    let ahead = facing(&world);
    let at = world.world_pose(head).unwrap().position;
    let set = |world: &mut World, name: &str, value: f32| {
        world
            .animations
            .graph_mut(id)
            .unwrap()
            .runtime
            .set(name, value)
            .unwrap();
    };
    let right = at + Vec3::new(5.0, 0.0, 0.0);
    for (name, value) in [("LookX", right.x), ("LookY", right.y), ("LookZ", right.z)] {
        set(&mut world, name, value);
    }
    settle(&mut world);
    assert!(facing(&world).angle_between(ahead).to_degrees() < 1.0);
    set(&mut world, "LookWeight", 1.0);
    settle(&mut world);
    let turned = facing(&world).angle_between(ahead).to_degrees();
    assert!(
        (turned - 60.0).abs() < 3.0,
        "the head turns to its limit: {turned}°"
    );
    assert!(
        facing(&world).x > 0.5,
        "toward the right: {:?}",
        facing(&world)
    );
}

#[test]
fn graph_ik_nodes_read_parameters() {
    use super::graph::{ParameterDef, ParameterKind};
    use super::graph_ik::{IkDef, PointParams};
    let mut def = graph(vec![StateDef::new("Idle", Motion::Empty)], vec![]);
    for name in ["LookX", "LookY", "LookZ"] {
        def.parameters
            .push(ParameterDef::new(name, ParameterKind::Float));
    }
    def.ik.push(IkDef::LookAt {
        name: "Look".into(),
        joints: vec!["Head".into()],
        target: PointParams {
            x: "LookX".into(),
            y: "LookY".into(),
            z: "LookZ".into(),
        },
        forward: [0.0, 0.0, -1.0],
        max_yaw: 60.0,
        max_pitch: 40.0,
        weight: Some("Gaze".into()),
        smooth: 0.0,
    });
    let issues = def.validate(&|_| true);
    assert!(
        issues
            .iter()
            .any(|issue| issue.error && issue.message.contains("Gaze")),
        "a weight that is not a parameter: {issues:?}"
    );
    def.parameters
        .push(ParameterDef::new("Gaze", ParameterKind::Float));
    assert!(def.validate(&|_| true).iter().all(|issue| !issue.error));
    def.rename_parameter("LookX", "AimX").unwrap();
    let IkDef::LookAt { target, .. } = &def.ik[0] else {
        unreachable!()
    };
    assert_eq!(target.x, "AimX");
    let json = serde_json::to_string(&def).unwrap();
    assert_eq!(GraphDef::from_json(&json).unwrap(), def);
}
