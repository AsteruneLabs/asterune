use asterune_game_core::animation;
use asterune_game_core::animation::{Clip, RigSkeleton};
use asterune_game_core::instance::object::{Pose, Recipe};
use asterune_game_core::instance::{
    InstanceBuilder, JointComponent, JointKind, KeyframeComponent, KeyframeSequenceComponent,
    PoseComponent,
};

use super::*;
use crate::document::animation::{AnimationEdit, PosePath, PoseValue, mirrored_name};

const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

fn world_root(document: &StudioDocument) -> InstanceId {
    document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .expect("a blank document has a world")
        .id
}

struct Fixture {
    document: StudioDocument,
    sequence: InstanceId,
    model: InstanceId,
}

impl Fixture {
    fn new() -> Self {
        let mut document = StudioDocument::blank();
        let root = world_root(&document);
        let (sequence, model) = document
            .edit("set up", move |arena| {
                let model = InstanceBuilder::new(
                    ClassId::Object,
                    "Dummy",
                    InstanceComponent::Object(Default::default()),
                )
                .parent(root)
                .build(arena);
                let mut make_part = |name: &str, at: glam::Vec3, parent: InstanceId| {
                    let mut part = Recipe::Block.object();
                    part.frame = Pose::new(at, glam::Quat::IDENTITY);
                    part.geometry.as_mut().unwrap().size = glam::Vec3::splat(1.0);
                    InstanceBuilder::new(ClassId::Object, name, InstanceComponent::Object(part))
                        .parent(parent)
                        .build(arena)
                };
                let torso = make_part("Torso", glam::Vec3::new(0.0, 3.0, 0.0), model);
                let right = make_part("Right Arm", glam::Vec3::new(1.5, 3.0, 0.0), model);
                let left = make_part("Left Arm", glam::Vec3::new(-1.5, 3.0, 0.0), model);
                let hand = make_part("Right Hand", glam::Vec3::new(2.5, 3.0, 0.0), model);
                let mut motor = |name: &str, object0, object1, c0: glam::Vec3| {
                    let mut joint = JointComponent::new(JointKind::Motor6D);
                    joint.object0 = Some(object0);
                    joint.object1 = Some(object1);
                    joint.c0_position = c0;
                    InstanceBuilder::new(ClassId::Motor6D, name, InstanceComponent::Joint(joint))
                        .parent(object0)
                        .build(arena);
                };
                motor(
                    "RightShoulder",
                    torso,
                    right,
                    glam::Vec3::new(1.5, 0.0, 0.0),
                );
                motor("LeftShoulder", torso, left, glam::Vec3::new(-1.5, 0.0, 0.0));
                motor("RightWrist", right, hand, glam::Vec3::new(1.0, 0.0, 0.0));
                let sequence = InstanceBuilder::new(
                    ClassId::KeyframeSequence,
                    "Wave",
                    InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
                )
                .parent(root)
                .build(arena);
                Ok((sequence, model))
            })
            .expect("fixture");
        Self {
            document,
            sequence,
            model,
        }
    }

    fn clip(&self) -> Clip {
        Clip::from_arena(self.document.arena(), self.sequence).expect("the sequence reads")
    }

    fn saved_clip(&self) -> Clip {
        let bytes = self.document.to_astx().unwrap();
        let reloaded = StudioDocument::from_astx(&bytes).expect("the document round trips");
        let sequence = reloaded
            .arena()
            .iter()
            .find(|node| node.class == ClassId::KeyframeSequence)
            .expect("the sequence survives a save")
            .id;
        Clip::from_arena(reloaded.arena(), sequence).expect("the reloaded sequence reads")
    }

    fn key(&mut self, time: f32, path: &[&str], rotation: [f32; 4]) -> InstanceId {
        let path = PosePath(path.iter().map(|name| (*name).to_owned()).collect());
        self.document
            .set_animation_pose(
                self.sequence,
                time,
                &path,
                PoseValue {
                    position: [0.0; 3],
                    rotation,
                },
            )
            .expect("the key is written")
    }
}

