use super::*;

fn fresh() -> DocumentView {
    let mut view = DocumentView::new();
    view.set_hole(Some(Hole {
        id: 7,
        rect: [0.0, 0.0, 1600.0, 900.0],
    }));
    view
}

fn state(view: &DocumentView) -> Value {
    view.state()
}

#[test]
fn look_fixes_eye_orbit_fixes_pivot() {
    let mut view = fresh();
    let before = view.scene.camera_ref().eye();
    view.begin_gesture(Gesture::Look, (800.0, 450.0));
    assert!(view.drag_to((900.0, 470.0)));
    assert!(view.scene.camera_ref().eye().distance(before) < 1e-3);
    let (kind, travel) = view.end_gesture().expect("a gesture was in flight");
    assert_eq!(kind, Gesture::Look);
    assert!(travel > 90.0, "the look travelled: {travel}");
    assert!(view.end_gesture().is_none(), "a gesture ended twice");

    let mut view = fresh();
    let pivot = view.scene.camera_ref().focus();
    view.begin_gesture(Gesture::Orbit, (800.0, 450.0));
    view.drag_to((900.0, 470.0));
    assert_eq!(view.scene.camera_ref().focus(), pivot);
    assert!(view.scene.camera_ref().eye().distance(before) > 1.0);
}

#[test]
fn dolly_uses_vertical_pan_moves_pivot() {
    let mut view = fresh();
    let distance = view.scene.camera_ref().distance();
    view.begin_gesture(Gesture::Dolly, (800.0, 450.0));
    view.drag_to((1200.0, 450.0));
    assert_eq!(
        view.scene.camera_ref().distance(),
        distance,
        "sideways drift fed the dolly"
    );
    view.drag_to((1200.0, 500.0));
    assert!(view.scene.camera_ref().distance() > distance);

    let mut view = fresh();
    let pivot = view.scene.camera_ref().focus();
    view.begin_gesture(Gesture::Pan, (800.0, 450.0));
    view.drag_to((860.0, 450.0));
    assert!(view.scene.camera_ref().focus().distance(pivot) > 0.1);
}

#[test]
fn gesture_captures_pointer() {
    let mut view = fresh();
    assert!(!view.navigating());
    assert!(
        !view.drag_to((10.0, 10.0)),
        "a move outside a gesture was claimed"
    );
    view.begin_gesture(Gesture::Look, (0.0, 0.0));
    assert!(view.navigating());
    assert!(view.drag_to((10.0, 10.0)));
    view.end_gesture();
    assert!(!view.navigating());
}

#[test]
fn repeated_view_preset_flips_side() {
    let mut view = fresh();
    assert_eq!(
        view.invoke("setView", &json!({ "view": "Front" })).unwrap(),
        json!("Front")
    );
    for _ in 0..240 {
        view.advance(1.0 / 60.0);
    }
    assert_eq!(state(&view)["view"], json!("Front"));
    assert_eq!(
        view.invoke("setView", &json!({ "view": "Front" })).unwrap(),
        json!("Back"),
        "asking again did not turn around"
    );
    assert_eq!(
        view.invoke("setView", &json!({ "view": "Top" })).unwrap(),
        json!("Top")
    );
    assert!(
        view.invoke("setView", &json!({ "view": "Sideways" }))
            .is_err()
    );
}

#[test]
fn set_speed_steps_and_reports() {
    let mut view = fresh();
    let set = view
        .invoke("setSpeed", &json!({ "speed": 40.0 }))
        .unwrap()
        .as_f64()
        .unwrap();
    assert!((set - 40.0).abs() < 1e-4);
    let stepped = view
        .invoke("setSpeed", &json!({ "notches": 2.0 }))
        .unwrap()
        .as_f64()
        .unwrap();
    assert!(stepped > 40.0, "two notches did not speed it up: {stepped}");
    assert_eq!(state(&view)["speed"].as_f64().unwrap(), stepped);
}

#[test]
fn wheel_zooms_idle_sets_speed_navigating() {
    let mut view = fresh();
    let distance = view.scene.camera_ref().distance();
    view.zoom(1.0);
    assert!(
        view.scene.camera_ref().distance() < distance,
        "the wheel did not zoom in"
    );

    let speed = view.scene.camera_ref().fly_speed();
    let held = view.scene.camera_ref().distance();
    view.begin_gesture(Gesture::Look, (0.0, 0.0));
    view.nudge_fly_speed(1.0);
    assert!(view.scene.camera_ref().fly_speed() > speed);
    assert_eq!(
        view.scene.camera_ref().distance(),
        held,
        "the speed control zoomed"
    );
}

