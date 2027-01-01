use std::rc::Rc;

use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::{
    ClassId, InstanceBuilder, InstanceComponent, InstanceId, JointComponent, JointKind,
    KeyframeSequenceComponent,
};

use super::*;
use crate::host::animation;
use crate::host::animation::{Binding, Session};
use crate::studio_assets::STUDIO_MAIN;
use crate::{StudioProject, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Rig")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio animation test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Rig {
    pub model: InstanceId,
    pub right_arm: InstanceId,
    pub sequence: InstanceId,
}

fn rig(project: &mut StudioProject) -> Rig {
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .expect("a blank place has a world")
        .id;
    project
        .document_mut()
        .edit("build a rig", move |arena| {
            let model = InstanceBuilder::new(
                ClassId::Object,
                "Dummy",
                InstanceComponent::Object(Default::default()),
            )
            .parent(world_root)
            .build(arena);

            let mut part = |name: &str, at: glam::Vec3, size: glam::Vec3, color: [f32; 4]| {
                let body = asterune_game_core::instance::object::ObjectComponent::block(
                    asterune_game_core::instance::object::Pose::at(at),
                    size,
                    color,
                );
                InstanceBuilder::new(ClassId::Object, name, InstanceComponent::Object(body))
                    .parent(model)
                    .build(arena)
            };

            const SKIN: [f32; 4] = [0.98, 0.86, 0.36, 1.0];
            const SHIRT: [f32; 4] = [0.25, 0.49, 0.78, 1.0];
            const TROUSERS: [f32; 4] = [0.18, 0.21, 0.28, 1.0];

            let root = part(
                "RootPart",
                glam::Vec3::new(0.0, 3.0, 0.0),
                glam::Vec3::new(2.0, 2.0, 1.0),
                SHIRT,
            );
            let torso = part(
                "Torso",
                glam::Vec3::new(0.0, 3.0, 0.0),
                glam::Vec3::new(2.0, 2.0, 1.0),
                SHIRT,
            );
            let head = part(
                "Head",
                glam::Vec3::new(0.0, 4.5, 0.0),
                glam::Vec3::new(2.0, 1.0, 1.0),
                SKIN,
            );
            let right_arm = part(
                "Right Arm",
                glam::Vec3::new(1.5, 3.0, 0.0),
                glam::Vec3::new(1.0, 2.0, 1.0),
                SKIN,
            );
            let left_arm = part(
                "Left Arm",
                glam::Vec3::new(-1.5, 3.0, 0.0),
                glam::Vec3::new(1.0, 2.0, 1.0),
                SKIN,
            );
            let right_leg = part(
                "Right Leg",
                glam::Vec3::new(0.5, 1.0, 0.0),
                glam::Vec3::new(1.0, 2.0, 1.0),
                TROUSERS,
            );
            let left_leg = part(
                "Left Leg",
                glam::Vec3::new(-0.5, 1.0, 0.0),
                glam::Vec3::new(1.0, 2.0, 1.0),
                TROUSERS,
            );

            arena
                .add_builtin(
                    model,
                    asterune_game_core::instance::object::BuiltinComponent::Animator(
                        asterune_game_core::instance::object::Animator {
                            stamp: 0,
                            skeleton_root: Some(root),
                        },
                    ),
                )
                .expect("the rig's root");

            let mut motor = |name: &str,
                             object0: InstanceId,
                             object1: InstanceId,
                             c0: glam::Vec3,
                             c1: glam::Vec3| {
                let mut joint = JointComponent::new(JointKind::Motor6D);
                joint.object0 = Some(object0);
                joint.object1 = Some(object1);
                joint.c0_position = c0;
                joint.c1_position = c1;
                InstanceBuilder::new(ClassId::Motor6D, name, InstanceComponent::Joint(joint))
                    .parent(object0)
                    .build(arena);
            };
            motor("RootJoint", root, torso, glam::Vec3::ZERO, glam::Vec3::ZERO);
            motor(
                "Neck",
                torso,
                head,
                glam::Vec3::new(0.0, 1.0, 0.0),
                glam::Vec3::new(0.0, -0.5, 0.0),
            );
            motor(
                "Right Shoulder",
                torso,
                right_arm,
                glam::Vec3::new(1.0, 0.5, 0.0),
                glam::Vec3::new(-0.5, 0.5, 0.0),
            );
            motor(
                "Left Shoulder",
                torso,
                left_arm,
                glam::Vec3::new(-1.0, 0.5, 0.0),
                glam::Vec3::new(0.5, 0.5, 0.0),
            );
            motor(
                "Right Hip",
                torso,
                right_leg,
                glam::Vec3::new(0.5, -1.0, 0.0),
                glam::Vec3::new(0.0, 1.0, 0.0),
            );
            motor(
                "Left Hip",
                torso,
                left_leg,
                glam::Vec3::new(-0.5, -1.0, 0.0),
                glam::Vec3::new(0.0, 1.0, 0.0),
            );

            let sequence = InstanceBuilder::new(
                ClassId::KeyframeSequence,
                "Wave",
                InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
            )
            .parent(world_root)
            .build(arena);

            Ok(Rig {
                model,
                right_arm,
                sequence,
            })
        })
        .expect("the rig builds")
}

fn wave(host: &StudioHost, rig: Rig) {
    host.invoke(
        "animation.bind",
        &json!({ "sequence": rig.sequence, "rig": rig.model }),
    )
    .expect("the editor binds to the rig");
    let key = |time: f32, track: &str, euler: [f32; 3]| {
        host.invoke(
            "animation.command",
            &json!({
                "name": "key",
                "time": time,
                "track": track,
                "euler": [euler[0], euler[1], euler[2]],
            }),
        )
        .unwrap_or_else(|error| panic!("keying {track} at {time}s: {error}"));
    };
    key(0.0, "Right Arm", [0.0, 0.0, 0.0]);
    key(0.25, "Right Arm", [0.0, 0.0, 155.0]);
    key(0.5, "Right Arm", [0.0, 0.0, 130.0]);
    key(0.75, "Right Arm", [0.0, 0.0, 155.0]);
    key(1.0, "Right Arm", [0.0, 0.0, 130.0]);
    key(1.4, "Right Arm", [0.0, 0.0, 0.0]);
    key(0.35, "Head", [0.0, 22.0, 0.0]);
    key(1.2, "Head", [0.0, 0.0, 0.0]);
    key(0.3, "Torso", [0.0, 0.0, -5.0]);
    key(1.3, "Torso", [0.0, 0.0, 0.0]);
    host.invoke(
        "animation.command",
        &json!({ "name": "loop", "value": true }),
    )
    .expect("a wave loops");
    host.invoke(
        "animation.command",
        &json!({ "name": "addKeyframe", "time": 0.25, "label": "WaveUp" }),
    )
    .expect("a cue a script can listen for");
    host.invoke("animation.bind", &json!({ "sequence": 0, "rig": 0 }))
        .expect("the editor lets go");
}

const ANIMATION_BUBBLES: &[&str] = &[
    "AnimationHint",
    "AnimationClipBarHint",
    "AnimationTransportHint",
    "AnimationSelectionBarHint",
];

#[test]
fn animation_editor_lists_rig_joints() {
    let mut project = scratch_project("anim-open");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    show_panel(&host, &mut probe, "Animation");
    assert!(
        probe.press("Tab_Animation", 30),
        "the console has an Animation tab"
    );
    assert!(
        probe.holds("AnimationNew"),
        "the empty state offers a new animation"
    );
    assert!(
        probe.holds("OpenAnimation_Wave"),
        "and the clip that is already in the place"
    );
    assert!(probe.press("OpenAnimation_Wave", 40), "opening it works");

    for track in [
        "Torso",
        "Head",
        "Right Arm",
        "Left Arm",
        "Right Leg",
        "Left Leg",
    ] {
        assert!(
            probe.holds(&format!("Track_{track}")),
            "the track list has a row for {track}; it has {:?}",
            probe
                .elements
                .iter()
                .filter(|(name, _)| name.starts_with("Track_"))
                .map(|(name, _)| name.clone())
                .collect::<Vec<_>>()
        );
    }
    assert!(
        probe
            .text_under("AnimationRig")
            .iter()
            .any(|line| line == "Dummy"),
        "the clip bar names the rig: {:?}",
        probe.text_under("AnimationRig")
    );
    let _ = built;
}

#[test]
fn animation_bars_drive_timeline() {
    let mut project = scratch_project("anim-bars");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let facts = probe.text_under("AnimationFacts").join(" ");
    assert!(
        facts.contains("1.40s") && facts.contains("4 tracks"),
        "the clip bar states the clip: {facts:?}"
    );

    assert!(probe.press("Anim_forward", 12));
    assert!(probe.press("Anim_forward", 12));
    let time = probe.text_under("AnimationTime").join(" ");
    assert!(time.contains("f2"), "two steps is frame two: {time:?}");
    assert!(probe.press("Anim_end", 12));
    assert!(
        probe.text_under("AnimationTime").join(" ").contains("f42"),
        "the end of a 1.4s clip at 30fps is frame 42: {:?}",
        probe.text_under("AnimationTime")
    );
    assert!(probe.press("Anim_start", 12));
    assert!(probe.text_under("AnimationTime").join(" ").contains("f0"));

    assert!(
        !probe.holds("TimelineOverview"),
        "a fitted timeline has nowhere else to be"
    );
    assert!(press_in_bar(
        &mut probe,
        "AnimationTransport",
        "AnimationZoomIn",
        "zoomin"
    ));
    assert!(press_in_bar(
        &mut probe,
        "AnimationTransport",
        "AnimationZoomIn",
        "zoomin"
    ));
    assert!(
        probe.holds("TimelineOverview"),
        "a zoomed timeline says where in the clip it is"
    );
    assert!(probe.press("AnimationFit", 12));
    assert!(
        !probe.holds("TimelineOverview"),
        "Fit goes back to the whole clip"
    );

    assert!(probe.submit("AnimationFilter", "arm", 20));
    assert!(probe.holds("Track_Right Arm"));
    assert!(probe.holds("Track_Left Arm"));
    assert!(
        !probe.holds("Track_Right Leg"),
        "a filtered list is filtered"
    );
    assert!(probe.submit("AnimationFilter", "", 20));
    assert!(probe.holds("Track_Right Leg"));
}