fn turn(radians: f32) -> [f32; 4] {
    glam::Quat::from_rotation_y(radians).to_array()
}

#[test]
fn key_track_creates_keyframe_and_pose() {
    let mut fixture = Fixture::new();
    fixture.key(0.5, &["Right Arm"], turn(0.4));
    let clip = fixture.clip();
    assert_eq!(clip.markers.len(), 1);
    assert!((clip.markers[0].time - 0.5).abs() < 1e-5);
    let track = clip.track("Right Arm").expect("the track exists");
    assert_eq!(track.keys.len(), 1);
    assert!(
        track.keys[0]
            .sample
            .rotation
            .abs_diff_eq(glam::Quat::from_rotation_y(0.4), 1e-5)
    );
    assert_eq!(fixture.document.undo_label(), Some("Key Right Arm"));
    fixture.document.undo().expect("undo");
    assert!(fixture.clip().markers.is_empty());
}

#[test]
fn matching_timestamp_reuses_keyframe() {
    let mut fixture = Fixture::new();
    fixture.key(0.25, &["Right Arm"], turn(0.1));
    fixture.key(0.25, &["Left Arm"], turn(0.2));
    let clip = fixture.clip();
    assert_eq!(clip.markers.len(), 1, "one time is one keyframe");
    assert_eq!(clip.markers[0].poses, 2);
}

#[test]
fn key_child_inserts_parent_pose() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    fixture.key(1.0, &["Right Arm"], turn(1.0));
    let before = fixture
        .clip()
        .track("Right Arm")
        .and_then(|track| track.sample(0.5))
        .expect("the arm interpolates at 0.5");
    fixture.key(0.5, &["Right Arm", "Right Hand"], turn(0.3));
    let clip = fixture.clip();
    let after = clip
        .track("Right Arm")
        .and_then(|track| track.sample(0.5))
        .expect("the arm still interpolates at 0.5");
    assert!(
        after.rotation.abs_diff_eq(before.rotation, 1e-5),
        "inserting a parent pose moved the parent: {before:?} → {after:?}"
    );
    assert_eq!(clip.track("Right Arm").expect("arm").keys.len(), 3);
    let hand = clip.track("Right Hand").expect("the hand is keyed");
    assert_eq!(hand.parent, "Right Arm", "the file nests it under the arm");
}

#[test]
fn clear_key_with_children_flattens() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    fixture.key(1.0, &["Right Arm"], turn(1.0));
    fixture.key(0.5, &["Right Arm", "Right Hand"], turn(0.3));
    fixture.key(0.5, &["Right Arm"], turn(-2.0));
    fixture
        .document
        .clear_animation_pose(fixture.sequence, 0.5, "Right Arm")
        .expect("the key clears");
    let clip = fixture.clip();
    let hand = clip.track("Right Hand").expect("the hand survives");
    assert_eq!(hand.keys.len(), 1);
    assert_eq!(hand.parent, "Right Arm");
    let arm = clip.track("Right Arm").expect("the arm survives");
    let sampled = arm.sample(0.5).expect("the arm samples");
    let expected = glam::Quat::from_rotation_y(0.0).slerp(glam::Quat::from_rotation_y(1.0), 0.5);
    assert!(
        sampled.rotation.abs_diff_eq(expected, 1e-4),
        "the flattened key did not land on the curve: {sampled:?}"
    );
}

#[test]
fn clear_leaf_key_removes_empty_keyframe() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    fixture.key(0.5, &["Right Arm"], turn(0.5));
    fixture
        .document
        .clear_animation_pose(fixture.sequence, 0.5, "Right Arm")
        .expect("the key clears");
    let clip = fixture.clip();
    assert_eq!(clip.markers.len(), 1, "the emptied keyframe went with it");
    assert_eq!(clip.track("Right Arm").expect("the track").keys.len(), 1);
}

