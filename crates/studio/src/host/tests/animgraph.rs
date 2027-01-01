use std::rc::Rc;

use crate::document::animation::RigTemplate;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_engine::{HostBridge, shell};
use asterune_game_core::instance::model_import::IMPORTED_ROOT;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceId};
use asterune_mesh_import::plan;
use serde_json::{Value, json};

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::{StudioProject, test_support};

pub(super) fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Graphs")
}

pub(super) fn with_rig(tag: &str) -> (Rc<StudioHost>, InstanceId) {
    let mut project = scratch_project(tag);
    let built = project
        .document_mut()
        .build_rig(RigTemplate::Body, glam::Vec3::ZERO, None)
        .expect("build the mannequin");
    (StudioHost::new(project), built.model)
}

fn call(host: &StudioHost, method: &str, payload: Value) -> Value {
    host.invoke(method, &payload)
        .unwrap_or_else(|error| panic!("{method} {payload} failed: {error}"))
}

fn edit(host: &StudioHost, payload: Value) -> Value {
    call(host, "animgraph.edit", json!({ "edit": payload }))
}

fn graph_of(host: &StudioHost) -> Value {
    call(host, "animgraph.state", json!({}))["graph"].clone()
}

fn states(graph: &Value, layer: usize) -> Vec<String> {
    graph["layers"][layer]["machine"]["states"]
        .as_array()
        .map(|states| {
            states
                .iter()
                .filter_map(|state| state["name"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn locomotion_template_creates_complete_graph() {
    let (host, _) = with_rig("graph-template");
    let model = call(
        &host,
        "animgraph.create",
        json!({ "template": "locomotion" }),
    );
    assert_eq!(model["name"], "Locomotion");
    let graph = &model["graph"];
    assert_eq!(graph["layers"].as_array().map(Vec::len), Some(2));
    assert_eq!(states(graph, 0), vec!["Idle", "Move", "Jump", "Fall"]);
    let clips: Vec<&str> = model["clips"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|clip| clip["name"].as_str())
        .collect();
    assert_eq!(clips, vec!["Idle", "Walk", "Run", "Jump", "Fall", "Wave"]);
    assert!(
        model["clips"][1]["length"].as_f64().unwrap() > 0.1,
        "the copied Walk has keys"
    );
    let errors: Vec<&Value> = model["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|issue| issue["error"] == true)
        .collect();
    assert!(
        errors.is_empty(),
        "a fresh template has no errors: {errors:?}"
    );
    assert_eq!(model["graphs"].as_array().map(Vec::len), Some(1));
    assert!(
        model["rig"].is_u64(),
        "the place's rig is picked for previews"
    );
    assert_eq!(model["joints"].as_array().map(Vec::len), Some(22));
}

#[test]
fn panel_graph_edit_is_single_undo_step() {
    let (host, _) = with_rig("graph-edits");
    call(&host, "animgraph.create", json!({ "template": "blank" }));
    edit(
        &host,
        json!({ "op": "addParameter", "kind": "float", "name": "Speed" }),
    );
    edit(
        &host,
        json!({ "op": "addParameter", "kind": "trigger", "name": "Jump" }),
    );
    let idle = edit(
        &host,
        json!({ "op": "addState", "layer": "Base", "name": "Idle", "motion": { "kind": "empty" } }),
    );
    assert_eq!(idle["name"], "Idle");
    edit(
        &host,
        json!({ "op": "addState", "layer": "Base", "name": "Walk" }),
    );
    let added = edit(
        &host,
        json!({ "op": "addTransition", "layer": "Base", "from": "Idle", "to": "Walk" }),
    );
    let index = added["index"].as_u64().unwrap();
    edit(
        &host,
        json!({ "op": "addCondition", "layer": "Base", "index": index, "param": "Speed" }),
    );
    edit(
        &host,
        json!({ "op": "setCondition", "layer": "Base", "index": index, "condition": 0, "test": "greater", "value": 0.5 }),
    );
    edit(
        &host,
        json!({ "op": "setTransition", "layer": "Base", "index": index, "exitTime": null, "duration": 0.35 }),
    );
    let graph = graph_of(&host);
    let transition = &graph["layers"][0]["machine"]["transitions"][0];
    assert_eq!(transition["conditions"][0]["param"], "Speed");
    assert_eq!(transition["conditions"][0]["op"], "greater");
    assert!(
        transition.get("exitTime").is_none(),
        "exit time cleared: {transition}"
    );
    assert!((transition["duration"].as_f64().unwrap() - 0.35).abs() < 1e-4);

    edit(
        &host,
        json!({ "op": "renameState", "layer": "Base", "name": "Walk", "to": "Stroll" }),
    );
    edit(
        &host,
        json!({ "op": "renameParameter", "name": "Speed", "to": "Pace" }),
    );
    let graph = graph_of(&host);
    assert_eq!(
        graph["layers"][0]["machine"]["transitions"][0]["to"],
        "Stroll"
    );
    assert_eq!(
        graph["layers"][0]["machine"]["transitions"][0]["conditions"][0]["param"],
        "Pace"
    );

    edit(
        &host,
        json!({ "op": "moveStates", "layer": "Base", "moves": [{ "name": "Idle", "at": [10, 10] }] }),
    );
    edit(
        &host,
        json!({ "op": "moveStates", "layer": "Base", "moves": [{ "name": "Idle", "at": [40, 60] }] }),
    );
    call(
        &host,
        "document.command",
        json!({ "command": { "command": "undo" } }),
    );
    let graph = graph_of(&host);
    assert_eq!(
        graph["layers"][0]["machine"]["states"][0]["at"],
        json!([0.0, 0.0]),
        "one undo takes the whole drag back"
    );
    call(
        &host,
        "document.command",
        json!({ "command": { "command": "undo" } }),
    );
    assert_eq!(graph_of(&host)["parameters"][0]["name"], "Speed");

    edit(
        &host,
        json!({ "op": "addState", "layer": "Base", "name": "Move", "motion": { "kind": "blend1d", "param": "Speed", "points": [] } }),
    );
    edit(
        &host,
        json!({ "op": "addPoint", "path": { "layer": "Base", "state": "Move", "steps": [] }, "at": [0], "clip": "Idle" }),
    );
    edit(
        &host,
        json!({ "op": "addPoint", "path": { "layer": "Base", "state": "Move", "steps": [] }, "at": [8], "clip": "Walk" }),
    );
    let field = call(
        &host,
        "animgraph.blendField",
        json!({ "layer": "Base", "state": "Move", "path": [], "cells": 8 }),
    );
    assert_eq!(field["kind"], "blend1d");
    assert_eq!(field["lanes"].as_array().map(Vec::len), Some(8));
    edit(
        &host,
        json!({ "op": "setMotionKind", "path": { "layer": "Base", "state": "Move", "steps": [] }, "kind": "blend2d" }),
    );
    let graph = graph_of(&host);
    let motion = &graph["layers"][0]["machine"]["states"][2]["motion"];
    assert_eq!(motion["kind"], "blend2d");
    assert_eq!(
        motion["points"].as_array().map(Vec::len),
        Some(2),
        "the clips carry over: {motion}"
    );

    let refused = host.invoke(
        "animgraph.edit",
        &json!({ "edit": { "op": "renameState", "layer": "Base", "name": "Idle", "to": "Move" } }),
    );
    assert!(
        refused
            .unwrap_err()
            .message
            .contains("already a state called Move")
    );
}

#[test]
fn preview_runs_graph_on_rig() {
    let (host, rig) = with_rig("graph-preview");
    call(
        &host,
        "animgraph.create",
        json!({ "template": "locomotion" }),
    );
    let debug = call(
        &host,
        "animgraph.preview",
        json!({ "action": "start", "rig": rig }),
    );
    assert_eq!(debug["layers"][0]["current"]["state"], "Idle");
    assert!(
        !host.document_transforms().is_empty(),
        "the rig is posed in the viewport"
    );
    call(
        &host,
        "animgraph.preview",
        json!({ "action": "set", "name": "Speed", "value": 10 }),
    );
    let mut debug = Value::Null;
    for _ in 0..30 {
        debug = call(
            &host,
            "animgraph.preview",
            json!({ "action": "step", "dt": 1.0 / 30.0 }),
        );
    }
    assert_eq!(debug["layers"][0]["current"]["state"], "Move");
    let leaves = debug["layers"][0]["current"]["leaves"].as_array().unwrap();
    assert_eq!(
        leaves.len(),
        2,
        "Speed 10 sits between Walk and Run: {leaves:?}"
    );
    assert!(
        debug["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["to"] == "Move")
    );
    call(
        &host,
        "animgraph.preview",
        json!({ "action": "fire", "name": "Wave" }),
    );
    for _ in 0..4 {
        debug = call(
            &host,
            "animgraph.preview",
            json!({ "action": "step", "dt": 1.0 / 30.0 }),
        );
    }
    assert_eq!(debug["layers"][1]["current"]["state"], "Wave");
    let posed = call(&host, "animation.pose", json!({ "time": 0.5 }));
    assert_eq!(posed["posed"], 0);
    call(&host, "animgraph.preview", json!({ "action": "stop" }));
    assert_eq!(
        call(&host, "animgraph.state", json!({}))["preview"],
        Value::Null
    );
}

#[test]
fn rig_presets_add_controls_that_work_in_preview() {
    let (host, rig) = with_rig("rig-controls");
    let state = call(&host, "rig.state", json!({ "id": rig }));
    assert_eq!(state["rig"]["id"].as_u64(), Some(rig));
    assert_eq!(state["rig"]["human"], true);
    assert_eq!(state["rig"]["joints"].as_array().map(Vec::len), Some(22));
    let added = call(
        &host,
        "rig.addControl",
        json!({ "rig": rig, "preset": "rightArm" }),
    );
    let control = added.as_u64().unwrap();
    call(
        &host,
        "rig.addControl",
        json!({ "rig": rig, "preset": "head" }),
    );
    let state = call(&host, "rig.state", json!({ "id": control }));
    let controls = state["rig"]["controls"].as_array().unwrap();
    assert_eq!(controls.len(), 2);
    assert_eq!(controls[0]["class"], "IKControl");
    assert!(
        controls[0]["detail"]
            .as_str()
            .unwrap()
            .contains("RightLowerArm"),
        "{}",
        controls[0]["detail"]
    );
    assert!(controls[0]["problem"].is_null());
    {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let InstanceComponent::RigControl(ik) = &arena.get(control).unwrap().component else {
            panic!("an IKControl");
        };
        let target = ik.target.expect("the preset makes a target to drag");
        assert_eq!(arena.get(target).unwrap().class, ClassId::Object);
        assert_eq!(ik.chain_length, 2, "the elbow bends");
    }
    call(&host, "rig.preview", json!({ "rig": rig, "on": true }));
    host.document_transforms();
    call(&host, "rig.tick", json!({ "dt": 1.0 / 60.0 }));
    assert!(!host.document_transforms().is_empty());
    call(
        &host,
        "rig.setControl",
        json!({ "id": control, "enabled": false }),
    );
    let state = call(&host, "rig.state", json!({ "id": rig }));
    assert_eq!(state["rig"]["controls"][0]["enabled"], false);
    call(&host, "rig.preview", json!({ "rig": rig, "on": false }));
}

#[test]
fn retarget_profiles_map_and_edit() {
    let (host, rig) = with_rig("rig-retarget");
    let template = json!({ "kind": "template", "name": "Body" });
    let made = call(
        &host,
        "rig.createProfile",
        json!({ "rig": rig, "source": template }),
    );
    let profile = made.as_u64().unwrap();
    let state = call(&host, "rig.state", json!({ "id": rig }));
    assert_eq!(state["rig"]["profile"]["mapped"], 22);
    assert_eq!(state["rig"]["profile"]["source"]["name"], "Body");
    assert!(state["rig"]["profile"]["facingYaw"].as_f64().unwrap().abs() < 0.1);
    call(
        &host,
        "rig.retarget",
        json!({ "id": profile, "edit": { "op": "map", "target": "Head", "source": "" } }),
    );
    let state = call(&host, "rig.state", json!({ "id": rig }));
    assert_eq!(state["rig"]["profile"]["mapped"], 21);
    call(
        &host,
        "rig.retarget",
        json!({ "id": profile, "edit": { "op": "facing", "yaw": 90 } }),
    );
    let state = call(&host, "rig.state", json!({ "id": rig }));
    assert!((state["rig"]["profile"]["facingYaw"].as_f64().unwrap() - 90.0).abs() < 0.1);
    call(
        &host,
        "rig.retarget",
        json!({ "id": profile, "edit": { "op": "autoMap" } }),
    );
    assert_eq!(
        call(&host, "rig.state", json!({ "id": rig }))["rig"]["profile"]["mapped"],
        22
    );
    let refused = host.invoke(
        "rig.createProfile",
        &json!({ "rig": rig, "source": template }),
    );
    assert!(refused.unwrap_err().message.contains("already has"));
}

fn shell_config() -> ShellConfig {
    ShellConfig {
        title: "Studio animation graph test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str, capture: bool, size: (u32, u32)) -> (Rc<StudioHost>, InstanceId, ShellProbe) {
    let (host, rig) = with_rig(tag);
    let probe = shell::probe(&shell_config(), Rc::clone(&host) as _, size, 12, capture)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, rig, probe)
}

#[test]
fn graph_and_rig_panes_open_without_errors() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, rig, mut probe) = mount("graph-panes", false, (1600, 900));
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.press("AnimationView_graph", 20);
    assert!(
        probe.rect("AnimGraphPanel").is_some(),
        "the graph pane is on show"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    probe.press("GraphNew_locomotion", 30);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.rect("GraphState_Move").is_some(),
        "the template's states are drawn"
    );
    assert!(probe.rect("GraphPaint").is_some());
    probe.press("GraphPreview", 30);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let toolbar = probe.text_under("GraphToolbar");
    assert!(
        toolbar.iter().any(|text| text == "Live"),
        "the preview button shows it is live: {toolbar:?}"
    );
    // The canvas measures itself during the panel's first render; the redraw
    // that follows must not leave a stale second toolbar behind.
    for name in ["GraphToolbar", "GraphPreview", "GraphPaint"] {
        let count = probe
            .elements
            .iter()
            .filter(|(element, _)| element == name)
            .count();
        assert_eq!(count, 1, "one {name} on screen");
    }
    host.invoke("document.select", &json!({ "ids": [rig] }))
        .expect("select the rig");
    show_panel(&host, &mut probe, "Rig");
    probe.press("Tab_Rig", 20);
    assert!(probe.rect("RigPanel").is_some(), "the rig pane is on show");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn animgraph_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the animation graph captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, rig, mut probe) = mount("graph-capture", true, (1600, 900));
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
        assert!(probe.logs.is_empty(), "{name} logged: {:?}", probe.logs);
    };
    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    probe.press("MenuEntry_dock-preset-animation", 40);
    shoot(&mut probe, "animgraph-00-unopened.png");
    probe.press("Tab_Animate", 10);
    shoot(&mut probe, "animgraph-01-ribbon.png");
    probe.press("GraphNew_locomotion", 30);
    shoot(&mut probe, "animgraph-02-locomotion.png");
    if let Some(jump) = probe.rect("GraphState_Jump") {
        probe.mouse_move((jump[0] + jump[2] * 0.5, jump[1] + jump[3] * 0.5), 20);
        shoot(&mut probe, "animgraph-02b-hover.png");
        probe.mouse_move((800.0, 20.0), 6);
    }
    let card = probe.rect("GraphState_Move").expect("the Move state");
    probe.mouse_down((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 2);
    probe.mouse_up(8);
    shoot(&mut probe, "animgraph-03-state.png");
    if probe.press("StateOut_1", 10) {
        shoot(&mut probe, "animgraph-03b-transition.png");
    }
    if probe.press("ParamRow_Speed", 10) {
        shoot(&mut probe, "animgraph-03c-parameter.png");
    }
    probe.mouse_down((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 2);
    probe.mouse_up(8);
    probe.press("GraphPreview", 30);
    host.invoke(
        "animgraph.preview",
        &json!({ "action": "set", "name": "Speed", "value": 6.0 }),
    )
    .ok();
    probe.step(40);
    shoot(&mut probe, "animgraph-04-preview.png");
    if probe.press("AnimationView_clip", 20) {
        shoot(&mut probe, "animgraph-04b-live-from-clip.png");
        probe.press("AnimationView_graph", 20);
    }
    if probe.press("OpenBlend", 20) {
        shoot(&mut probe, "animgraph-05-blend.png");
        probe.press("BlendBack", 10);
    }
    let edit = |payload: serde_json::Value| {
        host.invoke("animgraph.edit", &json!({ "edit": payload }))
            .unwrap_or_else(|error| panic!("{payload}: {error}"));
    };
    edit(json!({ "op": "addParameter", "kind": "float", "name": "Strafe" }));
    edit(
        json!({ "op": "setMotionKind", "path": { "layer": "Base", "state": "Move", "steps": [] }, "kind": "blend2d" }),
    );
    for (clip, at) in [
        ("Idle", [0.0, 0.0]),
        ("Walk", [0.0, 4.0]),
        ("Run", [0.0, 8.0]),
        ("Walk", [-4.0, 0.0]),
        ("Walk", [4.0, 0.0]),
    ] {
        edit(
            json!({ "op": "addPoint", "path": { "layer": "Base", "state": "Move", "steps": [] }, "clip": clip, "at": at }),
        );
    }
    edit(
        json!({ "op": "setMotionField", "path": { "layer": "Base", "state": "Move", "steps": [] }, "field": { "kind": "x", "value": "Strafe" } }),
    );
    edit(
        json!({ "op": "setMotionField", "path": { "layer": "Base", "state": "Move", "steps": [] }, "field": { "kind": "y", "value": "Speed" } }),
    );
    probe.step(10);
    if probe.press("OpenBlend", 20) {
        shoot(&mut probe, "animgraph-05b-blend2d.png");
        probe.press("BlendBack", 10);
    }
    probe.press("Layer_UpperBody", 10);
    shoot(&mut probe, "animgraph-06-layer.png");
    host.invoke("document.select", &json!({ "ids": [rig] }))
        .expect("select the rig");
    show_panel(&host, &mut probe, "Rig");
    probe.press("Tab_Rig", 20);
    shoot(&mut probe, "animgraph-07-rig.png");
    for preset in ["head", "rightArm"] {
        host.invoke("rig.addControl", &json!({ "rig": rig, "preset": preset }))
            .ok();
    }
    probe.step(10);
    shoot(&mut probe, "animgraph-08-rig-controls.png");
    if probe.press("RigTab_retarget", 10) {
        shoot(&mut probe, "animgraph-10-retarget.png");
        if probe.press("RigRetargetBody", 20) {
            shoot(&mut probe, "animgraph-11-retarget-mapped.png");
        }
    }
    if probe.press("RigTab_skeleton", 10) {
        shoot(&mut probe, "animgraph-12-skeleton.png");
    }
    probe.press("GraphPreview", 20);
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20));
    probe.press("Layer_Base", 10);
    if let Some(jump) = probe.rect("GraphState_Jump") {
        probe.mouse_down((jump[0] + jump[2] * 0.5, jump[1] + jump[3] * 0.5), 2);
        probe.mouse_up(8);
        shoot(&mut probe, "animgraph-15-edit-clip.png");
        if probe.press("StateEditClip", 20) {
            shoot(&mut probe, "animgraph-16-clip-from-graph.png");
            probe.press("AnimationClose", 10);
        }
    }
    assert!(probe.press("AnimationView_clip", 20));
    shoot(&mut probe, "animgraph-17-library.png");
    assert!(probe.press("OpenAnimation_Walk", 30));
    shoot(&mut probe, "animgraph-18-walk-plays.png");
    if probe.press("AnimationPlays", 10) {
        shoot(&mut probe, "animgraph-19-plays-menu.png");
        probe.key("Escape", false, false, 6);
    }
    for (time, name, value) in [
        (0.0, "Footstep", "left"),
        (0.33, "Footstep", "right"),
        (0.5, "Swish", ""),
    ] {
        host.invoke(
            "animation.command",
            &json!({ "name": "addEvent", "time": time, "label": name, "value": value }),
        )
        .expect("add an event");
    }
    probe.step(10);
    shoot(&mut probe, "animgraph-09-events.png");
    if probe.press("AnimationAddEvent", 20) {
        shoot(&mut probe, "animgraph-13-event-dialog.png");
        probe.press("EventSuggest_Hit", 10);
        shoot(&mut probe, "animgraph-14-event-suggested.png");
        probe.press("EventCancel", 10);
    }
}

#[test]
fn preview_poses_rig_like_clip_editor() {
    use asterune_game_core::animation::{Clip, RigSkeleton, joint_transforms};
    let (host, rig) = with_rig("graph-pose-parity");
    let made = call(
        &host,
        "animgraph.create",
        json!({ "template": "locomotion" }),
    );
    let graph = made["open"].as_u64().expect("the graph is open");
    call(
        &host,
        "animgraph.preview",
        json!({ "action": "start", "rig": rig }),
    );
    let posed: std::collections::BTreeMap<InstanceId, (glam::Vec3, glam::Quat)> = host
        .document_transforms()
        .into_iter()
        .map(|transform| (transform.id, (transform.position, transform.rotation)))
        .collect();
    let project = host.project.borrow();
    let arena = project.document().arena();
    let sequence = arena
        .descendants(graph)
        .into_iter()
        .find(|id| {
            arena.get(*id).is_some_and(|node| {
                node.class == ClassId::KeyframeSequence
                    && (node.name == "Idle"
                        || node
                            .parent
                            .and_then(|up| arena.get(up))
                            .is_some_and(|up| up.name == "Idle"))
            })
        })
        .expect("the graph holds an Idle clip");
    let clip = Clip::from_arena(arena, sequence).expect("the Idle clip reads");
    let skeleton = RigSkeleton::from_arena(arena, rig);
    let expected = skeleton.pose(&joint_transforms(&clip, 0.0), None);
    assert!(!expected.is_empty());
    for (id, position, rotation) in expected {
        let Some((at, turn)) = posed.get(&id) else {
            continue;
        };
        let name = arena
            .get(id)
            .map(|node| node.name.clone())
            .unwrap_or_default();
        assert!(
            at.distance(position) < 1e-3,
            "{name}: graph {at} vs clip editor {position}"
        );
        assert!(
            turn.dot(rotation).abs() > 0.9999,
            "{name}: graph {turn} vs clip editor {rotation}"
        );
    }
}

#[test]
#[ignore]
fn imported_clip_capture() {
    let (Some(file), Some(dir)) = (asterune_env::GLB.os(), asterune_env::CAPTURE.os()) else {
        eprintln!("set ASTERUNE_GLB=<rigged, animated glb> and ASTERUNE_CAPTURE=<dir>");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let scene =
        asterune_mesh_import::read_path(std::path::Path::new(&file)).expect("the file reads");
    let options = asterune_mesh_import::ImportOptions {
        fit: Some(6.0),
        ..Default::default()
    };
    let plan = plan::plan(&scene, &options).expect("the file plans");
    assert!(!plan.clips.is_empty(), "the file has animations");
    let mut project = scratch_project("imported-clip");
    let world_root = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id);
    let imported = project
        .document_mut()
        .import_model(
            &plan,
            world_root,
            asterune_game_core::instance::object::Pose::at(glam::Vec3::new(0.0, 4.0, 0.0)),
        )
        .expect("imports");
    let host = StudioHost::new(project);
    let sequence = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .descendants(imported.root)
            .into_iter()
            .find(|id| {
                arena
                    .get(*id)
                    .is_some_and(|node| node.class == ClassId::KeyframeSequence)
            })
            .expect("a clip came in")
    };
    let _process = asterune_engine::GpuLease::acquire();
    let mut probe = shell::probe(
        &shell_config(),
        Rc::clone(&host) as _,
        (1600, 900),
        120,
        true,
    )
    .expect("mount the Studio interface");
    for _ in 0..30 {
        probe.step(2);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    host.invoke(
        "animation.bind",
        &json!({ "sequence": sequence, "rig": imported.root }),
    )
    .expect("bind");
    show_panel(&host, &mut probe, "Animation");
    probe.press("Tab_Animation", 20);
    probe.step(30);
    let length = host.invoke("animation.state", &json!({})).unwrap()["length"]
        .as_f64()
        .unwrap_or(1.0);
    for (index, fraction) in [0.0, 0.25, 0.5].into_iter().enumerate() {
        host.invoke("animation.pose", &json!({ "time": length * fraction }))
            .expect("pose");
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if let Some(rgba) = probe.rgba.take() {
            let path = dir.join(format!("imported-{index}.png"));
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(&path)
                .expect("save");
        }
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    }
}

#[test]
fn rigged_glb_imports_with_animations() {
    let dir = asterune_testkit::scratch_path("waver");
    std::fs::create_dir_all(&dir).expect("a folder for the model");
    let file = dir.join("waver.glb");
    std::fs::write(
        &file,
        include_bytes!("../../../../mesh-import/fixtures/waver.glb"),
    )
    .expect("the model");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("import-waver"));
    host.invoke(
        "import.open",
        &json!({ "path": file.display().to_string() }),
    )
    .expect("open");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let state = loop {
        let state = host.invoke("import.state", &Value::Null).expect("state");
        if state["stage"] != json!("reading") {
            break state;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the model never finished reading"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(state["stage"], json!("ready"), "{state}");
    assert_eq!(state["clips"], json!(1), "{state}");
    assert_eq!(state["clipsInFile"], json!(1), "{state}");

    let mut probe = shell::probe(
        &shell_config(),
        Rc::clone(&host) as _,
        (1600, 900),
        120,
        false,
    )
    .expect("mount the Studio interface");
    *host.model_import.next_choice.borrow_mut() = Some(vec![file.clone()]);
    assert!(probe.press("Ribbon_import", 20));
    let mut frames = 0;
    while !probe.holds("ImportStat_animation") && frames < 600 {
        probe.step(3);
        frames += 3;
    }
    assert!(
        probe.holds("Setting_animations"),
        "a file with animations offers them"
    );
    assert!(
        probe.holds("ImportStat_animation"),
        "the report counts the clip"
    );
    assert!(probe.press("ImportConfirm", 30));
    assert!(
        super::plugin::wait_for(&mut probe, |_| {
            host.project
                .borrow()
                .document()
                .arena()
                .iter()
                .any(|node| node.class == ClassId::KeyframeSequence)
        }),
        "the import finishes"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let project = host.project.borrow();
    let arena = project.document().arena();
    let clip = arena
        .iter()
        .find(|node| node.class == ClassId::KeyframeSequence && node.name == "Wave")
        .expect("the Wave clip is in the place");
    let folder = clip
        .parent
        .and_then(|id| arena.get(id))
        .expect("in a folder");
    assert_eq!(folder.name, "Animations");
    assert!(arena.iter().any(|node| node.name == IMPORTED_ROOT));
}

#[test]
#[ignore]
fn locomotion_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Locomotion captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    const W: u32 = 2400;
    const H: u32 = 1300;
    let (host, _rig, mut probe) = mount("locomotion-capture", true, (W, H));
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            sheet.save(dir.join(name)).expect("save the capture");
        }
        assert!(probe.logs.is_empty(), "{name} logged: {:?}", probe.logs);
    };
    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    probe.press("MenuEntry_dock-preset-animation", 40);
    probe.press("GraphNew_locomotion", 30);
    shoot(&mut probe, "locomotion-01.png");
    probe.press("GraphTryPreview", 30);
    host.invoke(
        "animgraph.preview",
        &json!({ "action": "set", "name": "Speed", "value": 11.0 }),
    )
    .ok();
    probe.step(60);
    shoot(&mut probe, "locomotion-02-live.png");
    if let Some(card) = probe.rect("GraphState_Fall") {
        probe.mouse_move((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 20);
        shoot(&mut probe, "locomotion-03-hover.png");
    }
}

#[test]
fn timeline_supports_return_to_graph_clip() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, rig, mut probe) = mount("graph-clip-links", false, (1600, 900));
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20));
    assert!(probe.press("AnimationView_graph", 20));
    assert!(probe.press("GraphNew_locomotion", 30));
    assert!(probe.press("GraphPreview", 30));
    assert!(
        probe.holds("AnimationViewRail"),
        "the rail stands beside the graph"
    );
    assert!(
        !probe.holds("ViewDot"),
        "the Graph view's own toolbar says it is live"
    );

    let card = probe.rect("GraphState_Jump").expect("the Jump state");
    probe.mouse_down((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 2);
    probe.mouse_up(8);
    assert!(
        probe.press("StateEditClip", 20),
        "a clip state offers its clip"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let clip = call(&host, "animation.state", Value::Null);
    assert_eq!(
        clip["bound"],
        json!(true),
        "the clip is open on the timeline"
    );
    assert_eq!(clip["name"], json!("Jump"));
    assert_eq!(
        clip["rig"]["model"],
        json!(rig),
        "on the graph's preview rig"
    );
    assert!(
        call(&host, "animgraph.state", Value::Null)["preview"].is_null(),
        "the preview stops: the timeline poses the rig now"
    );
    assert!(probe.holds("AnimationClipBar"), "the Clip view is on show");
    assert!(!probe.holds("AnimGraphPanel"));
    let plays = clip["plays"].as_array().expect("where the clip plays");
    assert_eq!(plays.len(), 1, "Jump plays in one state: {plays:?}");
    assert_eq!(plays[0]["state"], json!("Jump"));
    assert!(
        probe
            .text_under("AnimationPlays")
            .iter()
            .any(|text| text.contains("Jump")),
        "the clip bar names the state it plays in"
    );

    assert!(probe.press("AnimationPlays", 20));
    assert!(probe.holds("AnimGraphPanel"), "the Graph view is on show");
    assert!(!probe.holds("AnimationClipBar"));
    assert!(
        probe.holds("GraphInspectorScroll")
            && probe.content("SubjectName").as_deref() == Some("Jump"),
        "with the Jump state selected, in the Inspector: {:?}",
        probe.content("SubjectName")
    );

    assert!(probe.press("GraphPreview", 30));
    assert!(probe.press("AnimationView_clip", 20));
    assert!(
        probe.holds("ViewDot"),
        "the Graph tile says the graph is live from the Clip view"
    );
    assert!(probe.press("Anim_play", 20));
    assert!(
        call(&host, "animgraph.state", Value::Null)["preview"].is_null(),
        "playing the clip stops the graph's preview"
    );
    assert!(!probe.holds("ViewDot"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn blend_pin_drag_commits_once_on_release() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, _, mut probe) = mount("blend-drag-commit", false, (1600, 900));
    show_panel(&host, &mut probe, "Animation");
    assert!(probe.press("Tab_Animation", 20));
    assert!(probe.press("AnimationView_graph", 20));
    assert!(probe.press("GraphNew_locomotion", 20));
    let card = probe.rect("GraphState_Move").unwrap();
    probe.mouse_down((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 2);
    probe.mouse_up(8);
    assert!(probe.press("OpenBlend", 20));
    let plot = probe.rect("BlendPlot").unwrap();
    let field = call(
        &host,
        "animgraph.blendField",
        json!({ "layer": "Base", "state": "Move", "path": [], "cells": 36 }),
    );
    let low = field["low"].as_f64().unwrap() as f32;
    let high = field["high"].as_f64().unwrap() as f32;
    let x = plot[0] + 56.0 + (plot[2] - 112.0) * (0.0 - low) / (high - low);
    let y = plot[1] + plot[3] - 46.0;
    let before = host.project.borrow().document().revision();
    assert!(probe.hold("BlendPlot", (x, y), (x + 30.0, y), 10));
    assert_eq!(host.project.borrow().document().revision(), before);
    assert!(probe.release("BlendPlot", 10));
    assert_eq!(host.project.borrow().document().revision(), before + 1);
    let graph = graph_of(&host);
    let moving = graph["layers"][0]["machine"]["states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|state| state["name"] == "Move")
        .unwrap();
    assert_ne!(moving["motion"]["points"][0]["at"], json!(0.0));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn malformed_graph_edits_do_not_change_definition_or_history() {
    let (host, _) = with_rig("graph-invalid-requests");
    call(&host, "animgraph.create", json!({ "template": "blank" }));
    edit(
        &host,
        json!({ "op":"addParameter", "kind":"float", "name":"Speed" }),
    );
    edit(
        &host,
        json!({ "op":"addState", "layer":"Base", "name":"Move", "motion": { "kind":"blend1d", "param":"Speed", "points":[] } }),
    );
    edit(
        &host,
        json!({ "op":"addPoint", "path": { "layer":"Base", "state":"Move", "steps": [] }, "at":[0] }),
    );
    let before = graph_of(&host);
    let revision = host.project.borrow().document().revision();
    let history = host.project.borrow().document().history().len();
    for payload in [
        json!({ "op":"setParameter", "name":"Speed", "kind":"int", "default":"bad" }),
        json!({ "op":"moveStates", "layer":"Base", "moves":[{ "name":"Move", "at":[10,20] },{ "name":"Move", "at":["bad",0] }] }),
        json!({ "op":"setMotionField", "path": { "layer": "Base", "state": "Move", "steps": ["bad"] }, "field": { "kind": "param", "value": "Wrong" } }),
        json!({ "op":"duplicateStates", "layer":"Base", "names":["Move",17] }),
        json!({ "op":"setPoint", "path": { "layer":"Base", "state":"Move", "steps": [] }, "index":0, "at":[1e100] }),
    ] {
        assert!(
            host.invoke("animgraph.edit", &json!({ "edit": payload }))
                .is_err(),
            "{payload}"
        );
        assert_eq!(graph_of(&host), before, "{payload}");
        assert_eq!(host.project.borrow().document().revision(), revision);
        assert_eq!(host.project.borrow().document().history().len(), history);
    }
}

#[test]
fn graph_patches_distinguish_missing_fields_from_astra_clear_values() {
    let (host, _) = with_rig("graph-nullable-patches");
    call(&host, "animgraph.create", json!({ "template":"blank" }));
    edit(
        &host,
        json!({ "op":"addParameter", "kind":"float", "name":"Speed" }),
    );
    edit(
        &host,
        json!({ "op":"setParameter", "name":"Speed", "default":2, "min":-2, "max":4 }),
    );
    edit(
        &host,
        json!({ "op":"setParameter", "name":"Speed", "default":1 }),
    );
    let graph = graph_of(&host);
    assert_eq!(graph["parameters"][0]["min"], -2.0);
    assert_eq!(graph["parameters"][0]["max"], 4.0);
    edit(
        &host,
        json!({ "op":"setParameter", "name":"Speed", "min":false }),
    );
    let graph = graph_of(&host);
    assert!(graph["parameters"][0]["min"].is_null());
    assert_eq!(graph["parameters"][0]["max"], 4.0);
    edit(
        &host,
        json!({ "op":"setParameter", "name":"Speed", "max":null }),
    );
    assert!(graph_of(&host)["parameters"][0]["max"].is_null());

    edit(
        &host,
        json!({ "op":"addState", "layer":"Base", "name":"Idle" }),
    );
    edit(
        &host,
        json!({ "op":"addState", "layer":"Base", "name":"Move" }),
    );
    edit(
        &host,
        json!({ "op":"setState", "layer":"Base", "name":"Idle", "speedParam":"Speed", "sync":"  feet  ", "note":"  a note  " }),
    );
    edit(
        &host,
        json!({ "op":"setState", "layer":"Base", "name":"Idle", "speed":0.5 }),
    );
    let graph = graph_of(&host);
    let state = &graph["layers"][0]["machine"]["states"][0];
    assert_eq!(state["speedParam"], "Speed");
    assert_eq!(state["sync"], "feet");
    assert_eq!(state["note"], "a note");
    edit(
        &host,
        json!({ "op":"setState", "layer":"Base", "name":"Idle", "speedParam":false, "sync":"", "note":null }),
    );
    let graph = graph_of(&host);
    let state = &graph["layers"][0]["machine"]["states"][0];
    assert!(state["speedParam"].is_null() && state["sync"].is_null() && state["note"].is_null());

    edit(
        &host,
        json!({ "op":"addTransition", "layer":"Base", "from":"Idle", "to":"Move" }),
    );
    edit(
        &host,
        json!({ "op":"setTransition", "layer":"Base", "index":0, "exitTime":0.75 }),
    );
    edit(
        &host,
        json!({ "op":"setTransition", "layer":"Base", "index":0, "duration":0.2 }),
    );
    assert_eq!(
        graph_of(&host)["layers"][0]["machine"]["transitions"][0]["exitTime"],
        0.75
    );
    edit(
        &host,
        json!({ "op":"setTransition", "layer":"Base", "index":0, "exitTime":false }),
    );
    assert!(graph_of(&host)["layers"][0]["machine"]["transitions"][0]["exitTime"].is_null());
}

#[test]
fn document_replacement_stops_preview_with_reused_ids() {
    let (host, rig) = with_rig("graph-document-identity");
    let state = call(
        &host,
        "animgraph.create",
        json!({ "template":"locomotion" }),
    );
    let graph = state["open"].as_u64().unwrap();
    call(
        &host,
        "animgraph.preview",
        json!({ "action":"start", "rig":rig }),
    );
    call(
        &host,
        "animgraph.preview",
        json!({ "action":"step", "dt":0.1 }),
    );
    assert!(host.graph_previewing());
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
    assert_eq!(replacement.arena().get(rig).unwrap().class, ClassId::Object);
    assert_eq!(
        replacement.arena().get(graph).unwrap().class,
        ClassId::AnimationGraph
    );
    *host.project.borrow_mut().document_mut() = replacement;
    assert!(
        call(
            &host,
            "animgraph.preview",
            json!({ "action":"step", "dt":0.1 })
        )
        .is_null()
    );
    let state = call(&host, "animgraph.state", json!({}));
    assert!(state["open"].is_null() && state["preview"].is_null());
    assert!(!host.graph_previewing());
    assert_eq!(
        call(&host, "animgraph.open", json!({ "id":graph }))["open"],
        graph
    );
    assert!(
        call(
            &host,
            "animgraph.preview",
            json!({ "action":"start", "rig":rig })
        )["layers"]
            .is_array()
    );
}

#[test]
fn graph_deletion_releases_preview_rig_immediately() {
    let (host, rig) = with_rig("graph-deleted-preview");
    let state = call(&host, "animgraph.create", json!({ "template":"blank" }));
    let graph = state["open"].as_u64().unwrap();
    call(
        &host,
        "animgraph.preview",
        json!({ "action":"start", "rig":rig }),
    );
    assert!(host.graph_previewing());
    host.project
        .borrow_mut()
        .document_mut()
        .delete([graph])
        .unwrap();
    let state = call(&host, "animgraph.state", json!({}));
    assert!(state["preview"].is_null());
    assert!(!host.graph_previewing());
}

#[test]
fn animgraph_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(include_str!("animgraph_feature.astra"), "animgraph_feature");
}

#[test]
fn rig_feature_passes_isolated_spec() {
    super::tasks::run_feature_spec(include_str!("rig_feature.astra"), "rig_feature");
}

const LONG_STATE: &str = "CrouchWalkBackwardsInjured";

fn crowded_graph(host: &StudioHost) {
    let base = |state: &str| json!({ "layer": "Base", "state": state, "steps": [] });
    for (kind, name) in [
        ("float", "HorizontalMovementSpeed"),
        ("int", "Mode"),
        ("bool", "IsTouchingClimbableSurface"),
        ("trigger", "InterruptCurrentAction"),
    ] {
        edit(
            host,
            json!({ "op": "addParameter", "kind": kind, "name": name }),
        );
    }
    edit(
        host,
        json!({ "op": "setParameter", "name": "HorizontalMovementSpeed", "default": 1.5, "min": -12.5, "max": 24 }),
    );
    edit(
        host,
        json!({ "op": "addState", "layer": "Base", "name": LONG_STATE, "at": [200, 320], "motion": {
            "kind": "blend1d", "param": "HorizontalMovementSpeed", "points": [
                { "at": 0, "speed": 1, "motion": { "kind": "clip", "clip": "Idle" } },
                { "at": 4, "speed": 1, "motion": { "kind": "clip", "clip": "Walk" } },
                { "at": 9, "speed": 1, "motion": { "kind": "clip", "clip": "Run" } },
                { "at": 12, "speed": 1, "motion": { "kind": "clip", "clip": "ACarefullyNamedSprintClip" } },
            ] } }),
    );
    for name in ["Gone", "Nothing", "Unset"] {
        let motion = match name {
            "Gone" => json!({ "kind": "clip", "clip": "ThisClipWasDeletedLastWeek" }),
            "Unset" => json!({ "kind": "clip", "clip": "" }),
            _ => json!({ "kind": "empty" }),
        };
        edit(
            host,
            json!({ "op": "addState", "layer": "Base", "name": name, "at": [520, 320], "motion": motion }),
        );
    }
    edit(
        host,
        json!({ "op": "setState", "layer": "Base", "name": LONG_STATE, "speed": -1.25,
            "speedParam": "HorizontalMovementSpeed", "sync": "feet", "color": "green",
            "note": "Plays while the character backs away crouched. Walking backwards plays the same clip the other way round, so the feet stay in phase with the forward walk." }),
    );
    for to in ["Idle", "Jump", "Fall", "Move", "Gone"] {
        edit(
            host,
            json!({ "op": "addTransition", "layer": "Base", "from": LONG_STATE, "to": to }),
        );
    }
    let graph = graph_of(host);
    let transitions = graph["layers"][0]["machine"]["transitions"]
        .as_array()
        .unwrap();
    let out = |to: &str| {
        transitions
            .iter()
            .position(|entry| entry["from"] == json!(LONG_STATE) && entry["to"] == json!(to))
            .unwrap()
    };
    let (idle, jump, gone) = (out("Idle"), out("Jump"), out("Gone"));
    for (position, (param, test, value)) in [
        ("HorizontalMovementSpeed", "less", 0.25),
        ("IsTouchingClimbableSurface", "isFalse", 0.0),
        ("InterruptCurrentAction", "isTrue", 0.0),
        ("Mode", "notEqual", 3.0),
    ]
    .into_iter()
    .enumerate()
    {
        edit(
            host,
            json!({ "op": "addCondition", "layer": "Base", "index": idle, "param": param }),
        );
        edit(
            host,
            json!({ "op": "setCondition", "layer": "Base", "index": idle, "condition": position, "test": test, "value": value }),
        );
    }
    edit(
        host,
        json!({ "op": "setTransition", "layer": "Base", "index": idle, "exitTime": 0.9, "duration": 0.35, "offset": 0.1 }),
    );
    edit(
        host,
        json!({ "op": "addCondition", "layer": "Base", "index": jump, "param": "Jump" }),
    );
    edit(
        host,
        json!({ "op": "setTransition", "layer": "Base", "index": gone, "muted": true }),
    );
    edit(
        host,
        json!({ "op": "setMotionKind", "path": base("Nothing"), "kind": "empty" }),
    );
}

fn crowded_panel(tag: &str, capture: bool, size: (u32, u32)) -> (Rc<StudioHost>, ShellProbe) {
    let (host, _, mut probe) = mount(tag, capture, size);
    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    probe.press("MenuEntry_dock-preset-animation", 40);
    assert!(probe.press("GraphNew_locomotion", 30));
    crowded_graph(&host);
    probe.step(10);
    let splitter = probe.rect("ConsoleSplitter").expect("the dock splitter");
    let at = (splitter[0] + splitter[2] * 0.5, splitter[1] + 1.0);
    let rise = size.1 as f32 * 0.375;
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - rise), 20);
    assert!(probe.press("GraphArrange", 10));
    assert!(probe.press("GraphFit", 40));
    (host, probe)
}

fn pick_state(probe: &mut ShellProbe, state: &str) {
    let card = probe
        .rect(&format!("GraphState_{state}"))
        .unwrap_or_else(|| panic!("no card for {state}"));
    probe.mouse_down((card[0] + card[2] * 0.5, card[1] + card[3] * 0.5), 2);
    probe.mouse_up(8);
}

fn pick_graph(probe: &mut ShellProbe) {
    let canvas = probe.rect("GraphCanvas").expect("the graph canvas");
    probe.mouse_down((canvas[0] + 12.0, canvas[1] + canvas[3] - 12.0), 2);
    probe.mouse_up(8);
}

fn assert_side_panel_fits(probe: &ShellProbe, page: &str) {
    const TEXTS: [&str; 9] = [
        "SubjectTitle",
        "SubjectDetail",
        "GroupName",
        "GroupTail",
        "ParamName",
        "RowLabel",
        "RowTail",
        "StatLabel",
        "Note",
    ];
    assert!(probe.logs.is_empty(), "{page} logged: {:?}", probe.logs);
    let panel = probe.rect("GraphInspector").expect("the side panel");
    let (left, right) = (panel[0], panel[0] + panel[2]);
    let inside: Vec<_> = probe
        .elements
        .iter()
        .filter(|(_, at)| at[0] >= left && at[0] < right && at[1] >= panel[1] && at[2] > 0.0)
        .collect();
    for (name, at) in &inside {
        assert!(
            at[0] + at[2] <= right + 0.5,
            "{page}: {name} ends {} px past the panel",
            at[0] + at[2] - right
        );
    }
    let texts: Vec<_> = inside
        .iter()
        .filter(|(name, _)| TEXTS.contains(&name.as_str()))
        .collect();
    assert!(texts.len() > 3, "{page} shows its text");
    for (index, (name, a)) in texts.iter().enumerate() {
        for (other, b) in &texts[index + 1..] {
            let across = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
            let down = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
            assert!(
                across <= 0.5 || down <= 0.5,
                "{page}: {name} {a:?} overlaps {other} {b:?}"
            );
        }
    }
}

#[test]
fn side_panel_content_fits_crowded_graph() {
    let (_host, mut probe) = crowded_panel("side-fit", false, (1600, 1400));
    let panel = probe.rect("GraphInspector").expect("the side panel");
    assert_eq!(panel[2], 272.0, "the narrow layout");
    assert_side_panel_fits(&probe, "graph");
    for state in ["Idle", LONG_STATE, "Gone", "Unset", "Nothing"] {
        pick_state(&mut probe, state);
        assert_side_panel_fits(&probe, state);
    }
    pick_state(&mut probe, LONG_STATE);
    assert!(probe.press("StateOut_1", 10));
    assert_side_panel_fits(&probe, "transition");
    for name in [
        "HorizontalMovementSpeed",
        "IsTouchingClimbableSurface",
        "InterruptCurrentAction",
    ] {
        assert!(probe.press(&format!("ParamRow_{name}"), 10), "{name}");
        assert_side_panel_fits(&probe, name);
    }
    for name in ["Base", "UpperBody"] {
        assert!(probe.press(&format!("Layer_{name}"), 10), "{name}");
        assert_side_panel_fits(&probe, name);
    }
}

#[test]
fn transition_menu_adds_from_selected_state() {
    let (host, mut probe) = crowded_panel("side-wire", false, (1600, 1400));
    let outgoing = |host: &StudioHost| {
        graph_of(host)["layers"][0]["machine"]["transitions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["from"] == json!("Gone"))
            .map(|entry| entry["to"].clone())
            .collect::<Vec<_>>()
    };
    assert!(outgoing(&host).is_empty());
    pick_state(&mut probe, "Gone");
    assert!(probe.press("StateAddTransition", 12));
    assert!(
        !probe.holds("MenuEntry_to:Gone"),
        "a state does not lead to itself"
    );
    assert!(probe.press("MenuEntry_to:Idle", 12), "{:?}", probe.logs);
    assert_eq!(outgoing(&host), [json!("Idle")]);
}

#[test]
fn mask_preset_menu_masks_unmasked_layer() {
    let (host, mut probe) = crowded_panel("side-mask", false, (1600, 1400));
    edit(
        &host,
        json!({ "op": "setLayer", "layer": "UpperBody", "mask": "" }),
    );
    probe.step(6);
    assert!(probe.press("Layer_UpperBody", 10));
    assert!(!probe.holds("MaskJoint_Head"), "no mask, no joints");
    assert!(probe.press("MaskPresets", 12));
    let presets = probe.names_with_prefix("MenuEntry_preset:");
    assert!(presets.len() > 2, "{presets:?}");
    assert!(probe.press(&presets[0], 12), "{:?}", probe.logs);
    let graph = graph_of(&host);
    let mask = &graph["layers"][1]["mask"];
    assert!(
        graph["masks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == *mask),
        "the layer uses the new mask: {mask}"
    );
    assert!(probe.holds("MaskJoint_Head"));
}

#[test]
fn state_note_commits_on_enter_and_reverts_on_escape() {
    let (host, mut probe) = crowded_panel("side-note", false, (1600, 1400));
    let note = |host: &StudioHost| {
        graph_of(host)["layers"][0]["machine"]["states"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == json!("Unset"))
            .unwrap()["note"]
            .clone()
    };
    pick_state(&mut probe, "Unset");
    for (text, key, kept) in [
        ("Needs a clip", "Enter", json!("Needs a clip")),
        (" soon", "Escape", json!("Needs a clip")),
    ] {
        let at = probe.rect("StateNoteBox").expect("the note");
        probe.mouse_down((at[0] + 4.0, at[1] + at[3] * 0.5), 2);
        probe.mouse_up(6);
        assert_eq!(probe.focused_box().as_deref(), Some("StateNoteBox"));
        probe.type_text(text, 4);
        probe.press_key(key, false, false, false, None, 8);
        assert_eq!(note(&host), kept, "after {key}");
        assert_eq!(probe.content("StateNoteBox").as_deref(), kept.as_str());
    }
}

#[test]
#[ignore]
fn side_panel_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the side panel captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    for (label, size) in [("narrow", (1600, 2400)), ("wide", (2400, 2400))] {
        let (host, mut probe) = crowded_panel("side-capture", true, size);
        let shoot = |probe: &mut ShellProbe, name: &str| {
            for _ in 0..3 {
                probe.step(2);
                probe.capture();
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let sheet = image::RgbaImage::from_raw(size.0, size.1, rgba).expect("rgba");
                let at = probe.rect("GraphInspector").expect("the side panel");
                image::imageops::crop_imm(
                    &sheet,
                    at[0] as u32,
                    at[1] as u32,
                    at[2] as u32,
                    at[3] as u32,
                )
                .to_image()
                .save(dir.join(format!("{label}-{name}.png")))
                .expect("save the capture");
                if name == "00-graph" {
                    sheet
                        .save(dir.join(format!("{label}-full.png")))
                        .expect("save the capture");
                }
            }
            assert!(probe.logs.is_empty(), "{name} logged: {:?}", probe.logs);
        };
        shoot(&mut probe, "00-graph");
        for (at, state) in ["Idle", LONG_STATE, "Gone", "Unset", "Nothing", "Fall"]
            .into_iter()
            .enumerate()
        {
            pick_state(&mut probe, state);
            shoot(&mut probe, &format!("1{at}-state-{state}"));
        }
        for out in 1..=2 {
            pick_state(&mut probe, LONG_STATE);
            assert!(probe.press(&format!("StateOut_{out}"), 10));
            shoot(&mut probe, &format!("2{out}-transition"));
        }
        for (at, name) in [
            "HorizontalMovementSpeed",
            "Mode",
            "IsTouchingClimbableSurface",
            "InterruptCurrentAction",
            "Speed",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(probe.press(&format!("ParamRow_{name}"), 10), "{name}");
            shoot(&mut probe, &format!("3{at}-parameter-{name}"));
        }
        for (at, name) in ["Base", "UpperBody"].into_iter().enumerate() {
            assert!(probe.press(&format!("Layer_{name}"), 10));
            shoot(&mut probe, &format!("4{at}-layer-{name}"));
        }
        assert!(probe.press("Layer_Base", 10));
        for (kind, name) in [("blend2d", "blend2d"), ("direct", "direct")] {
            edit(
                &host,
                json!({ "op": "setMotionKind", "path": { "layer": "Base", "state": "Fall", "steps": [] }, "kind": kind }),
            );
            probe.step(6);
            pick_state(&mut probe, "Idle");
            pick_state(&mut probe, "Fall");
            shoot(&mut probe, &format!("5-{name}"));
        }
        probe.press("GraphPreview", 30);
        pick_state(&mut probe, LONG_STATE);
        shoot(&mut probe, "60-live-state");
        pick_graph(&mut probe);
        shoot(&mut probe, "61-live-graph");
    }
}