#[test]
fn posing_uses_current_pose_and_keys_changes() {
    let mut project = scratch_project("anim-pose");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("reopen the clip the way the editor does");

    host.invoke("animation.pose", &json!({ "time": 0.5 }))
        .expect("scrub");
    let drag_start = host
        .invoke("document.select", &json!({ "ids": [built.right_arm] }))
        .and_then(|_| host.invoke("document.transforms", &json!({})))
        .expect("what a drag would be measured from");
    let posed = drag_start[0]["position"][1].as_f64().expect("a height");
    let authored = {
        let project = host.project.borrow();
        let node = project
            .document()
            .arena()
            .get(built.right_arm)
            .expect("the arm");
        match &node.component {
            InstanceComponent::Object(part) => part.frame.position.y as f64,
            _ => panic!("the arm is a part"),
        }
    };
    assert!(
        (posed - authored).abs() > 0.4,
        "a drag at 0.5s must start from the raised arm ({posed}), not the rest pose ({authored})"
    );

    assert!(
        (authored - 3.0).abs() < 1e-4,
        "the preview wrote into the document"
    );

    let lifted = posed as f32 + 1.5;
    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "transform",
                "name": "Position",
                "edits": [{ "id": built.right_arm, "value": [
                    drag_start[0]["position"][0].as_f64().unwrap_or_default(),
                    lifted,
                    drag_start[0]["position"][2].as_f64().unwrap_or_default(),
                ]}],
            },
        }),
    )
    .expect("the drag lands");

    {
        let project = host.project.borrow();
        let node = project
            .document()
            .arena()
            .get(built.right_arm)
            .expect("the arm");
        let InstanceComponent::Object(part) = &node.component else {
            panic!("the arm is a part");
        };
        assert!(
            (part.frame.position.y - 3.0).abs() < 1e-4,
            "posing a limb must not dirty the document: {:?}",
            part.frame.position
        );
    }

    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(30);
    let shown = probe.text_under("Property_Position").join(" ");
    assert!(
        shown.contains(&format!("{:.3}", lifted)[..4]),
        "the panel shows where the limb stands ({lifted}), not where it rests: {shown:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let keyed = host
        .invoke(
            "animation.command",
            &json!({ "name": "capture", "time": 0.5, "at": 0.5 }),
        )
        .expect("the pose is keyed");
    assert_eq!(
        keyed["keyed"].as_u64(),
        Some(1),
        "only the limb that moved is keyed, not every joint the clip animates"
    );
    assert_eq!(keyed["held"].as_bool(), Some(false));
}

#[test]
fn authored_animation_round_trips() {
    let mut project = scratch_project("anim-astx");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);

    let bytes = host.project.borrow().document().to_astx().unwrap();
    let reloaded = crate::StudioDocument::from_astx(&bytes).expect("the document round trips");
    let sequence = reloaded
        .arena()
        .iter()
        .find(|node| node.class == ClassId::KeyframeSequence)
        .expect("the clip survives")
        .id;
    let clip = asterune_game_core::animation::Clip::from_arena(reloaded.arena(), sequence)
        .expect("and reads back as a clip");
    assert!(clip.looped, "the loop flag is part of the clip");
    assert_eq!(
        clip.tracks.len(),
        4,
        "the arm and head, and the chain above them"
    );
    assert!(
        (clip.length() - 1.4).abs() < 1e-4,
        "the clip is as long as its last keyframe: {}",
        clip.length()
    );
    assert!(
        clip.markers.iter().any(|marker| marker.name == "WaveUp"),
        "a renamed keyframe is a cue a script listens for and must not be tidied away"
    );
    let arm = clip.track("Right Arm").expect("the arm is animated");
    assert_eq!(arm.keys.len(), 6);
    let raised = arm.sample(0.5).expect("a pose at the top of the wave");
    let rest = arm.sample(0.0).expect("a pose at the start");
    assert!(
        raised.rotation.angle_between(rest.rotation).to_degrees() > 90.0,
        "the arm goes up: {:?}",
        raised.rotation.angle_between(rest.rotation).to_degrees()
    );
}

#[test]
fn clip_events_add_move_rename_and_undo() {
    let mut project = scratch_project("anim-events");
    let built = rig(&mut project);
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("the editor binds to the clip");
    let command = |payload: serde_json::Value| {
        host.invoke("animation.command", &payload)
            .unwrap_or_else(|error| panic!("{payload}: {error}"))
    };
    let events = || host.invoke("animation.state", &json!({})).unwrap()["events"].clone();
    let clip_events = || {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .unwrap()
            .events
            .iter()
            .map(|event| (event.name.clone(), event.value.clone(), event.time))
            .collect::<Vec<_>>()
    };

    let step = command(
        json!({ "name": "addEvent", "time": 0.5, "label": "Footstep", "value": "left" }),
    )["id"]
        .as_u64()
        .unwrap();
    command(json!({ "name": "addEvent", "time": 0.62, "label": "Footstep", "value": "right" }));
    let listed = events();
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
    assert_eq!(listed[0]["value"], "left");
    assert!(
        clip_events()
            .iter()
            .any(|(name, value, time)| name == "Footstep"
                && value == "right"
                && (time - 0.62).abs() < 1e-4),
        "the runtime clip hears the new event: {:?}",
        clip_events()
    );

    command(json!({ "name": "setEvent", "id": step, "label": "Stomp", "value": "heavy" }));
    assert_eq!(events()[0]["name"], "Stomp");
    assert_eq!(events()[0]["value"], "heavy");

    let lone = events()[1]["id"].as_u64().unwrap();
    let keyframes = || {
        let project = host.project.borrow();
        project.document().arena().children(built.sequence).len()
    };
    let before = keyframes();
    command(json!({ "name": "moveEvents", "moves": [{ "id": lone, "time": 0.9 }] }));
    command(json!({ "name": "moveEvents", "moves": [{ "id": lone, "time": 1.0 }] }));
    assert!((events()[1]["time"].as_f64().unwrap() - 1.0).abs() < 1e-4);
    assert_eq!(
        keyframes(),
        before - 1,
        "the 0.62 keyframe held only the event and goes with it"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo the drag");
    assert!(
        (events()[1]["time"].as_f64().unwrap() - 0.62).abs() < 1e-4,
        "one undo puts the drag back"
    );

    command(json!({ "name": "removeEvents", "ids": [step] }));
    assert_eq!(events().as_array().unwrap().len(), 1);
    assert!(
        host.invoke(
            "animation.command",
            &json!({ "name": "addEvent", "time": 0.2, "label": "  " })
        )
        .is_err(),
        "an event needs a name"
    );
}

#[test]
fn events_lane_adds_edits_and_drags_events() {
    let mut project = scratch_project("anim-events-lane");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));
    assert!(probe.holds("LaneEvents"), "the clip has an Events lane");
    assert!(probe.press("Anim_forward", 6));
    assert!(probe.press("Anim_forward", 6));

    assert!(probe.press("AnimationAddEvent", 10));
    assert!(probe.holds("EventDialog"), "the event dialog opens");
    assert!(probe.set_text("EventNameBox", "Footstep", 4));
    assert!(probe.set_text("EventValueBox", "left", 4));
    assert!(probe.press("EventConfirm", 10));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let events = host.invoke("animation.state", &json!({})).unwrap()["events"].clone();
    assert_eq!(events.as_array().map(Vec::len), Some(1), "{events}");
    assert_eq!(events[0]["name"], "Footstep");
    assert!(
        (events[0]["time"].as_f64().unwrap() - 2.0 / 30.0).abs() < 1e-3,
        "{events}"
    );
    let flag = probe
        .rect("EventFlag_Footstep")
        .expect("the event's flag is drawn");
    assert!(
        probe
            .text_under("LaneEvents")
            .iter()
            .any(|text| text.contains("Footstep"))
    );

    let lane = probe.rect("AnimationTimeline").expect("the lanes");
    let at = (flag[0] + flag[2] / 2.0, flag[1] + flag[3] / 2.0);
    probe.mouse_down(at, 2);
    probe.mouse_move((at.0 + 120.0, at.1), 4);
    probe.mouse_up(6);
    let moved = host.invoke("animation.state", &json!({})).unwrap()["events"][0]["time"]
        .as_f64()
        .unwrap();
    assert!(
        moved > 0.2,
        "the drag moved the event later: {moved} (lane {lane:?})"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    probe.key(DELETE_KEY, false, false, 6);
    let events = host.invoke("animation.state", &json!({})).unwrap()["events"].clone();
    assert_eq!(events.as_array().map(Vec::len), Some(0), "{events}");
}

#[test]
#[ignore]
fn animation_editor_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the animation captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    let mut project = scratch_project("anim-capture");
    let built = rig(&mut project);
    project.document_mut().set_selection([built.model]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (W, H), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the animation captures");
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-01-empty.png", rgba);
    }

    probe.press("OpenAnimation_Wave", 40);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-02-open.png", rgba);
    }

    host.invoke("document.select", &json!({ "ids": [] }))
        .expect("nothing selected");
    probe.step(4);
    let _ = probe.viewport("viewport.frameAll", json!({}));
    probe.step(10);
    let view = probe.rect("EngineViewport");
    let mut at = 0usize;
    for (index, frame) in [0usize, 5, 9, 14, 20, 26, 33, 40].into_iter().enumerate() {
        while at < frame {
            probe.press("Anim_forward", 2);
            at += 1;
        }
        probe.step(8);
        probe.capture();
        let Some(rgba) = probe.rgba.take() else {
            continue;
        };
        if let Some([x, y, w, h]) = view {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let cropped = image::imageops::crop_imm(
                &sheet,
                x.max(0.0) as u32,
                y.max(0.0) as u32,
                (w as u32).min(W),
                (h as u32).min(H),
            )
            .to_image();
            let path = dir.join(format!("anim-rig-{index:02}-f{frame}.png"));
            cropped.save(&path).expect("save the crop");
            eprintln!("wrote {}", path.display());
        }
    }

    probe.press("Anim_start", 6);
    for _ in 0..14 {
        probe.press("Anim_forward", 2);
    }
    probe.step(10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-03-keyed.png", rgba);
    }

    probe.press("AnimationZoomIn", 12);
    probe.press("AnimationZoomIn", 12);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-04-zoomed.png", rgba);
    }

    probe.press("AnimationFit", 12);
    probe.press("AnimationAutoKey", 12);
    probe.press("Track_Right Arm", 25);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-05-posing.png", rgba);
    }

    probe.press("AnimationChainSolve", 10);
    probe.press("AnimationOnionSkin", 10);
    probe.press("TrackMute_Left Arm", 10);
    probe.press("TrackLock_Left Leg", 14);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-07-armed.png", rgba);
    }

    probe.press("AnimationFit", 12);
    let (x, y) = key_at(&probe, 0.25, 1.4);
    probe.drag("AnimationTimeline", (x, y + 10.0), (x, y + 10.0), 25);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-08-keyframe.png", rgba);
    }

    probe.press("AnimationMore", 20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("anim-06-menu.png", rgba);
    }
}