#[test]
fn named_keyframe_retained_when_empty() {
    let mut fixture = Fixture::new();
    fixture.key(0.4, &["Right Arm"], turn(0.5));
    let keyframe = fixture.clip().markers[0].id;
    fixture
        .document
        .edit_animation(
            fixture.sequence,
            AnimationEdit::RenameKeyframe {
                id: keyframe,
                name: "FootstepLeft",
            },
        )
        .expect("rename");
    fixture
        .document
        .clear_animation_pose(fixture.sequence, 0.4, "Right Arm")
        .expect("the key clears");
    let clip = fixture.clip();
    assert_eq!(clip.markers.len(), 1);
    assert_eq!(clip.markers[0].name, "FootstepLeft");
    assert_eq!(clip.markers[0].poses, 0);
}

#[test]
fn drag_key_onto_key_merges() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.1));
    fixture.key(0.5, &["Left Arm"], turn(0.2));
    let moving = fixture
        .clip()
        .markers
        .iter()
        .find(|marker| (marker.time - 0.5).abs() < 1e-5)
        .expect("the second keyframe")
        .id;
    fixture
        .document
        .edit_animation(
            fixture.sequence,
            AnimationEdit::MoveKeyframes(&[(moving, 0.0)]),
        )
        .expect("the drag lands");
    let clip = fixture.clip();
    assert_eq!(
        clip.markers.len(),
        1,
        "two keyframes at one time is a bad file"
    );
    assert_eq!(clip.track("Right Arm").expect("right").keys.len(), 1);
    assert_eq!(clip.track("Left Arm").expect("left").keys.len(), 1);
}

#[test]
fn time_operations_preserve_clip_validity() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    fixture.key(1.0, &["Right Arm"], turn(1.0));
    fixture
        .document
        .edit_animation(fixture.sequence, AnimationEdit::ScaleTime(2.0))
        .expect("scale");
    assert!((fixture.clip().length() - 2.0).abs() < 1e-5);
    fixture
        .document
        .edit_animation(fixture.sequence, AnimationEdit::Reverse)
        .expect("reverse");
    let clip = fixture.clip();
    assert!(
        (clip.length() - 2.0).abs() < 1e-5,
        "reversing keeps the length"
    );
    let arm = clip.track("Right Arm").expect("the track");
    assert!(
        arm.keys[1]
            .sample
            .rotation
            .abs_diff_eq(glam::Quat::from_rotation_y(0.0), 1e-5)
    );
    fixture
        .document
        .edit_animation(
            fixture.sequence,
            AnimationEdit::ShiftFrom {
                from: 0.0,
                delta: 0.5,
            },
        )
        .expect("shift");
    assert!((fixture.clip().length() - 2.5).abs() < 1e-5);
}

#[test]
fn snap_to_frames_merges_keys() {
    let mut fixture = Fixture::new();
    fixture.key(0.100, &["Right Arm"], turn(0.1));
    fixture.key(0.104, &["Left Arm"], turn(0.2));
    assert_eq!(fixture.clip().markers.len(), 2);
    fixture
        .document
        .edit_animation(fixture.sequence, AnimationEdit::SnapToFrames(30.0))
        .expect("snap");
    let clip = fixture.clip();
    assert_eq!(clip.markers.len(), 1);
    assert!((clip.markers[0].time - 0.1).abs() < 1e-4);
    assert!(clip.track("Right Arm").is_some() && clip.track("Left Arm").is_some());
}

#[test]
fn easing_and_weights_validated_and_saved() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    let pose = fixture.clip().track("Right Arm").expect("track").keys[0].pose;
    fixture
        .document
        .edit_animation(
            fixture.sequence,
            AnimationEdit::SetPoseEasing {
                poses: &[pose],
                style: Some(3),
                direction: Some(2),
            },
        )
        .expect("easing");
    fixture
        .document
        .edit_animation(
            fixture.sequence,
            AnimationEdit::SetPoseWeights {
                poses: &[pose],
                weight: Some(3.0),
                mask_weight: Some(-1.0),
            },
        )
        .expect("weights");
    let saved = fixture.saved_clip();
    let key = &saved.track("Right Arm").expect("track").keys[0];
    assert_eq!(key.easing_style, 3);
    assert_eq!(key.easing_direction, 2);
    assert!((key.sample.weight - 1.0).abs() < 1e-6, "weight clamps to 1");
    assert!(key.sample.mask_weight.abs() < 1e-6, "mask clamps to 0");
    assert!(
        fixture
            .document
            .edit_animation(
                fixture.sequence,
                AnimationEdit::SetPoseEasing {
                    poses: &[pose],
                    style: Some(9),
                    direction: None,
                },
            )
            .is_err()
    );
}