#[test]
fn fly_keys_move_and_release_stops() {
    let mut view = fresh();
    let before = view.scene.camera_ref().focus();
    view.set_fly_key(FlyDirection::Forward, true);
    for _ in 0..60 {
        view.advance(1.0 / 60.0);
    }
    assert!(view.scene.camera_ref().focus().distance(before) > 1.0);
    view.release_fly_keys();
    for _ in 0..120 {
        view.advance(1.0 / 60.0);
    }
    let resting = view.scene.camera_ref().focus();
    for _ in 0..60 {
        view.advance(1.0 / 60.0);
    }
    assert_eq!(view.scene.camera_ref().focus(), resting);
}

#[test]
fn fly_modifiers_scale_multiplier() {
    let mut view = fresh();
    let speed = view.scene.camera_ref().fly_speed();
    view.set_fly_modifiers(true, false);
    assert!(state(&view)["speedMultiplier"].as_f64().unwrap() > 1.0);
    view.set_fly_modifiers(false, true);
    assert!(state(&view)["speedMultiplier"].as_f64().unwrap() < 1.0);
    view.set_fly_modifiers(false, false);
    assert_eq!(state(&view)["speedMultiplier"], json!(1.0));
    assert_eq!(
        view.scene.camera_ref().fly_speed(),
        speed,
        "a modifier changed the setting rather than the moment"
    );
}

#[test]
fn hole_maps_window_to_viewport() {
    let mut view = DocumentView::new();
    assert_eq!(
        view.local((10.0, 10.0)),
        None,
        "there was no hole to be inside"
    );
    view.set_hole(Some(Hole {
        id: 3,
        rect: [240.0, 200.0, 1000.0, 600.0],
    }));
    assert_eq!(view.local((250.0, 210.0)), Some((10.0, 10.0)));
    assert_eq!(
        view.scene.size(),
        (1000, 600),
        "the scene did not follow the hole"
    );
    assert!(view.is_hole(Some(3)));
    assert!(!view.is_hole(Some(4)));
    assert!(!view.is_hole(None));
}

#[test]
fn hover_marks_require_document_hole_and_pointer() {
    let mut view = fresh();
    view.note_pointer((800.0, 450.0));
    assert_eq!(state(&view)["hover"], Value::Null);

    view.note_pointer((-40.0, 450.0));
    assert_eq!(state(&view)["hover"], Value::Null);
    view.note_pointer((800.0, 100_000.0));
    assert_eq!(state(&view)["hover"], Value::Null);

    view.note_pointer((800.0, 450.0));
    view.begin_gesture(Gesture::Look, (800.0, 450.0));
    assert_eq!(state(&view)["hover"], Value::Null);

    let mut bare = DocumentView::new();
    bare.note_pointer((800.0, 450.0));
    assert_eq!(state(&bare)["hover"], Value::Null);
    assert_eq!(
        bare.invoke(
            "marquee",
            &json!({ "x": 0.0, "y": 0.0, "width": 10.0, "height": 10.0 })
        )
        .unwrap(),
        json!([] as [u64; 0])
    );
}

#[test]
fn gizmo_requires_selection() {
    let mut view = fresh();
    assert_eq!(
        view.invoke("gizmo", &json!({ "tool": "Move" })).unwrap(),
        Value::Null
    );
    assert!(
        view.invoke("gizmoDrag", &json!({ "tool": "Move" }))
            .is_err()
    );
    assert!(view.invoke("gizmoDrag", &json!({ "handle": "X" })).is_err());
    assert!(view.invoke("nonsense", &json!({})).is_err());
}

#[test]
fn selected_rig_is_previewed_in_corner() {
    use asterune_game_core::instance::object::{BuiltinComponent, CameraRig};
    let mut world = asterune_game_core::World::new_with_context(
        asterune_game_core::datamodel::RuntimeContext::Studio,
    );
    let rig = world
        .spawn(asterune_game_core::world_api::Object::empty().at(glam::Vec3::new(0.0, 2.0, 8.0)));
    world.set_instance_parent(rig, Some(world.world_root_id()));
    world
        .add_builtin(rig, BuiltinComponent::CameraRig(CameraRig::default()))
        .unwrap();
    let mut view = fresh();
    view.scene.put_world(world);
    assert!(state(&view)["rigPreview"].is_null());
    view.set_selected(vec![rig]);
    let preview = &state(&view)["rigPreview"];
    assert_eq!(preview["id"], json!(rig));
    assert!(preview["width"].as_f64().unwrap() >= 160.0);
    let gui = view.with_screen_guis(&crate::render::GuiRenderData::default(), false);
    assert!(
        gui.scene_views.iter().any(|scene| scene.world.is_some()),
        "its picture is a world view"
    );
    assert_eq!(
        view.invoke("pilot", &json!({ "id": rig })).unwrap(),
        json!(true)
    );
    assert_eq!(state(&view)["pilot"]["id"], json!(rig));
    assert!(state(&view)["rigPreview"].is_null());
    assert!(
        view.invoke("pilotEdit", &json!({})).unwrap().is_null(),
        "not moved"
    );
    view.invoke("pilot", &json!({ "id": null })).unwrap();
    assert!(state(&view)["pilot"].is_null());
}