#[test]
fn animation_menus_reach_document() {
    let mut project = scratch_project("anim-menus");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let length = || {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .length()
    };

    assert!(
        probe.press("AnimationMore", 20),
        "the bar has an overflow menu"
    );
    assert!(
        probe.holds("MenuEntry_reverse") && probe.holds("MenuEntry_mirror"),
        "and it holds the clip's tools"
    );
    assert!(probe.press("MenuEntry_faster", 25));
    assert!(
        (length() - 0.7).abs() < 1e-3,
        "retiming halved the clip: {}",
        length()
    );

    assert!(probe.press("AnimationPriority", 20));
    assert!(
        probe.press("MenuEntry_priority-0", 25),
        "Core is the first priority"
    );
    {
        let project = host.project.borrow();
        let clip = asterune_game_core::animation::Clip::from_arena(
            project.document().arena(),
            built.sequence,
        )
        .expect("the clip reads");
        assert_eq!(clip.priority, 0);
    }

    assert!(probe.right_click("Track_Right Arm", 25));
    assert!(
        probe.holds("MenuEntry_remove"),
        "a track's own menu can remove it"
    );
    assert!(probe.press("MenuEntry_remove", 30));
    {
        let project = host.project.borrow();
        let clip = asterune_game_core::animation::Clip::from_arena(
            project.document().arena(),
            built.sequence,
        )
        .expect("the clip reads");
        assert!(
            clip.track("Right Arm").is_none(),
            "the arm's track is gone: {:?}",
            clip.tracks
                .iter()
                .map(|track| &track.name)
                .collect::<Vec<_>>()
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn auto_key_writes_drag_pose() {
    let mut project = scratch_project("anim-auto");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));
    assert!(
        probe.press("AnimationAutoKey", 20),
        "the bar has an auto-key"
    );

    assert!(probe.press("Anim_forward", 12));
    assert!(probe.press("Anim_forward", 12));

    assert!(probe.press("Track_Right Arm", 20));
    let arm = {
        let transforms = host
            .invoke("document.transforms", &json!({}))
            .expect("what a drag would be measured from");
        transforms[0].clone()
    };
    let x = arm["position"][0].as_f64().unwrap_or_default();
    let y = arm["position"][1].as_f64().unwrap_or_default();
    let z = arm["position"][2].as_f64().unwrap_or_default();
    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "transform", "name": "Position", "edits": [{ "id": built.right_arm, "value": [x, y + 1.0, z] }] },
        }),
    )
    .expect("the drag lands");
    {
        let project = host.project.borrow();
        let clip = asterune_game_core::animation::Clip::from_arena(
            project.document().arena(),
            built.sequence,
        )
        .expect("the clip reads");
        assert!(clip.tracks.is_empty(), "the drag alone writes nothing");
    }

    probe.release("EngineViewport", 30);
    {
        let project = host.project.borrow();
        let clip = asterune_game_core::animation::Clip::from_arena(
            project.document().arena(),
            built.sequence,
        )
        .expect("the clip reads");
        let arm = clip
            .track("Right Arm")
            .expect("letting go of the handle keyed the limb");
        assert_eq!(arm.keys.len(), 1);
        assert!(
            (arm.keys[0].time - 2.0 / 30.0).abs() < 1e-3,
            "at the playhead, not at zero: {}",
            arm.keys[0].time
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn animating(host: &StudioHost, probe: &mut ShellProbe) {
    host.mcp_call(
        "commands",
        &serde_json::json!({ "action": "run", "id": "layout.preset", "target": "animation" }),
    )
    .expect("the Animating layout");
    probe.step(10);
    assert!(probe.press("AnimationView_clip", 20), "the Clip view");
}

fn key_at(probe: &ShellProbe, time: f32, length: f32) -> (f32, f32) {
    let rect = probe.rect("AnimationTimeline").expect("the lanes mounted");
    let inset = 6.0;
    let span = (length + 0.4f32).max(1.0);
    let pps = (rect[2] - inset * 2.0) / span;
    (rect[0] + inset + time * pps, rect[1])
}

#[test]
fn key_group_drag_and_band_select() {
    let mut project = scratch_project("anim-drag");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    animating(&host, &mut probe);
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let times = || {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .markers
            .iter()
            .map(|marker| (marker.time * 1000.0).round() / 1000.0)
            .collect::<Vec<_>>()
    };
    let before = times();
    assert!(
        before.contains(&0.5),
        "the wave has a key at half a second: {before:?}"
    );
    assert!(!probe.holds("AnimationDelete"));

    let (x, y) = key_at(&probe, 0.5, 1.4);
    let (to, _) = key_at(&probe, 0.7, 1.4);
    assert!(
        probe.drag("AnimationTimeline", (x, y + 10.0), (to, y + 10.0), 25),
        "the lanes take a drag"
    );
    let after = times();
    assert!(
        !after.contains(&0.5) && after.iter().any(|time| (time - 0.7).abs() < 0.02),
        "the key moved from 0.5s to 0.7s: {before:?} -> {after:?}"
    );

    assert_eq!(
        probe.text_under("AnimationSelectionCount"),
        vec!["1 keyframe".to_owned()]
    );
    assert!(
        probe.holds("AnimationDelete") && probe.holds("AnimationDuplicate"),
        "the band carries what acts on a selection"
    );
    assert!(
        probe.holds("AnimationCue"),
        "one selected keyframe has a cue field"
    );

    let (from, top) = key_at(&probe, 0.05, 1.4);
    let (until, _) = key_at(&probe, 1.3, 1.4);
    assert!(probe.drag(
        "AnimationTimeline",
        (from, top + 4.0),
        (until, top + 70.0),
        25
    ));
    let banded = probe.text_under("AnimationSelectionCount").join(" ");
    assert!(
        banded.ends_with("keyframes") && banded != "1 keyframes",
        "a band over the lanes selects the run under it: {banded:?}"
    );
    assert!(
        !probe.holds("AnimationCue"),
        "and several keyframes have no one cue to name"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn selection_band_names_and_weights() {
    let mut project = scratch_project("anim-band");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (2560, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let (x, y) = key_at(&probe, 0.25, 1.4);
    assert!(probe.drag("AnimationTimeline", (x, y + 10.0), (x, y + 10.0), 25));
    assert_eq!(
        probe.text_under("AnimationSelectionCount"),
        vec!["1 keyframe".to_owned()]
    );

    assert!(
        probe.submit("AnimationCue", "Footstep", 25),
        "the cue field takes a name"
    );
    let named = {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .markers
            .iter()
            .any(|marker| marker.name == "Footstep")
    };
    assert!(named, "the keyframe is called what the field says");

    assert!(
        probe.submit("AnimationWeight", "0.5", 25),
        "the weight field takes a number"
    );
    let weights: Vec<f32> = {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .tracks
            .iter()
            .filter_map(|track| {
                track
                    .keys
                    .iter()
                    .find(|key| (key.time - 0.25).abs() < 0.01)
                    .map(|key| key.sample.weight)
            })
            .collect()
    };
    assert!(
        !weights.is_empty() && weights.iter().all(|weight| (weight - 0.5).abs() < 1e-3),
        "every pose on that keyframe is half weight: {weights:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn duplicate_keyframes_at_playhead() {
    let mut project = scratch_project("anim-duplicate");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    animating(&host, &mut probe);
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let times = || {
        let project = host.project.borrow();
        let mut found = asterune_game_core::animation::Clip::from_arena(
            project.document().arena(),
            built.sequence,
        )
        .expect("the clip reads")
        .markers
        .iter()
        .map(|marker| (marker.time * 1000.0).round() / 1000.0)
        .collect::<Vec<_>>();
        found.sort_by(f32::total_cmp);
        found
    };
    let before = times();

    let (from, top) = key_at(&probe, 0.05, 1.4);
    let (until, _) = key_at(&probe, 0.6, 1.4);
    assert!(probe.drag(
        "AnimationTimeline",
        (from, top + 4.0),
        (until, top + 70.0),
        25
    ));
    let selected = probe.text_under("AnimationSelectionCount").join(" ");
    assert!(
        selected.ends_with("keyframes") && selected != "1 keyframes",
        "the band took the run under it: {selected:?}"
    );
    assert!(probe.press("Anim_end", 15));
    for _ in 0..6 {
        assert!(probe.press("Anim_forward", 8));
    }
    assert!(
        probe.press("AnimationDuplicate", 30),
        "the band duplicates the selection"
    );

    let after = times();
    assert!(
        after.len() > before.len(),
        "there are more keyframes than there were: {before:?} -> {after:?}"
    );
    let copies: Vec<f32> = after.iter().copied().filter(|time| *time > 1.45).collect();
    assert!(
        copies.len() >= 2,
        "the run came back as a run rather than as one key: {after:?}"
    );
    let originals: Vec<f32> = before
        .iter()
        .copied()
        .filter(|time| *time >= 0.05 && *time <= 0.6)
        .collect();
    assert_eq!(
        copies.len(),
        originals.len(),
        "every key in the band came back: {originals:?} -> {copies:?}"
    );
    for (original, copy) in originals.iter().zip(copies.iter()) {
        assert!(
            ((copy - copies[0]) - (original - originals[0])).abs() < 0.02,
            "the spacing is the spacing it had: {originals:?} -> {copies:?}"
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn track_mute_and_lock() {
    use asterune_game_core::HostBridge;

    let mut project = scratch_project("anim-holds");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("bind");

    let arm = |host: &StudioHost| {
        host.invoke("animation.pose", &json!({ "time": 0.25 }))
            .expect("pose");
        host.document_transforms()
            .into_iter()
            .find(|transform| transform.id == built.right_arm)
            .map(|transform| (transform.position, transform.rotation))
            .expect("the arm is in the pose")
    };
    let raised = arm(&host);

    host.invoke(
        "animation.command",
        &json!({ "name": "mute", "track": "Right Arm", "value": true }),
    )
    .expect("mute the arm");
    let held = arm(&host);
    assert!(
        held.1.angle_between(raised.1).to_degrees() > 5.0,
        "a muted limb is not where the clip was putting it"
    );
    host.invoke(
        "animation.command",
        &json!({ "name": "onion", "frames": 1, "step": 0.1 }),
    )
    .expect("turn the onion skin on");
    host.invoke("animation.pose", &json!({ "time": 0.25 }))
        .expect("pose");
    for ghost in host.document_ghosts().expect("the onion skin changed") {
        let ghosted = ghost
            .parts
            .iter()
            .find(|part| part.id == built.right_arm)
            .expect("the arm is in the ghost");
        assert!(
            ghosted.rotation.angle_between(held.1).to_degrees() < 1.0,
            "a muted limb is in the same place in every ghost as it is in the pose"
        );
    }
    host.invoke(
        "animation.command",
        &json!({ "name": "mute", "track": "Right Arm", "value": false }),
    )
    .expect("unmute");
    assert!(
        arm(&host).1.angle_between(raised.1).to_degrees() < 1.0,
        "unmuted, it is back where the clip has it"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "lock", "track": "Right Arm", "value": true }),
    )
    .expect("lock the arm");
    assert!(
        host.invoke(
            "animation.command",
            &json!({ "name": "capture", "time": 0.25, "track": "Right Arm" }),
        )
        .is_err(),
        "keying a locked limb is refused"
    );
    let before = arm(&host);
    host.invoke(
        "document.command",
        &json!({
            "command": {
                "command": "transform",
                "name": "Rotation",
                "edits": [{ "id": built.right_arm, "value": [0.0, 0.0, 75.0] }],
            },
        }),
    )
    .expect("the drag is accepted");
    let after = host
        .document_transforms()
        .into_iter()
        .find(|transform| transform.id == built.right_arm)
        .map(|transform| transform.rotation);
    assert!(
        after.is_none_or(|rotation| rotation.angle_between(before.1).to_degrees() < 1.0),
        "a locked limb does not move"
    );

    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 40));
    assert!(
        probe.holds("TrackMute_Right Arm") && probe.holds("TrackLock_Right Arm"),
        "every row of the rig carries both switches"
    );
    assert!(
        probe.press("TrackMute_Left Arm", 25),
        "the mute switch presses"
    );
    assert!(
        probe.press("TrackLock_Left Arm", 25),
        "and so does the lock"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn pose_copy_paste() {
    let mut project = scratch_project("anim-clipboard");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let arm_at = |time: f32| {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .track("Right Arm")
            .expect("the arm is animated")
            .sample(time)
            .expect("a pose")
    };
    let raised = arm_at(0.25);
    assert!(
        raised
            .rotation
            .angle_between(arm_at(1.4).rotation)
            .to_degrees()
            > 90.0,
        "the two ends of the clip are different poses"
    );

    let (x, y) = key_at(&probe, 0.25, 1.4);
    assert!(probe.drag("AnimationTimeline", (x, y + 10.0), (x, y + 10.0), 20));
    assert!(probe.press("AnimationMore", 20));
    assert!(probe.press("MenuEntry_copy", 25));

    assert!(probe.press("Anim_end", 20));
    assert!(probe.press("AnimationMore", 20));
    assert!(probe.press("MenuEntry_paste", 30));

    let pasted = arm_at(1.4);
    assert!(
        pasted.rotation.angle_between(raised.rotation).to_degrees() < 1.0,
        "the pose at the end is now the pose that was copied: {} degrees apart",
        pasted.rotation.angle_between(raised.rotation).to_degrees()
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn transform_input_poses_limb_in_clip() {
    use asterune_game_core::HostBridge;

    let mut project = scratch_project("anim-typed");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("bind");
    host.invoke("animation.pose", &json!({ "time": 0.0 }))
        .expect("pose");

    let stored = |host: &StudioHost| {
        let project = host.project.borrow();
        match &project
            .document()
            .arena()
            .get(built.right_arm)
            .expect("the arm is in the place")
            .component
        {
            InstanceComponent::Object(part) => (part.frame.position, part.frame.rotation),
            other => panic!("the arm is a {other:?}"),
        }
    };
    let before = stored(&host);

    let posed = host
        .invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "transform",
                    "name": "Rotation",
                    "edits": [{ "id": built.right_arm, "value": [0.0, 0.0, 60.0] }],
                },
            }),
        )
        .expect("the transform is accepted");
    let _ = posed;

    let after = stored(&host);
    assert!(
        (after.0 - before.0).length() < 1e-3 && after.1.angle_between(before.1).to_degrees() < 1.0,
        "the part in the document has not moved: a pose is not a thing that is saved"
    );

    let on_screen = host
        .document_transforms()
        .into_iter()
        .find(|transform| transform.id == built.right_arm)
        .expect("the arm is in the pushed pose");
    assert!(
        on_screen.rotation.angle_between(before.1).to_degrees() > 10.0,
        "the limb on screen is where the typed rotation put it"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "capture", "time": 0.0 }),
    )
    .expect("key the pose");
    let keyed = {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .track("Right Arm")
            .expect("the arm is animated")
            .sample(0.0)
            .expect("a pose at zero")
    };
    assert!(
        keyed
            .rotation
            .angle_between(glam::Quat::IDENTITY)
            .to_degrees()
            > 10.0,
        "the key at zero holds the pose that was typed"
    );
    assert!(stored(&host).1.angle_between(before.1).to_degrees() < 1.0);
}

#[test]
fn empty_state_builds_rig() {
    let project = scratch_project("anim-build");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(
        probe.holds("AnimationBuildRig"),
        "the empty state offers a rig in a place that has none"
    );
    assert!(probe.press("AnimationBuildRig", 40));

    let joints = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .filter(|node| node.class == ClassId::Motor6D)
            .count()
    };
    assert_eq!(joints, 22, "the mannequin has 22 joints");
    assert!(
        !probe.holds("AnimationBuildRig"),
        "with a rig in the place, the empty state stops asking for one"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn ik_drag_bends_parent_joints() {
    use asterune_game_core::HostBridge;

    let mut project = scratch_project("anim-ik");
    let (model, hand, forearm, sequence) = project
        .document_mut()
        .edit("build a jointed arm", |arena| {
            let world_root = arena
                .iter()
                .find(|node| node.class == ClassId::World)
                .expect("a blank place has a world")
                .id;
            let model = InstanceBuilder::new(
                ClassId::Object,
                "Arm",
                InstanceComponent::Object(Default::default()),
            )
            .parent(world_root)
            .build(arena);
            let mut limb = |name: &str, centre: glam::Vec3, size: glam::Vec3| {
                let body = asterune_game_core::instance::object::ObjectComponent::block(
                    asterune_game_core::instance::object::Pose::at(centre),
                    size,
                    [0.37, 0.37, 0.37, 1.0],
                );
                let id =
                    InstanceBuilder::new(ClassId::Object, name, InstanceComponent::Object(body))
                        .parent(model)
                        .build(arena);
                (id, centre)
            };
            let torso = limb(
                "Torso",
                glam::Vec3::new(0.0, 4.0, 0.0),
                glam::Vec3::new(2.0, 2.0, 1.0),
            );
            let upper = limb(
                "UpperArm",
                glam::Vec3::new(1.5, 4.3, 0.0),
                glam::Vec3::new(1.0, 1.4, 1.0),
            );
            let lower = limb(
                "LowerArm",
                glam::Vec3::new(1.5, 3.0, 0.0),
                glam::Vec3::new(1.0, 1.2, 1.0),
            );
            let hand = limb(
                "Hand",
                glam::Vec3::new(1.5, 2.2, 0.0),
                glam::Vec3::new(1.0, 0.4, 1.0),
            );
            for (name, object0, object1, pivot) in [
                ("Shoulder", torso, upper, glam::Vec3::new(1.0, 5.0, 0.0)),
                ("Elbow", upper, lower, glam::Vec3::new(1.5, 3.6, 0.0)),
                ("Wrist", lower, hand, glam::Vec3::new(1.5, 2.4, 0.0)),
            ] {
                let mut joint = JointComponent::new(JointKind::Motor6D);
                joint.object0 = Some(object0.0);
                joint.object1 = Some(object1.0);
                joint.c0_position = pivot - object0.1;
                joint.c1_position = pivot - object1.1;
                InstanceBuilder::new(ClassId::Motor6D, name, InstanceComponent::Joint(joint))
                    .parent(object0.0)
                    .build(arena);
            }
            let sequence = InstanceBuilder::new(
                ClassId::KeyframeSequence,
                "Reach",
                InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
            )
            .parent(world_root)
            .build(arena);
            Ok((model, hand.0, lower.0, sequence))
        })
        .expect("build the rig");

    let _process = asterune_engine::GpuLease::acquire();

    let host = StudioHost::new(project);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");

    let place = |host: &StudioHost, id: InstanceId| {
        host.document_transforms()
            .into_iter()
            .find(|transform| transform.id == id)
            .map(|transform| transform.rotation)
    };
    let reach = |host: &StudioHost| {
        host.invoke("animation.pose", &json!({ "time": 0.0 }))
            .expect("pose");
        let from = host
            .document_transforms()
            .into_iter()
            .find(|transform| transform.id == hand)
            .expect("the hand is in the pose")
            .position;
        host.invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "transform",
                    "name": "Position",
                    "edits": [{
                        "id": hand,
                        "value": [from.x + 1.5, from.y + 1.5, from.z + 1.0],
                    }],
                },
            }),
        )
        .expect("the drag is accepted");
        place(host, forearm).expect("the forearm is in the pose")
    };

    host.invoke("animation.pose", &json!({ "time": 0.0 }))
        .expect("pose");
    let rest = place(&host, forearm).expect("the forearm is in the pose");

    host.invoke(
        "animation.command",
        &json!({ "name": "ik", "enabled": false }),
    )
    .expect("chain solve off");
    let unsolved = reach(&host);
    assert!(
        unsolved.angle_between(rest).to_degrees() < 1.0,
        "with the solve off, the forearm is where it was"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "ik", "enabled": true, "length": 3 }),
    )
    .expect("chain solve on");
    let solved = reach(&host);
    assert!(
        solved.angle_between(rest).to_degrees() > 2.0,
        "with the solve on, the forearm is what moved: {} degrees",
        solved.angle_between(rest).to_degrees()
    );
}