#[test]
fn mirror_swaps_sides_and_reflects() {
    let mut fixture = Fixture::new();
    let right = turn(0.8);
    fixture.key(0.0, &["Right Arm"], right);
    fixture.key(0.0, &["Left Arm"], turn(0.0));
    fixture
        .document
        .mirror_animation(fixture.sequence, None)
        .expect("mirror");
    let clip = fixture.clip();
    let left_now = clip.track("Left Arm").expect("left").keys[0]
        .sample
        .rotation;
    let source = glam::Quat::from_array(right);
    let expected = glam::Quat::from_xyzw(source.x, -source.y, -source.z, source.w).normalize();
    assert!(
        left_now.abs_diff_eq(expected, 1e-5) || left_now.abs_diff_eq(-expected, 1e-5),
        "left arm did not take the mirrored right pose: {left_now:?}"
    );
    let right_now = clip.track("Right Arm").expect("right").keys[0]
        .sample
        .rotation;
    assert!(
        right_now.abs_diff_eq(glam::Quat::IDENTITY, 1e-5)
            || right_now.abs_diff_eq(-glam::Quat::IDENTITY, 1e-5)
    );
}

#[test]
fn mirrored_name_handles_rig_spellings() {
    assert_eq!(mirrored_name("Right Arm"), "Left Arm");
    assert_eq!(mirrored_name("Left Arm"), "Right Arm");
    assert_eq!(mirrored_name("RightUpperLeg"), "LeftUpperLeg");
    assert_eq!(mirrored_name("LeftHand"), "RightHand");
    assert_eq!(mirrored_name("Torso"), "Torso");
    assert_eq!(mirrored_name("Head"), "Head");
}

#[test]
fn command_rejects_foreign_instance() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.2));
    let root = world_root(&fixture.document);
    let other = fixture
        .document
        .edit("second sequence", move |arena| {
            let sequence = InstanceBuilder::new(
                ClassId::KeyframeSequence,
                "Other",
                InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
            )
            .parent(root)
            .build(arena);
            let keyframe = InstanceBuilder::new(
                ClassId::Keyframe,
                "Keyframe",
                InstanceComponent::Keyframe(KeyframeComponent { time: 0.0 }),
            )
            .parent(sequence)
            .build(arena);
            InstanceBuilder::new(
                ClassId::Pose,
                "Right Arm",
                InstanceComponent::Pose(PoseComponent::default()),
            )
            .parent(keyframe)
            .build(arena);
            Ok(keyframe)
        })
        .expect("second sequence");
    let before = fixture.document.history().len();
    assert!(
        fixture
            .document
            .edit_animation(fixture.sequence, AnimationEdit::RemoveKeyframes(&[other]))
            .is_err()
    );
    assert_eq!(
        fixture.document.history().len(),
        before,
        "a refused command leaves no history behind"
    );
}

#[test]
fn loop_and_priority_validated_and_round_trip() {
    let mut fixture = Fixture::new();
    fixture
        .document
        .edit_animation(fixture.sequence, AnimationEdit::SetLoop(false))
        .expect("loop");
    fixture
        .document
        .edit_animation(fixture.sequence, AnimationEdit::SetPriority(1000))
        .expect("priority");
    let saved = fixture.saved_clip();
    assert!(!saved.looped);
    assert_eq!(saved.priority, 1000);
    assert!(
        fixture
            .document
            .edit_animation(fixture.sequence, AnimationEdit::SetPriority(77))
            .is_err(),
        "77 is not an AnimationPriority"
    );
}

#[test]
fn invalid_pose_rejected() {
    let mut fixture = Fixture::new();
    let before = fixture.document.history().len();
    let path = PosePath(vec!["Right Arm".to_owned()]);
    for value in [
        PoseValue {
            position: [f32::NAN, 0.0, 0.0],
            rotation: IDENTITY,
        },
        PoseValue {
            position: [0.0; 3],
            rotation: [0.0; 4],
        },
    ] {
        assert!(
            fixture
                .document
                .set_animation_pose(fixture.sequence, 0.0, &path, value)
                .is_err()
        );
    }
    assert!(fixture.clip().markers.is_empty());
    assert_eq!(fixture.document.history().len(), before);
}

#[test]
fn remove_track_removes_keys() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.1));
    fixture.key(0.5, &["Right Arm"], turn(0.2));
    fixture.key(0.5, &["Left Arm"], turn(0.3));
    let removed = fixture
        .document
        .remove_animation_track(fixture.sequence, "Right Arm")
        .expect("the track goes");
    assert_eq!(removed, 2);
    let clip = fixture.clip();
    assert!(clip.track("Right Arm").is_none());
    assert!(clip.track("Left Arm").is_some());
    assert_eq!(clip.markers.len(), 1);
}

#[test]
fn edited_clip_poses_rig() {
    let mut fixture = Fixture::new();
    fixture.key(0.0, &["Right Arm"], turn(0.0));
    fixture.key(1.0, &["Right Arm"], turn(std::f32::consts::FRAC_PI_2));
    let skeleton = RigSkeleton::from_arena(fixture.document.arena(), fixture.model);
    let clip = fixture.clip();
    let transforms = animation::joint_transforms(&clip, 1.0);
    let placed = skeleton.pose(&transforms, None);
    let hand = skeleton
        .parts
        .values()
        .find(|part| part.name == "Right Hand")
        .expect("the hand");
    let (_, position, _) = placed
        .iter()
        .find(|(id, _, _)| *id == hand.id)
        .copied()
        .expect("the hand is placed");
    assert!(
        (position - glam::Vec3::new(1.5, 3.0, -1.0)).length() < 1e-4,
        "the hand landed at {position:?}"
    );
}

#[test]
fn bulk_pose_capture_is_one_atomic_undoable_edit() {
    let mut fixture = Fixture::new();
    let writes = [
        (
            PosePath(vec!["Torso".into(), "Right Arm".into()]),
            PoseValue {
                position: [1.0, 2.0, 3.0],
                rotation: IDENTITY,
            },
        ),
        (
            PosePath(vec!["Torso".into(), "Left Arm".into()]),
            PoseValue {
                position: [-1.0, 2.0, 3.0],
                rotation: IDENTITY,
            },
        ),
    ];
    let before = fixture.document.revision();
    let ids = fixture
        .document
        .set_animation_poses(fixture.sequence, 0.5, &writes, "Key Pose")
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(fixture.document.revision(), before + 1);
    assert_eq!(fixture.document.undo_label(), Some("Key Pose"));
    let clip = fixture.clip();
    assert_eq!(
        clip.track("Right Arm").unwrap().keys[0].sample.position,
        glam::Vec3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        clip.track("Left Arm").unwrap().keys[0].sample.position,
        glam::Vec3::new(-1.0, 2.0, 3.0)
    );
    fixture.document.undo().unwrap();
    assert!(fixture.clip().markers.is_empty());
    fixture.document.redo().unwrap();
    assert_eq!(fixture.clip(), clip);
    let saved = fixture.document.to_astx().unwrap();
    let mut bad = writes.to_vec();
    bad[1].1.rotation = [0.0; 4];
    assert!(
        fixture
            .document
            .set_animation_poses(fixture.sequence, 1.0, &bad, "Key Pose")
            .is_err()
    );
    assert_eq!(fixture.document.to_astx().unwrap(), saved);
}