#[test]
fn onion_skin_provides_adjacent_frames() {
    use asterune_game_core::HostBridge;

    let mut project = scratch_project("anim-onion");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("bind");

    host.invoke("animation.pose", &json!({ "time": 0.5 }))
        .expect("pose");
    assert!(host.document_ghosts().unwrap_or_default().is_empty());

    host.invoke(
        "animation.command",
        &json!({ "name": "onion", "frames": 2, "step": 0.1 }),
    )
    .expect("turn the onion skin on");
    host.invoke("animation.pose", &json!({ "time": 0.5 }))
        .expect("pose");

    let ghosts = host.document_ghosts().expect("the onion skin changed");
    let mut offsets: Vec<i32> = ghosts.iter().map(|ghost| ghost.offset).collect();
    offsets.sort_unstable();
    assert_eq!(
        offsets,
        vec![-2, -1, 1, 2],
        "two frames each side, and the sign says which side"
    );
    for ghost in &ghosts {
        assert!(
            !ghost.parts.is_empty(),
            "a ghost with no parts in it is a frame that draws nothing"
        );
    }
    let arm = |ghost: &asterune_game_core::DocumentGhost| {
        ghost
            .parts
            .iter()
            .find(|part| part.id == built.right_arm)
            .map(|part| part.position)
    };
    let behind = ghosts
        .iter()
        .find(|ghost| ghost.offset == -2)
        .and_then(arm)
        .expect("the arm is in the ghost");
    let ahead = ghosts
        .iter()
        .find(|ghost| ghost.offset == 2)
        .and_then(arm)
        .expect("the arm is in the ghost");
    assert!(
        (behind - ahead).length() > 0.05,
        "the two ends of the skin are two different poses"
    );

    host.invoke("animation.pose", &json!({ "time": 0.0 }))
        .expect("pose");
    assert!(
        host.document_ghosts()
            .expect("the onion skin changed")
            .iter()
            .all(|ghost| ghost.offset > 0),
        "nothing is ghosted before the start of the clip"
    );
    assert!(
        host.document_ghosts().is_none(),
        "an unchanged onion skin was handed over again"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "onion", "frames": 0 }),
    )
    .expect("turn it off");
    assert!(
        host.document_ghosts()
            .is_some_and(|ghosts| ghosts.is_empty()),
        "turning the skin off is a change to an empty skin"
    );
}

#[test]
fn animation_panel_glyphs_have_hints() {
    let mut project = scratch_project("anim-hints");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (2560, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let bubble = |probe: &ShellProbe| {
        ANIMATION_BUBBLES
            .iter()
            .flat_map(|name| probe.text_under(name))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    let quiet = |probe: &ShellProbe| !ANIMATION_BUBBLES.iter().any(|name| probe.holds(name));
    assert!(quiet(&probe), "a bubble appears only on a control");
    let rest = |probe: &mut ShellProbe, name: &str| {
        let rect = probe.rect(name).expect("the control mounted");
        assert!(
            probe.hover(name, (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0), 12),
            "hovering {name}"
        );
    };

    rest(&mut probe, "Anim_play");
    let playing = bubble(&probe);
    assert!(
        playing.contains("Play") && playing.contains("Space"),
        "the play button names itself and its key: {playing:?}"
    );
    assert!(probe.unhover("Anim_play", 8));

    rest(&mut probe, "AnimationOnionSkin");
    let off = bubble(&probe);
    assert!(
        off.contains("Onion skin") && off.contains("off"),
        "the onion skin says it is off: {off:?}"
    );
    assert!(probe.press("AnimationOnionSkin", 20));
    let on = bubble(&probe);
    assert!(
        on.contains("Onion skin") && on.contains("before and after") && !on.contains("off"),
        "and says so when it has been turned on under the pointer: {on:?}"
    );
    assert!(probe.unhover("AnimationOnionSkin", 8));

    rest(&mut probe, "TrackMute_Right Arm");
    let mute = bubble(&probe);
    assert!(
        mute.contains("Mute limb animation") && mute.contains("right-click"),
        "the mute switch explains itself and its alternate gesture: {mute:?}"
    );
    assert!(probe.unhover("TrackMute_Right Arm", 8));

    let looped = || {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .looped
    };
    let before = looped();
    assert!(
        probe.press("AnimationLoop", 20),
        "the clip bar has a loop toggle"
    );
    assert_eq!(
        !before,
        looped(),
        "pressing it changes whether the clip loops"
    );
    rest(&mut probe, "AnimationLoop");
    let loop_hint = bubble(&probe);
    assert!(
        loop_hint.contains("Loop") && loop_hint.contains(if looped() { "on" } else { "off" }),
        "and the bubble says which way: {loop_hint:?}"
    );
    assert!(probe.unhover("AnimationLoop", 8));
    assert!(probe.press("AnimationLoop", 20));
    assert_eq!(before, looped(), "and pressing it again puts it back");

    rest(&mut probe, "Track_Right Arm");
    assert!(
        quiet(&probe),
        "a row shows its own name and key count already"
    );
    rest(&mut probe, "AnimationFrameRate");
    assert!(quiet(&probe), "the frame-rate chip reads `30 fps`");
    rest(&mut probe, "AnimationFit");
    assert!(quiet(&probe), "the fit button reads `Fit`");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "manual large-clip CPU benchmark"]
fn animation_preview_benchmark() {
    use asterune_game_core::animation::{Clip, RigSkeleton, joint_transforms};
    use asterune_game_core::instance::{KeyframeComponent, PoseComponent};
    let mut project = scratch_project("anim-perf");
    let rig = rig(&mut project);
    project
        .document_mut()
        .edit("large clip", |arena| {
            for frame in 0..1200 {
                let keyframe = InstanceBuilder::new(
                    ClassId::Keyframe,
                    "Keyframe",
                    InstanceComponent::Keyframe(KeyframeComponent {
                        time: frame as f32 / 30.0,
                    }),
                )
                .parent(rig.sequence)
                .build(arena);
                let root = InstanceBuilder::new(
                    ClassId::Pose,
                    "RootPart",
                    InstanceComponent::Pose(PoseComponent::default()),
                )
                .parent(keyframe)
                .build(arena);
                let torso = InstanceBuilder::new(
                    ClassId::Pose,
                    "Torso",
                    InstanceComponent::Pose(PoseComponent::default()),
                )
                .parent(root)
                .build(arena);
                for name in ["Head", "Right Arm", "Left Arm", "Right Leg", "Left Leg"] {
                    let pose = PoseComponent {
                        rotation: glam::Quat::from_rotation_z((frame as f32 * 0.03).sin()),
                        ..PoseComponent::default()
                    };
                    InstanceBuilder::new(ClassId::Pose, name, InstanceComponent::Pose(pose))
                        .parent(torso)
                        .build(arena);
                }
            }
            Ok(())
        })
        .unwrap();
    let document = project.document();
    let session = Session::default();
    session.set_binding(Binding {
        sequence: Some(rig.sequence),
        rig: Some(rig.model),
    });
    const FRAMES: usize = 600;
    let start = std::time::Instant::now();
    for frame in 0..FRAMES {
        let clip = Clip::from_arena(document.arena(), rig.sequence).unwrap();
        let skeleton = RigSkeleton::from_arena(document.arena(), rig.model);
        let transforms = joint_transforms(&clip, frame as f32 / 60.0);
        std::hint::black_box(animation::place(
            &skeleton,
            &skeleton.pose(&transforms, None),
        ));
    }
    let rebuilding = start.elapsed();
    animation::pose(document, &session, 0.0);
    let start = std::time::Instant::now();
    for frame in 0..FRAMES {
        std::hint::black_box(animation::pose(document, &session, frame as f32 / 60.0));
    }
    let cached = start.elapsed();
    eprintln!(
        "1200 keyframes, 8400 poses, {FRAMES} frames: rebuild {:.3} ms/frame; cached {:.3} ms/frame; {:.1}x faster",
        rebuilding.as_secs_f64() * 1000.0 / FRAMES as f64,
        cached.as_secs_f64() * 1000.0 / FRAMES as f64,
        rebuilding.as_secs_f64() / cached.as_secs_f64()
    );
    session.set_onion(3, None);
    let start = std::time::Instant::now();
    for frame in 0..FRAMES {
        std::hint::black_box(animation::pose(document, &session, frame as f32 / 60.0));
    }
    eprintln!(
        "cached with maximum onion skin: {:.3} ms/frame",
        start.elapsed().as_secs_f64() * 1000.0 / FRAMES as f64
    );
    let host = StudioHost::new(project);
    host.invoke("animation.bind", &json!({ "sequence": 0, "rig": 0 }))
        .unwrap();
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false).unwrap();
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 10));
    assert!(probe.press("OpenAnimation_Wave", 10));
    let nodes = probe.elements.len();
    assert!(probe.press("Anim_play", 2));
    let renders = probe.counter("Redraw_shell");
    let start = std::time::Instant::now();
    probe.step(120);
    eprintln!(
        "dense timeline UI: {:.3} ms/frame, {nodes} visible elements; renders {:?} -> {:?}",
        start.elapsed().as_secs_f64() * 1000.0 / 120.0,
        renders,
        probe.counter("Redraw_shell")
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn animation_playback_survives_panel_remount() {
    let mut project = scratch_project("anim-live");
    let rig = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, rig);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false).unwrap();
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 30));
    let before = probe.text_under("AnimationTime");
    assert!(!before.is_empty());
    let head = probe.rect("AnimationPlayhead").unwrap();
    assert!(probe.press("Anim_play", 1));
    probe.step(8);
    assert_ne!(before, probe.text_under("AnimationTime"));
    assert_ne!(head[0], probe.rect("AnimationPlayhead").unwrap()[0]);
    let renders = probe.counter("Redraw_shell");
    probe.step(8);
    assert_eq!(
        renders,
        probe.counter("Redraw_shell"),
        "playback must not reconcile the shell"
    );
    assert!(probe.press("Anim_play", 1));
    let stopped = probe.text_under("AnimationTime");
    probe.step(8);
    assert_eq!(stopped, probe.text_under("AnimationTime"));
    assert!(probe.press("Tab_Output", 10));
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 10));
    assert!(probe.press("Anim_play", 1));
    probe.step(8);
    assert_ne!(stopped, probe.text_under("AnimationTime"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn animation_drag_previews_without_editing_until_release() {
    let mut project = scratch_project("anim-drag-commit");
    let rig = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, rig);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false).unwrap();
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20));
    assert!(probe.press("OpenAnimation_Wave", 20));
    let before = host.project.borrow().document().revision();
    let (from, y) = key_at(&probe, 0.5, 1.4);
    let (to, _) = key_at(&probe, 0.7, 1.4);
    assert!(probe.hold("AnimationTimeline", (from, y + 10.0), (to, y + 10.0), 20));
    assert_eq!(
        host.project.borrow().document().revision(),
        before,
        "pointer motion must not take undo snapshots"
    );
    assert!(probe.holds("TimelineDragTarget"));
    assert!(probe.release("AnimationTimeline", 20));
    assert_eq!(host.project.borrow().document().revision(), before + 1);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn animation_timeline_mounts_only_visible_track_rows() {
    use asterune_game_core::instance::{KeyframeComponent, PoseComponent};
    let mut project = scratch_project("anim-window");
    let rig = rig(&mut project);
    project
        .document_mut()
        .edit("many tracks", |arena| {
            let keyframe = InstanceBuilder::new(
                ClassId::Keyframe,
                "Keyframe",
                InstanceComponent::Keyframe(KeyframeComponent { time: 0.0 }),
            )
            .parent(rig.sequence)
            .build(arena);
            for index in 0..180 {
                InstanceBuilder::new(
                    ClassId::Pose,
                    format!("Extra {index:03}"),
                    InstanceComponent::Pose(PoseComponent::default()),
                )
                .parent(keyframe)
                .build(arena);
            }
            Ok(())
        })
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false).unwrap();
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20));
    assert!(probe.press("OpenAnimation_Wave", 20));
    let count = probe
        .elements
        .iter()
        .filter(|(name, _)| name.starts_with("Track_Extra"))
        .count();
    assert!(
        count > 0 && count < 30,
        "visible rows and overscan only: {count}"
    );
    assert!(!probe.holds("Track_Extra 179"));
    let grid = probe.rect("AnimationGrid").unwrap();
    probe.scroll_at((grid[0] + 40.0, grid[1] + grid[3] * 0.5), -1000.0, 20);
    assert!(
        probe.holds("Track_Extra 179"),
        "scrolling mounts the last tracks"
    );
    assert!(!probe.holds("Track_Extra 000"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
fn animation_fixture(host: &StudioHost) -> (u64, u64) {
    use asterune_game_core::instance::{
        ClassId, InstanceBuilder, InstanceComponent, JointComponent, JointKind,
        KeyframeSequenceComponent,
    };

    let mut project = host.project.borrow_mut();
    let document = project.document_mut();
    let root = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .expect("the scratch place has a world")
        .id;
    document
        .edit("fixture", move |arena| {
            let model = InstanceBuilder::new(
                ClassId::Object,
                "Dummy",
                InstanceComponent::Object(Default::default()),
            )
            .parent(root)
            .build(arena);
            let mut make_part = |name: &str, at: glam::Vec3| {
                let mut part = asterune_game_core::instance::object::ObjectComponent::block(
                    asterune_game_core::instance::object::Pose::at(at),
                    glam::Vec3::splat(1.0),
                    [0.37, 0.37, 0.37, 1.0],
                );
                part.body = Some(Box::default());
                InstanceBuilder::new(ClassId::Object, name, InstanceComponent::Object(part))
                    .parent(model)
                    .build(arena)
            };
            let torso = make_part("Torso", glam::Vec3::new(0.0, 3.0, 0.0));
            let arm = make_part("Right Arm", glam::Vec3::new(1.5, 3.0, 0.0));
            arena
                .add_builtin(
                    model,
                    asterune_game_core::instance::object::BuiltinComponent::Animator(
                        asterune_game_core::instance::object::Animator {
                            stamp: 0,
                            skeleton_root: Some(torso),
                        },
                    ),
                )
                .expect("the rig's root");
            let mut joint = JointComponent::new(JointKind::Motor6D);
            joint.object0 = Some(torso);
            joint.object1 = Some(arm);
            joint.c0_position = glam::Vec3::new(1.5, 0.0, 0.0);
            InstanceBuilder::new(
                ClassId::Motor6D,
                "RightShoulder",
                InstanceComponent::Joint(joint),
            )
            .parent(torso)
            .build(arena);
            let sequence = InstanceBuilder::new(
                ClassId::KeyframeSequence,
                "Wave",
                InstanceComponent::KeyframeSequence(KeyframeSequenceComponent::default()),
            )
            .parent(root)
            .build(arena);
            Ok((sequence, model))
        })
        .expect("the fixture builds")
}

#[test]
fn animation_bridge_reads_binds_writes() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-bridge"));
    let (sequence, model) = animation_fixture(&host);

    let idle = host
        .invoke("animation.state", &Value::Null)
        .expect("the panel can always ask");
    assert_eq!(idle["bound"], json!(false));
    assert_eq!(idle["sequences"].as_array().map(Vec::len), Some(1));
    assert_eq!(idle["rigs"][0]["id"].as_u64(), Some(model));
    assert_eq!(idle["rigs"][0]["root"], json!("Torso"));

    let state = host
        .invoke(
            "animation.bind",
            &json!({ "sequence": sequence, "rig": model }),
        )
        .expect("the editor opens the clip");
    assert_eq!(state["bound"], json!(true));
    assert_eq!(state["name"], json!("Wave"));
    let tracks = state["tracks"].as_array().expect("tracks");
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0]["name"], json!("Torso"));
    assert_eq!(tracks[0]["depth"], json!(0));
    assert_eq!(tracks[1]["name"], json!("Right Arm"));
    assert_eq!(tracks[1]["depth"], json!(1));
    assert_eq!(tracks[1]["inRig"], json!(true));
    assert!(tracks[1]["keys"].as_array().expect("keys").is_empty());

    host.invoke(
        "animation.command",
        &json!({
            "name": "key",
            "time": 0.5,
            "track": "Right Arm",
            "euler": [0.0, 45.0, 0.0],
        }),
    )
    .expect("the key lands");
    let state = host
        .invoke("animation.state", &Value::Null)
        .expect("state after the key");
    assert_eq!(state["length"].as_f64(), Some(0.5));
    let keys = state["tracks"][0]["keys"].as_array().expect("keys");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["easingStyleName"], json!("Linear"));
    assert_eq!(keys[0]["easingDirectionName"], json!("Out"));

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    let state = host
        .invoke("animation.state", &Value::Null)
        .expect("state after the undo");
    assert!(
        state["tracks"][0]["keys"]
            .as_array()
            .expect("keys")
            .is_empty()
    );
}

#[test]
fn scrub_preview_only() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-preview"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    host.invoke(
        "animation.command",
        &json!({ "name": "key", "time": 1.0, "track": "Right Arm", "euler": [0.0, 90.0, 0.0] }),
    )
    .expect("key");
    let _ = host.document_scene();

    let posed = host
        .invoke("animation.pose", &json!({ "time": 1.0 }))
        .expect("the preview poses");
    assert_eq!(posed["posed"].as_u64(), Some(2), "both limbs are placed");
    let transforms = host.document_transforms();
    assert_eq!(transforms.len(), 2);
    let arm = transforms
        .iter()
        .find(|transform| transform.id != 0 && transform.position.y > 0.0)
        .expect("a limb");
    assert!(arm.position.is_finite());

    let project = host.project.borrow();
    let arena = project.document().arena();
    let authored = arena
        .iter()
        .find(|node| node.name == "Right Arm")
        .expect("the arm");
    let InstanceComponent::Object(part) = &authored.component else {
        panic!("the arm is a part");
    };
    assert!(
        (part.frame.position - glam::Vec3::new(1.5, 3.0, 0.0)).length() < 1e-5,
        "the preview wrote into the document: {:?}",
        part.frame.position
    );
}

#[test]
fn capture_keys_moved_limbs() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-capture"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    let held = host
        .invoke(
            "animation.command",
            &json!({ "name": "capture", "time": 0.0 }),
        )
        .expect("an unmoved rig keys the pose it is standing in");
    assert_eq!(held["held"].as_bool(), Some(true));
    assert_eq!(
        held["keyed"].as_u64(),
        Some(1),
        "the fixture rig's one joint"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo the held pose");

    let arm = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Right Arm")
            .expect("the arm")
            .id
    };
    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(
            arm,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([1.5, 3.0, -1.0]),
        )
        .expect("the arm moves");

    let captured = host
        .invoke(
            "animation.command",
            &json!({ "name": "capture", "time": 0.25 }),
        )
        .expect("the pose is captured");
    assert_eq!(captured["keyed"].as_u64(), Some(1), "only the arm moved");
    assert_eq!(captured["held"].as_bool(), Some(false));
    let state = host
        .invoke("animation.state", &Value::Null)
        .expect("state after the capture");
    let keys = state["tracks"][0]["keys"].as_array().expect("keys");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["time"].as_f64(), Some(0.25));
}

#[test]
fn animation_command_error_reported() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-refusal"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    assert!(
        host.invoke(
            "animation.command",
            &json!({ "name": "key", "time": 0.0, "track": "Left Leg", "euler": [0.0, 0.0, 0.0] }),
        )
        .is_err(),
        "the bound rig has no Left Leg"
    );
    let events = host.poll();
    assert!(
        events.iter().any(|event| event["kind"] == "output"
            && event["severity"] == "error"
            && event["text"]
                .as_str()
                .is_some_and(|text| text.contains("Left Leg"))),
        "the refusal did not reach the console: {events:?}"
    );
}

#[test]
fn unbind_restores_rig() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-unbind"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    host.invoke(
        "animation.command",
        &json!({ "name": "key", "time": 1.0, "track": "Right Arm", "euler": [0.0, 90.0, 0.0] }),
    )
    .expect("key");
    let _ = host.document_scene();
    host.invoke("animation.pose", &json!({ "time": 1.0 }))
        .expect("scrub");
    let _ = host.document_transforms();

    host.invoke("animation.bind", &json!({ "sequence": 0 }))
        .expect("unbind");
    let restored = host.document_transforms();
    assert_eq!(restored.len(), 2, "the rig was put back");
    let arm = restored
        .iter()
        .find(|transform| transform.id == model + 2)
        .or_else(|| restored.iter().find(|transform| transform.position.x > 0.5));
    assert!(
        arm.is_some_and(|arm| (arm.position - glam::Vec3::new(1.5, 3.0, 0.0)).length() < 1e-4),
        "the rest pose is where the document has it: {restored:?}"
    );
}

#[test]
fn animation_panel_opens_clip_and_keys() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-panel"));
    let (_, model) = animation_fixture(&host);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );

    show_panel(&host, &mut probe, "Animation");
    assert!(
        probe.press("Tab_Animation", 20),
        "the console has an Animation tab"
    );
    assert!(
        probe.logs.is_empty(),
        "logged opening the tab: {:?}",
        probe.logs
    );
    assert!(
        probe.holds("AnimationEmptyState"),
        "an unbound editor offers what it could open"
    );
    assert!(
        probe.holds("OpenAnimation_Wave"),
        "and the place's one clip is one of them: {:?}",
        probe.logs
    );

    assert!(probe.press("OpenAnimation_Wave", 20), "the clip opens");
    assert!(
        probe.logs.is_empty(),
        "logged opening the clip: {:?}",
        probe.logs
    );
    assert!(probe.holds("AnimationTimeline"), "the timeline mounted");
    assert!(
        probe.holds("Track_Right Arm"),
        "every joint of the rig has a row, keyed or not: {:?}",
        probe.logs
    );
    let bound = host.invoke("animation.state", &Value::Null).expect("state");
    assert_eq!(bound["bound"], json!(true));
    assert_eq!(bound["rig"]["model"].as_u64(), Some(model));

    assert!(probe.press("Track_Right Arm", 20), "the row selects");
    let selection = host
        .invoke("document.selection", &Value::Null)
        .expect("selection");
    let selected = selection["ids"]
        .as_array()
        .and_then(|ids| ids.first())
        .and_then(Value::as_u64)
        .expect("something is selected");
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(selected)
            .map(|node| node.name.clone()),
        Some("Right Arm".to_owned()),
        "the row selected the limb it names"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(
            selected,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([1.5, 3.0, -1.0]),
        )
        .expect("the arm moves");
    assert!(probe.press("AnimationKeyPose", 20), "Key Pose is pressable");
    assert!(probe.logs.is_empty(), "logged keying: {:?}", probe.logs);
    let keyed = host
        .invoke("animation.state", &Value::Null)
        .expect("state after the key");
    let keys = keyed["tracks"]
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["name"] == "Right Arm"))
        .and_then(|track| track["keys"].as_array())
        .expect("the arm's keys");
    assert_eq!(keys.len(), 1, "the pose became a key: {:?}", probe.logs);

    let marker = keyed["markers"]
        .as_array()
        .and_then(|markers| markers.first())
        .and_then(|marker| marker["id"].as_u64())
        .expect("the key made a keyframe");
    host.invoke(
        "animation.command",
        &json!({ "name": "renameKeyframe", "id": marker, "label": "FootstepLeft" }),
    )
    .expect("the cue is named");
    probe.step(20);
    assert!(
        probe.holds("KeyframeCue"),
        "the named cue is labelled on the timeline: {:?}",
        probe.logs
    );

    assert!(probe.press("AnimationClose", 20), "the editor closes");
    assert!(probe.logs.is_empty(), "logged closing: {:?}", probe.logs);
    assert!(probe.holds("AnimationEmptyState"));
    assert_eq!(
        host.invoke("animation.state", &Value::Null).expect("state")["bound"],
        json!(false)
    );
}

#[test]
fn timeline_scrubs_and_drags_keys() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-timeline"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    for (time, degrees) in [(0.0, 0.0), (1.0, 90.0)] {
        host.invoke(
            "animation.command",
            &json!({ "name": "key", "time": time, "track": "Right Arm", "euler": [0.0, degrees, 0.0] }),
        )
        .expect("key");
    }
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20), "the Animation tab");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let lanes = probe
        .rect("AnimationTimeline")
        .expect("the lane grid mounted");
    let (left, top, width) = (lanes[0], lanes[1], lanes[2]);
    assert!(width > 200.0, "the lanes have room to draw in: {lanes:?}");
    let row = top + 2.0 * 21.0 + 10.0;

    let head_before = probe
        .rect("AnimationPlayhead")
        .expect("the playhead mounted");
    probe.drag(
        "AnimationTimeline",
        (left + width * 0.5, row),
        (left + width * 0.5, row),
        6,
    );
    assert!(probe.logs.is_empty(), "logged scrubbing: {:?}", probe.logs);
    let head_after = probe
        .rect("AnimationPlayhead")
        .expect("the playhead is still there");
    assert!(
        head_after[0] > head_before[0] + 20.0,
        "the playhead followed the press: {} → {}",
        head_before[0],
        head_after[0]
    );
    let _ = host.document_transforms();
    let arm = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Right Arm")
        .map(|node| match &node.component {
            InstanceComponent::Object(part) => part.frame.position,
            _ => glam::Vec3::ZERO,
        })
        .expect("the arm");
    assert!(
        (arm - glam::Vec3::new(1.5, 3.0, 0.0)).length() < 1e-5,
        "scrubbing wrote into the document: {arm:?}"
    );

    let before = host.project.borrow().document().history().len();
    let length = |host: &StudioHost| {
        host.invoke("animation.state", &Value::Null).expect("state")["length"]
            .as_f64()
            .unwrap_or_default()
    };
    assert!((length(&host) - 1.0).abs() < 1e-3);
    let span = 1.0 + 0.4;
    let at_end = left + (1.0 / span) * (width - 9.0);
    probe.drag(
        "AnimationTimeline",
        (at_end, row),
        (left + width * 0.33, row),
        6,
    );
    assert!(
        probe.logs.is_empty(),
        "logged dragging a key: {:?}",
        probe.logs
    );
    let shortened = length(&host);
    assert!(
        shortened < 0.9 && shortened > 0.1,
        "the key was retimed: the clip is now {shortened}s"
    );
    let after = host.project.borrow().document().history().len();
    assert_eq!(
        after - before,
        1,
        "a drag is one undo step however many frames it took"
    );
}

#[test]
fn animation_shortcuts_require_open_clip() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-keys"));
    let (_, _) = animation_fixture(&host);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 12, false)
        .expect("mount the Studio interface");

    let before = host.project.borrow().document().history().len();
    for key in ["KeyK", "Space", "BracketLeft", "BracketRight"] {
        probe.key(key, false, false, 6);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        host.project.borrow().document().history().len(),
        before,
        "a bare letter wrote to the document with no animation open"
    );

    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("OpenAnimation_Wave", 20);
    let arm = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Right Arm")
            .expect("the arm")
            .id
    };
    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(
            arm,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([1.5, 3.0, -1.0]),
        )
        .expect("the arm moves");
    probe.key("KeyK", false, false, 10);
    assert!(probe.logs.is_empty(), "logged keying: {:?}", probe.logs);
    let state = host.invoke("animation.state", &Value::Null).expect("state");
    let keys = state["tracks"]
        .as_array()
        .and_then(|tracks| tracks.iter().find(|track| track["name"] == "Right Arm"))
        .and_then(|track| track["keys"].as_array())
        .expect("the arm's keys");
    assert_eq!(keys.len(), 1, "K keyed the pose");

    let head = |probe: &ShellProbe| probe.rect("AnimationPlayhead").expect("the playhead")[0];
    let start = head(&probe);
    probe.key("BracketRight", false, false, 6);
    let stepped = head(&probe);
    assert!(
        stepped > start,
        "a step moved the playhead: {start} → {stepped}"
    );
    probe.key("BracketLeft", false, false, 6);
    assert!(
        (head(&probe) - start).abs() < 1.5,
        "stepping back landed where it started"
    );
    for _ in 0..4 {
        probe.key("BracketLeft", false, false, 4);
    }
    assert!(
        (head(&probe) - start).abs() < 1.5,
        "stepping back past the start stayed at the start"
    );
    assert!(probe.logs.is_empty(), "logged stepping: {:?}", probe.logs);
}

#[test]
fn open_selection_opens_animation_editor() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-open"));
    let (sequence, _) = animation_fixture(&host);
    let keyframe = {
        let mut project = host.project.borrow_mut();
        project
            .document_mut()
            .edit("a keyframe", move |arena| {
                Ok(InstanceBuilder::new(
                    ClassId::Keyframe,
                    "Keyframe",
                    InstanceComponent::Keyframe(asterune_game_core::instance::KeyframeComponent {
                        time: 0.0,
                    }),
                )
                .parent(sequence)
                .build(arena))
            })
            .expect("a keyframe")
    };
    assert_eq!(
        host.invoke("animation.sequenceOf", &json!({ "id": keyframe }))
            .expect("the question is always answerable")
            .as_u64(),
        Some(sequence)
    );
    assert_eq!(
        host.invoke("animation.sequenceOf", &json!({ "id": 1 }))
            .expect("still answerable"),
        Value::Null
    );

    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 12, false)
        .expect("mount the Studio interface");
    host.invoke("document.select", &json!({ "ids": [keyframe] }))
        .expect("select the keyframe");
    probe.step(10);
    probe.key("Enter", false, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("AnimationTimeline"),
        "Enter opened the animation editor: {:?}",
        probe.logs
    );
    assert_eq!(
        host.invoke("animation.state", &Value::Null).expect("state")["sequence"].as_u64(),
        Some(sequence)
    );
}

#[test]
fn keyframe_name_separate_from_command_name() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-keys-collide"));
    let (sequence, model) = animation_fixture(&host);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": model }),
    )
    .expect("bind");
    host.invoke(
        "animation.command",
        &json!({ "name": "addKeyframe", "time": 0.5, "label": "FootstepLeft" }),
    )
    .expect("a named keyframe");
    let markers = |host: &StudioHost| {
        host.invoke("animation.state", &Value::Null).expect("state")["markers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    assert_eq!(markers(&host)[0]["name"], json!("FootstepLeft"));

    host.invoke(
        "animation.command",
        &json!({ "name": "addKeyframe", "time": 1.0 }),
    )
    .expect("an unnamed keyframe");
    let after = markers(&host);
    assert_eq!(after.len(), 2);
    assert_eq!(after[1]["name"], json!("Keyframe"));

    let id = after[1]["id"].as_u64().expect("its id");
    host.invoke(
        "animation.command",
        &json!({ "name": "renameKeyframe", "id": id, "label": "FootstepRight" }),
    )
    .expect("the rename lands");
    assert_eq!(markers(&host)[1]["name"], json!("FootstepRight"));
}

#[test]
fn rig_choice_for_multiple_rigs() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("animation-rigs"));
    let (_, first) = animation_fixture(&host);
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("OpenAnimation_Wave", 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        host.invoke("animation.state", &Value::Null).expect("state")["rig"]["model"].as_u64(),
        Some(first)
    );
    assert!(
        probe
            .text_under("AnimationRig")
            .iter()
            .any(|line| line == "Dummy"),
        "the bar names the rig: {:?}",
        probe.text_under("AnimationRig")
    );
    probe.press("AnimationRig", 20);
    assert!(
        !probe.holds(&format!("MenuEntry_rig-{first}")),
        "and offers no list to choose from"
    );
    assert!(probe.press("AnimationClose", 20), "close");

    let second = host
        .project
        .borrow_mut()
        .document_mut()
        .duplicate(first)
        .expect("a second rig");
    probe.step(10);
    assert!(
        probe.press("OpenAnimation_Wave", 20),
        "the clip opens again"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.press("AnimationRig", 20),
        "two rigs is a choice, so the chip opens a list of them"
    );
    assert!(
        probe.holds(&format!("MenuEntry_rig-{second}")),
        "and the second rig is in it"
    );
    let rigs = host.invoke("animation.state", &Value::Null).expect("state")["rigs"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert_eq!(rigs.len(), 2);
    assert!(
        rigs.iter().any(|rig| rig["id"].as_u64() == Some(second)),
        "the duplicate is a rig too"
    );
}

#[test]
fn timeline_rejects_invalid_time_or_pose_before_edit() {
    let mut project = scratch_project("animation-invalid-requests");
    let rig = rig(&mut project);
    let host = StudioHost::new(project);
    host.invoke(
        "animation.bind",
        &json!({ "sequence":rig.sequence, "rig":rig.model }),
    )
    .unwrap();
    let before = host.project.borrow().document().to_astx().unwrap();
    let revision = host.project.borrow().document().revision();
    let history = host.project.borrow().document().history().len();
    for payload in [
        json!({ "name":"rename", "label":"Must not rename", "at":1e100 }),
        json!({ "name":"key", "time":0, "track":"Right Arm", "position":[0,1e100,0], "rotation":[0,0,0,1] }),
        json!({ "name":"keyMany", "time":0, "keys":[{ "track":"Right Arm", "rotation":[0,0,0,1] },{ "track":"Head", "rotation":[0,0,1e100,1] }] }),
    ] {
        assert!(
            host.invoke("animation.command", &payload).is_err(),
            "{payload}"
        );
        assert_eq!(host.project.borrow().document().to_astx().unwrap(), before);
        assert_eq!(host.project.borrow().document().revision(), revision);
        assert_eq!(host.project.borrow().document().history().len(), history);
    }
}

#[test]
fn creating_clip_is_one_undo_step() {
    let host = StudioHost::new(scratch_project("animation-create-undo"));
    let before = host.project.borrow().document().history().len();
    let answer = host
        .invoke(
            "animation.command",
            &json!({ "command": { "name":"create", "label":"Fresh" } }),
        )
        .unwrap();
    assert_eq!(answer["kind"], "created");
    let sequence = answer["sequence"].as_u64().unwrap();
    assert_eq!(host.project.borrow().document().history().len(), before + 1);
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(sequence)
            .unwrap()
            .name,
        "Fresh"
    );
    assert!(host.project.borrow_mut().document_mut().undo().unwrap());
    assert!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(sequence)
            .is_none()
    );
    assert!(host.project.borrow_mut().document_mut().redo().unwrap());
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(sequence)
            .unwrap()
            .name,
        "Fresh"
    );
}

#[test]
fn document_replacement_resets_timeline_with_reused_ids() {
    let mut project = scratch_project("animation-document-identity");
    let rig = rig(&mut project);
    let host = StudioHost::new(project);
    host.invoke(
        "animation.bind",
        &json!({ "sequence":rig.sequence, "rig":rig.model }),
    )
    .unwrap();
    host.invoke(
        "animation.command",
        &json!({ "name":"addKeyframe", "time":1 }),
    )
    .unwrap();
    host.invoke("animation.command", &json!({ "name":"onion", "frames":1 }))
        .unwrap();
    host.invoke(
        "animation.command",
        &json!({ "name":"lock", "track":"Right Arm", "value":true }),
    )
    .unwrap();
    host.invoke(
        "animation.command",
        &json!({ "name":"mute", "track":"Head", "value":true }),
    )
    .unwrap();
    host.invoke("animation.pose", &json!({ "time":0.5 }))
        .unwrap();
    assert!(host.animation.staged(rig.right_arm).is_some());
    assert!(host.animation.is_locked("Right Arm") && host.animation.is_muted("Head"));
    assert!(!host.document_ghosts().unwrap().is_empty());
    let (bytes, ids) = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        (
            asterune_game_core::serialize::save_astx(arena).unwrap(),
            asterune_game_core::serialize::instance_ids(arena),
        )
    };
    let replacement = crate::StudioDocument::from_arena(
        asterune_game_core::serialize::load_astx_numbered(&bytes, &ids).unwrap(),
    )
    .unwrap();
    assert_eq!(
        replacement.arena().get(rig.sequence).unwrap().class,
        ClassId::KeyframeSequence
    );
    assert_eq!(
        replacement.arena().get(rig.model).unwrap().class,
        ClassId::Object
    );
    *host.project.borrow_mut().document_mut() = replacement;
    let state = host.invoke("animation.state", &json!({})).unwrap();
    assert_eq!(state["bound"], false);
    assert!(host.animation.binding().sequence.is_none() && host.animation.binding().rig.is_none());
    assert!(host.animation.staged(rig.right_arm).is_none());
    assert!(!host.animation.is_locked("Right Arm") && !host.animation.is_muted("Head"));
    assert!(!host.animation.posed());
    assert!(host.document_ghosts().unwrap().is_empty());
}

#[test]
fn animation_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(include_str!("animation_feature.astra"), "animation_feature");
}

#[test]
fn motion_paths_trace_selected_parts_and_become_curves() {
    use asterune_game_core::HostBridge;

    let mut project = scratch_project("anim-paths");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    host.invoke(
        "animation.bind",
        &json!({ "sequence": built.sequence, "rig": built.model }),
    )
    .expect("bind");
    host.invoke("document.select", &json!({ "ids": [built.right_arm] }))
        .expect("select");
    host.invoke("animation.pose", &json!({ "time": 0.5 }))
        .expect("pose");
    assert!(
        host.document_paths().unwrap_or_default().is_empty(),
        "none until shown"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "paths", "shown": true }),
    )
    .expect("show paths");
    host.invoke("animation.pose", &json!({ "time": 0.5 }))
        .expect("pose");
    let paths = host.document_paths().expect("the paths changed");
    assert_eq!(paths.len(), 1, "the selected arm's");
    let path = &paths[0];
    assert_eq!(path.id, built.right_arm);
    assert!(
        path.points.len() > 10,
        "a point a frame: {}",
        path.points.len()
    );
    let spread = path.points.iter().fold(0.0_f32, |most, point| {
        most.max(point.distance(path.points[0]))
    });
    assert!(
        spread > 0.05,
        "the arm waves, so its path goes somewhere: {spread}"
    );
    assert!(
        path.now > 0 && path.now < path.points.len() - 1,
        "0.5 s is inside the clip: {}",
        path.now
    );

    let left_arm = host
        .project
        .borrow()
        .document()
        .arena()
        .find_first_child(built.model, "Left Arm", true)
        .expect("a left arm");
    host.invoke(
        "document.select",
        &json!({ "ids": [built.right_arm, left_arm] }),
    )
    .expect("select both arms");
    let both = host.document_paths().expect("a new selection traces again");
    assert_eq!(
        both.iter().map(|path| path.id).collect::<Vec<_>>(),
        vec![built.right_arm, left_arm]
    );
    assert!(host.document_paths().is_none(), "and only once");

    let answer = host
        .invoke("animation.command", &json!({ "name": "pathToCurve" }))
        .expect("path to curve");
    let curve = answer["curve"].as_u64().expect("the curve's id");
    let shape = host
        .project
        .borrow()
        .document()
        .curve(curve)
        .expect("a Curve");
    assert_eq!(
        shape.points[0].position, path.points[0],
        "it starts where the path does"
    );
    assert_eq!(
        shape.points.last().unwrap().position,
        *path.points.last().unwrap(),
        "and ends where it does"
    );

    host.invoke(
        "animation.command",
        &json!({ "name": "paths", "shown": false }),
    )
    .expect("hide paths");
    assert_eq!(host.document_paths(), Some(Vec::new()), "hidden");
}

#[test]
fn inspector_edits_selected_keyframe_inline() {
    let mut project = scratch_project("anim-key-inspector");
    let built = rig(&mut project);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    wave(&host, built);
    let mut probe = shell::probe(&config(), Rc::clone(&host) as _, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 30));
    assert!(probe.press("OpenAnimation_Wave", 40));

    let (x, y) = key_at(&probe, 0.25, 1.4);
    assert!(probe.drag("AnimationTimeline", (x, y + 10.0), (x, y + 10.0), 25));
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("WaveUp"),
        "choosing a keyframe focuses it"
    );
    let said = probe.text_under("PropertiesPanel");
    let arm = said
        .iter()
        .position(|text| text == "Right Arm")
        .unwrap_or_else(|| panic!("its poses, by track: {said:?}"));
    assert_eq!(
        said[arm - 1],
        "155.0° about Z",
        "the arm's pose is the turn it was keyed with"
    );

    assert!(
        probe.submit("Field_Weight", "1/4", 25),
        "its weight row takes a value"
    );
    let weights: Vec<f32> = {
        let project = host.project.borrow();
        asterune_game_core::animation::Clip::from_arena(project.document().arena(), built.sequence)
            .expect("the clip reads")
            .tracks
            .iter()
            .flat_map(|track| track.keys.iter())
            .filter(|key| (key.time - 0.25).abs() < 0.01)
            .map(|key| key.sample.weight)
            .collect()
    };
    assert!(
        !weights.is_empty() && weights.iter().all(|weight| (weight - 0.25).abs() < 1e-3),
        "every pose on that keyframe takes it: {weights:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
