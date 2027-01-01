use asterune_engine::shell;
use asterune_engine::shell::{ShellProbe, VIEWPORT_FRAME};
use asterune_game_core::enums::MATERIALS;
use asterune_game_core::instance::ClassId;
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::serialize;

use super::*;
use crate::document::{StudioDocument, geometry};
use crate::host::properties;

fn handle_at(probe: &mut ShellProbe, tool: &str, name: &str) -> ((f32, f32), (f32, f32)) {
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let gizmo = probe
        .viewport("viewport.gizmo", json!({ "tool": tool }))
        .expect("the view answers");
    let origin = (
        hole[0] + gizmo["origin"]["x"].as_f64().expect("a pivot") as f32,
        hole[1] + gizmo["origin"]["y"].as_f64().expect("a pivot") as f32,
    );
    let handle = gizmo["handles"]
        .as_array()
        .expect("handles")
        .iter()
        .find(|handle| handle["id"] == name)
        .unwrap_or_else(|| panic!("{tool} has a {name} handle showing: {gizmo}"));
    let tip = (
        hole[0] + handle["x"].as_f64().unwrap() as f32,
        hole[1] + handle["y"].as_f64().unwrap() as f32,
    );
    let (dx, dy) = (tip.0 - origin.0, tip.1 - origin.1);
    let length = (dx * dx + dy * dy).sqrt();
    assert!(length > 1.0, "the handle stands off the pivot");
    let at = if handle["kind"] == "axis" && tool != "Rotate" {
        (origin.0 + dx * 0.75, origin.1 + dy * 0.75)
    } else {
        tip
    };
    (at, (dx / length, dy / length))
}

fn drag_in_view(probe: &mut ShellProbe, from: (f32, f32), to: (f32, f32), frames: usize) {
    probe.mouse_move(from, frames);
    probe.mouse_down(from, frames);
    let steps = 6;
    for step in 1..=steps {
        let t = step as f32 / steps as f32;
        probe.mouse_move(
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
            frames,
        );
    }
    probe.mouse_up(frames);
}

/// The gizmo is drawn by the engine, over the scene: a press on a handle
/// is the handle's, and must not also pick (select) the part behind it.
#[test]
fn gizmo_press_blocks_selection_behind_handle() {
    let mut project = scratch_project("gizmo-click-through");
    let floor = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a floor");
    project
        .document_mut()
        .set_reflected_property(
            floor,
            "Geometry.Size",
            asterune_game_core::reflection::Variant::Vector3([60.0, 2.0, 60.0]),
        )
        .expect("size the floor");
    project
        .document_mut()
        .set_reflected_property(
            floor,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 0.0, 0.0]),
        )
        .expect("place the floor");
    let crate_part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a crate");
    project
        .document_mut()
        .set_reflected_property(
            crate_part,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 4.0, 0.0]),
        )
        .expect("raise the crate");
    project.document_mut().set_selection([crate_part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the gizmo click-through check");
        return;
    }

    let (before, _, _) = transform(&host, crate_part);
    let (handle, (ax, ay)) = handle_at(&mut probe, "Move", "X");
    assert_eq!(
        probe.pick(handle.0, handle.1),
        Some(floor),
        "the floor is behind the handle"
    );
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * 160.0, handle.1 + ay * 160.0),
        4,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(selection, vec![crate_part], "the crate stays selected");
    let (after, _, _) = transform(&host, crate_part);
    assert!(
        after[0] - before[0] > 0.5,
        "the crate moved: {before:?} -> {after:?}"
    );
}

#[test]
fn gizmo_drag_moves_selection_in_one_step() {
    let mut project = scratch_project("multi-gizmo");
    let first = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert the primary");
    let second = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a second part");
    project
        .document_mut()
        .set_reflected_property(
            second,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([12.0, 0.0, 0.0]),
        )
        .expect("move the second part aside");
    project.document_mut().set_selection([first, second]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio multi-selection integration");
        return;
    }

    let (_, marks) = probe.overlay_counts();
    assert_eq!(marks, 48, "one wireframe per selected part");
    assert!(probe.grid_drawn(), "the ground grid is drawn");

    let (first_before, _, _) = transform(&host, first);
    let (second_before, _, _) = transform(&host, second);
    let (handle, (ax, ay)) = handle_at(&mut probe, "Move", "X");
    let travel = 240.0;
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * travel, handle.1 + ay * travel),
        4,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let (first_moved, _, _) = transform(&host, first);
    let (second_moved, _, _) = transform(&host, second);
    let delta = first_moved[0] - first_before[0];
    assert!(
        delta > 0.5,
        "the primary moved: {first_before:?} -> {first_moved:?}"
    );
    assert!(
        (second_moved[0] - second_before[0] - delta).abs() < 1e-4,
        "and the other part moved by the same amount, from where it was"
    );
    assert_eq!(
        [second_moved[1], second_moved[2]],
        [second_before[1], second_before[2]],
        "along the one axis, like the primary"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert_eq!(transform(&host, first).0, first_before);
    assert_eq!(
        transform(&host, second).0,
        second_before,
        "undo puts the whole selection back, not the primary alone"
    );
}

#[test]
fn viewport_hole_renders_and_picks() {
    let mut project = scratch_project("viewport");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to look at");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio viewport integration");
        return;
    }

    assert!(
        probe.occupied,
        "the engine should be drawing the open document"
    );
    let hole = probe
        .rect(VIEWPORT_FRAME)
        .expect("the viewport hole mounted");
    let centre = (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0);
    assert_eq!(
        probe.pick(centre.0, centre.1),
        Some(part),
        "the camera frames the document, so its middle is the part"
    );

    host.invoke(
        "viewport.pick",
        &json!({ "x": centre.0, "y": centre.1, "id": part }),
    )
    .expect("the host takes a pick");
    assert!(
        host.poll().iter().any(|event| {
            event["kind"] == "selection"
                && event["ids"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id.as_u64() == Some(part)))
        }),
        "a pick selects, and the panels are told"
    );
}

#[test]
fn gizmo_handle_drag_is_one_step() {
    let mut project = scratch_project("gizmo");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to drag");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio gizmo integration");
        return;
    }

    for name in ["Tool_Move", "Tool_Rotate", "Tool_Scale", "Tool_Snap"] {
        assert!(probe.holds(name), "the tool palette should draw {name}");
    }
    assert!(probe.gizmo_shown(), "a selected part has handles");

    let (before, _, _) = transform(&host, part);
    let (handle, (ax, ay)) = handle_at(&mut probe, "Move", "X");
    probe.mouse_move(handle, 4);
    assert_eq!(
        probe.gizmo_hovered(),
        Some("X"),
        "resting on the shaft lights the arrow up"
    );
    assert_eq!(probe.hovered(), None, "and not the part behind it");
    let shell_redraws = probe.counter("Redraw_shell");
    let travel = 240.0;
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * travel, handle.1 + ay * travel),
        4,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        probe.counter("Redraw_shell"),
        shell_redraws,
        "dragging a selection does not rebuild the shell"
    );

    let (moved, _, size) = transform(&host, part);
    let distance = moved[0] - before[0];
    assert!(
        distance > 0.5,
        "dragging out along X moves the part along X: {before:?} -> {moved:?}"
    );
    let face = (moved[0] - size[0] * 0.5) / 0.25;
    assert!(
        (face - face.round()).abs() < 1e-3,
        "the default snap puts the part's face on a quarter metre: {moved:?}"
    );
    assert_eq!(
        [moved[1], moved[2]],
        [before[1], before[2]],
        "a world-axis move touches one axis"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert_eq!(
        transform(&host, part).0,
        before,
        "the whole drag is one history step"
    );

    assert!(probe.press("Tool_Rotate", 20), "the palette arms Rotate");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (handle, _) = handle_at(&mut probe, "Rotate", "Y");
    probe.mouse_move(handle, 4);
    assert_eq!(
        probe.gizmo_hovered(),
        Some("Y"),
        "the ring lights up under the pointer"
    );
    let travel = 80.0;
    drag_in_view(&mut probe, handle, (handle.0 + travel, handle.1), 4);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (position, rotation, _) = transform(&host, part);
    assert_eq!(position, before, "turning a part does not move it");
    let (axis, angle) = rotation.to_axis_angle();
    let degrees = angle.to_degrees();
    assert!(degrees > 1.0, "the Y handle turned the part: {rotation:?}");
    assert!(
        axis.dot(glam::Vec3::Y).abs() > 0.999,
        "and turned it about Y and nothing else: {axis:?}"
    );
    let remainder = degrees % 15.0;
    assert!(
        remainder.min(15.0 - remainder) < 0.01,
        "the rotate tool snaps to fifteen degrees: {degrees}"
    );
}

#[test]
fn scene_drag_moves_selection() {
    let mut project = scratch_project("scene-drag");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to drag");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio scene-drag integration");
        return;
    }

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    let middle = (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0);
    let (before, _, size) = transform(&host, part);

    assert!(probe.drag("EngineViewport", middle, middle, 10));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        transform(&host, part).0,
        before,
        "a press with no travel moved the part"
    );

    let travel = 160.0;
    assert!(probe.drag("EngineViewport", middle, (middle.0 + travel, middle.1), 20,));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (moved, _, after) = transform(&host, part);
    assert_ne!(moved, before, "dragging the scene did not move the part");
    assert_eq!(after, size, "a scene drag resized the part");

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert_eq!(
        transform(&host, part).0,
        before,
        "the whole drag is one history step"
    );
}

#[test]
fn floor_grid_follows_camera_and_toggles() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("grid"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.grid_drawn(),
        "the grid is drawn without being asked for"
    );

    let grid_pixels = |probe: &mut ShellProbe| -> Option<usize> {
        probe.capture();
        let with = probe.rgba.take()?;
        probe
            .viewport("viewport.setGrid", json!({ "visible": false }))
            .expect("the grid turns off");
        probe.capture();
        let without = probe.rgba.take()?;
        probe
            .viewport("viewport.setGrid", json!({ "visible": true }))
            .expect("the grid turns back on");
        Some(
            with.as_chunks::<4>()
                .0
                .iter()
                .zip(without.as_chunks::<4>().0)
                .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
                .count(),
        )
    };
    let Some(close) = grid_pixels(&mut probe) else {
        eprintln!("no GPU adapter; skipping the floor grid pixels");
        return;
    };
    assert!(
        close > 2_000,
        "the grid drew next to nothing: {close} pixels"
    );

    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [0.0, 3000.0, 2500.0], "focus": [0.0, 0.0, 0.0], "now": true }),
        )
        .expect("the camera moves up");
    probe.step(10);
    let far = grid_pixels(&mut probe).expect("a frame");
    assert!(
        far > 2_000,
        "zoomed out, the grid moved up a scale rather than going: {far} pixels"
    );

    probe
        .viewport("viewport.setGrid", json!({ "visible": false }))
        .expect("the grid turns off");
    assert!(!probe.grid_drawn(), "the grid stayed on");
    probe.step(10);
    let state = probe
        .viewport("viewport.state", Value::Null)
        .expect("the viewport reports its state");
    assert_eq!(state["grid"], json!(false));

    assert!(
        probe.press("Camera_Show", 6) && probe.press("MenuEntry_show-grid", 20),
        "the Show menu has the grid"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.grid_drawn(), "the menu did not turn the grid on");
    assert!(probe.press("Camera_Show", 6) && probe.press("MenuEntry_show-grid", 20));
    assert!(!probe.grid_drawn(), "the menu did not turn it off again");
}

#[test]
fn selection_mark_follows_part() {
    let mut project = scratch_project("wireframe");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("insert a part to mark");
    project
        .document_mut()
        .set_reflected_property(
            part,
            "Geometry.Size",
            asterune_game_core::reflection::Variant::Vector3([20.0, 1.0, 2.0]),
        )
        .expect("make it long enough for the difference to matter");
    project
        .document_mut()
        .set_reflected_property(
            part,
            "Rotation",
            asterune_game_core::reflection::Variant::Vector3([0.0, 45.0, 0.0]),
        )
        .expect("and turn it");
    project.document_mut().set_selection([part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio wireframe integration");
        return;
    }

    assert_eq!(probe.overlay_counts().1, 24);
    assert!(
        !probe.holds("SelectionBox"),
        "a rectangle was drawn as well"
    );

    host.invoke("document.select", &json!({ "ids": [] }))
        .expect("the document clears its selection");
    probe.step(10);
    assert_eq!(
        probe.overlay_counts().1,
        0,
        "the mark outlived the selection"
    );
}

#[test]
fn hover_marks_part() {
    let mut project = scratch_project("hover");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to rest on");
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio hover integration");
        return;
    }

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    let middle = (hole[0] + hole[2] / 2.0, hole[1] + hole[3] / 2.0);
    let corner = (hole[0] + 12.0, hole[1] + 12.0);

    assert_eq!(probe.hovered(), None, "nothing is under the pointer yet");
    probe.point_at(corner.0, corner.1, 10);
    assert_eq!(probe.hovered(), None, "empty space was marked");
    assert_eq!(probe.overlay_counts().1, 0, "empty space drew a mark");

    probe.point_at(middle.0, middle.1, 10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert_eq!(
        probe.hovered(),
        Some(part),
        "the part under the pointer is marked"
    );
    assert_eq!(probe.overlay_counts().1, 24);

    host.invoke(
        "viewport.pick",
        &json!({ "x": middle.0, "y": middle.1, "id": part }),
    )
    .expect("the host takes a pick");
    probe.point_at(middle.0, middle.1, 20);
    assert_eq!(
        probe.overlay_counts().1,
        24,
        "the hover mark doubled up on the selection mark"
    );
}

#[test]
fn empty_drag_band_selects() {
    let mut project = scratch_project("marquee");
    let mut parts = Vec::new();
    for offset in 0..3 {
        let id = project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("something to catch");
        project
            .document_mut()
            .set_reflected_property(
                id,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([offset as f32 * 8.0, 10.0, 0.0]),
            )
            .expect("space the parts out");
        parts.push(id);
    }
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio marquee integration");
        return;
    }

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    let corner = (hole[0] + 12.0, hole[1] + 12.0);
    let opposite = (hole[0] + hole[2] - 12.0, hole[1] + hole[3] - 12.0);
    assert!(
        probe.pick(corner.0, corner.1).is_none(),
        "the band has to start on empty space"
    );

    assert!(probe.drag("EngineViewport", corner, opposite, 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    for part in &parts {
        assert!(
            selection.contains(part),
            "a band across the whole view missed {part}: {selection:?}"
        );
    }
    assert!(!probe.holds("ViewportMarquee"), "the band stayed on screen");
}

#[test]
fn viewport_context_menu() {
    let mut project = scratch_project("viewport-context");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to right-click");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    probe.right_click_scene(hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.45, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("MenuEntry_transform") && probe.holds("MenuEntry_appearance"),
        "the viewport's own menu opened: {:?}",
        probe
            .elements
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| name.starts_with("Menu"))
            .collect::<Vec<_>>()
    );

    assert!(probe.press("MenuEntry_appearance", 10), "the group opens");
    assert!(probe.press("MenuEntry_material", 20), "the entry is live");
    assert!(probe.holds("MaterialFlyout"), "the material flyout opened");
    assert!(
        probe.holds("Material_Rubber") && probe.holds("Material_Glow"),
        "with a tile per material of the part's category"
    );
    assert!(probe.press("Material_Rubber", 20), "a tile takes a press");
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(part)
            .and_then(|node| match &node.component {
                asterune_game_core::instance::InstanceComponent::Object(p) => {
                    p.renderable.as_ref().map(|look| look.material)
                }
                _ => None,
            }),
        Some(
            MATERIALS
                .iter()
                .position(|(name, _)| *name == "Rubber")
                .expect("Rubber is a material") as u8
        ),
        "choosing a tile applies it to the selection"
    );
    assert!(
        probe.holds("MaterialFlyout"),
        "and leaves the flyout up, so the next one can be tried"
    );
    assert!(probe.press("MaterialDone", 12));
    assert!(!probe.holds("MaterialPicker"), "Done closes it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn material_asset_reaches_viewport() {
    let mut project = scratch_project("material-asset-astx");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to paint");
    let concrete = MATERIALS
        .iter()
        .position(|(name, _)| *name == "Concrete")
        .expect("Concrete is a material") as u8;
    project
        .document_mut()
        .set_reflected_property(
            part,
            "Renderable.Material",
            asterune_game_core::reflection::Variant::Enum(
                asterune_game_core::reflection::EnumValue {
                    enum_name: "Material",
                    value: u32::from(concrete),
                },
            ),
        )
        .expect("set the material");
    project
        .document_mut()
        .set_reflected_property(
            part,
            "Renderable.MaterialAsset",
            asterune_game_core::reflection::Variant::String("asset://Materials/Weathered".into()),
        )
        .expect("set the project material");

    let astx = project.document().to_astx().unwrap();
    let loaded = serialize::load_astx(&astx).expect("the viewport reads it");
    let node = loaded
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Object)
        .expect("the part came through");
    let asterune_game_core::instance::InstanceComponent::Object(drawn) = &node.component else {
        panic!("still a part");
    };
    let look = drawn.renderable.as_ref().expect("drawn");
    assert_eq!(look.material, concrete);
    assert_eq!(
        look.material_asset.as_deref(),
        Some("asset://Materials/Weathered"),
        "the viewport draws the project material, not the built-in one"
    );

    project.save().expect("save");
    let root = project.root().to_path_buf();
    drop(project);
    let reopened = StudioProject::open(&root).expect("reopen");
    let part = reopened
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Object)
        .expect("the part is still there");
    let asterune_game_core::instance::InstanceComponent::Object(saved) = &part.component else {
        panic!("still a part");
    };
    assert_eq!(
        saved
            .renderable
            .as_ref()
            .and_then(|look| look.material_asset.as_deref()),
        Some("asset://Materials/Weathered")
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn click_selects_model_unless_alt() {
    let mut project = scratch_project("group-pick");
    let wall = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall");
    let model = project
        .document_mut()
        .group([wall])
        .expect("a model around it");
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);

    let selection = |host: &StudioHost| -> Vec<u64> {
        host.poll()
            .iter()
            .rev()
            .find(|event| event["kind"] == "selection")
            .and_then(|event| event["ids"].as_array().cloned())
            .map(|ids| ids.iter().filter_map(serde_json::Value::as_u64).collect())
            .unwrap_or_default()
    };

    host.invoke(
        "viewport.pick",
        &json!({ "x": 0.0, "y": 0.0, "id": wall, "target": model }),
    )
    .expect("the host takes a pick");
    assert_eq!(
        selection(&host),
        vec![model],
        "a plain click should have taken the model"
    );

    host.invoke(
        "viewport.pick",
        &json!({ "x": 0.0, "y": 0.0, "id": wall, "target": model, "alt": true }),
    )
    .expect("the host takes a pick");
    assert_eq!(
        selection(&host),
        vec![wall],
        "Alt should have drilled through to the part"
    );

    host.invoke("document.select", &json!({ "ids": [model] }))
        .expect("select the model");
    let transforms = host
        .invoke("document.transforms", &json!({}))
        .expect("the transforms come back");
    let rows = transforms.as_array().expect("an array of transforms");
    assert_eq!(rows.len(), 1, "one row for the selected group");
    assert_eq!(rows[0]["id"].as_u64(), Some(model));
}

#[test]
fn insert_places_part_on_target_surface() {
    let project = scratch_project("insert-placement");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let id = host
        .invoke(
            "document.command",
            &json!({
                "command": {
                    "command": "insertObject",
                    "surface": { "point": [10.0, 4.0, -6.0], "normal": [0.0, 1.0, 0.0] },
                    "snap": 0.0,
                },
            }),
        )
        .expect("the insert lands")["id"]
        .as_u64()
        .expect("an instance id");
    let (position, _, _) = transform(&host, id);
    assert_eq!(position[0], 10.0);
    assert_eq!(position[2], -6.0);
    assert!(
        (position[1] - 4.5).abs() < 1e-4,
        "{position:?} is not resting on the surface"
    );
}

#[test]
fn drag_rests_part_on_surface() {
    let mut project = scratch_project("surface-drag");
    let floor = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a floor");
    project
        .document_mut()
        .set_reflected_property(
            floor,
            "Geometry.Size",
            asterune_game_core::reflection::Variant::Vector3([60.0, 2.0, 60.0]),
        )
        .expect("size the floor");
    project
        .document_mut()
        .set_reflected_property(
            floor,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 0.0, 0.0]),
        )
        .expect("place the floor");
    let crate_part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a crate");
    project
        .document_mut()
        .set_reflected_property(
            crate_part,
            "Geometry.Size",
            asterune_game_core::reflection::Variant::Vector3([2.0, 2.0, 2.0]),
        )
        .expect("size the crate");
    project
        .document_mut()
        .set_reflected_property(
            crate_part,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 24.0, 0.0]),
        )
        .expect("float the crate");
    project.document_mut().set_selection([crate_part]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio surface-drag integration");
        return;
    }

    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let find = |probe: &ShellProbe, want: u64| -> Option<(f32, f32)> {
        let steps = 40;
        let centre = (hole[0] + hole[2] * 0.5, hole[1] + hole[3] * 0.5);
        let mut best: Option<((f32, f32), f32)> = None;
        for row in 1..steps {
            for column in 1..steps {
                let x = hole[0] + hole[2] * column as f32 / steps as f32;
                let y = hole[1] + hole[3] * row as f32 / steps as f32;
                if probe.pick(x, y) != Some(want) {
                    continue;
                }
                let distance = (x - centre.0).powi(2) + (y - centre.1).powi(2);
                if best.is_none_or(|(_, nearest)| distance < nearest) {
                    best = Some(((x, y), distance));
                }
            }
        }
        best.map(|(at, _)| at)
    };
    let Some(from) = find(&probe, crate_part) else {
        eprintln!("the crate is not on screen; skipping");
        return;
    };
    let Some(to) = find(&probe, floor) else {
        eprintln!("the floor is not on screen; skipping");
        return;
    };

    assert!(probe.drag(VIEWPORT_FRAME, from, to, 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (landed, _, size) = transform(&host, crate_part);
    assert_eq!(size, [2.0, 2.0, 2.0], "a drag resized the part");
    assert!(
        (landed[1] - 2.0).abs() < 1e-3,
        "{landed:?} is not resting on the floor"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert!(
        (transform(&host, crate_part).0[1] - 24.0).abs() < 1e-3,
        "the drag was not one history step"
    );
}

#[test]
fn placing_group_drops_selection() {
    let mut project = scratch_project("placing");
    let floating = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part to drop");
    project
        .document_mut()
        .set_reflected_property(
            floating,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([0.0, 40.0, 0.0]),
        )
        .expect("float it");
    project.document_mut().set_selection([floating]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Tool_Snap", 6), "the Snap menu");
    assert!(
        probe.holds("MenuEntry_snap-surface"),
        "it has surface snapping"
    );
    assert!(
        probe.press("MenuEntry_snap-groups", 10),
        "and the selection scope"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(probe.press("Tab_Home", 20), "the tab row has a Home tab");
    assert!(
        probe.holds("Ribbon_drop"),
        "the Home tab has an Arrange group: {:?}",
        probe.logs
    );
    assert!(probe.press("Ribbon_drop", 20), "and Drop runs");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let (landed, _, _) = transform(&host, floating);
    assert!(
        (landed[1] - 0.5).abs() < 1e-4,
        "{landed:?} did not land on the ground"
    );
}

#[test]
fn selected_model_marked_and_dragged_as_unit() {
    let mut project = scratch_project("group-mark");
    let mut wall = || {
        project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a wall")
    };
    let (left, right) = (wall(), wall());
    project
        .document_mut()
        .set_reflected_property(
            right,
            "Position",
            asterune_game_core::reflection::Variant::Vector3([12.0, 10.0, 0.0]),
        )
        .expect("stand it apart");
    let model = project
        .document_mut()
        .group([left, right])
        .expect("a model around them");
    project.document_mut().set_selection([model]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio group-selection integration");
        return;
    }

    assert_eq!(
        probe.overlay_counts().1,
        24,
        "a selected model is marked as one box around the whole of it"
    );

    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    assert!(probe.gizmo_shown(), "a selected model draws handles");

    let (before_left, _, _) = transform(&host, left);
    let (before_right, _, _) = transform(&host, right);
    let mut grab = None;
    for row in 1..40 {
        for column in 1..40 {
            let x = hole[0] + hole[2] * column as f32 / 40.0;
            let y = hole[1] + hole[3] * row as f32 / 40.0;
            if probe.pick(x, y) == Some(left) {
                grab = Some((x, y));
                break;
            }
        }
        if grab.is_some() {
            break;
        }
    }
    let Some(grab) = grab else {
        eprintln!("the model is not on screen; skipping");
        return;
    };
    assert!(probe.drag(VIEWPORT_FRAME, grab, (grab.0 + 140.0, grab.1 + 60.0), 20,));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (after_left, _, _) = transform(&host, left);
    let (after_right, _, _) = transform(&host, right);
    assert_ne!(after_left, before_left, "the model did not move");
    let shift = |before: [f32; 3], after: [f32; 3]| {
        [
            after[0] - before[0],
            after[1] - before[1],
            after[2] - before[2],
        ]
    };
    let one = shift(before_left, after_left);
    let other = shift(before_right, after_right);
    for axis in 0..3 {
        assert!(
            (one[axis] - other[axis]).abs() < 1e-3,
            "the model changed shape: {one:?} against {other:?}"
        );
    }
}

#[test]
fn insert_without_target_places_in_front() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("placement-sky"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio placement integration");
        return;
    }

    for _ in 0..40 {
        probe
            .viewport("orbit", json!({ "x": 0.0, "y": 40.0 }))
            .expect("the camera orbits");
    }
    probe.step(10);
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    probe.point_at(hole[0] + hole[2] / 2.0, hole[1] + 4.0, 4);
    let state = probe
        .viewport("state", json!({}))
        .expect("the camera reports");
    let eye = glam::Vec3::new(
        state["camera"]["x"].as_f64().unwrap() as f32,
        state["camera"]["y"].as_f64().unwrap() as f32,
        state["camera"]["z"].as_f64().unwrap() as f32,
    );

    assert!(probe.press("Tab_Model", 20), "the tab row has a Model tab");
    assert!(
        probe.press("Ribbon_shape", 20),
        "the Objects group has a Shape gallery"
    );
    assert!(probe.press("MenuEntry_wedge", 20), "which inserts a wedge");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let placed = host
        .invoke("document.selection", &Value::Null)
        .expect("the insert selected itself")["ids"]
        .as_array()
        .and_then(|ids| ids.first().and_then(Value::as_u64))
        .expect("one instance");
    let (position, _, _) = transform(&host, placed);
    let position = glam::Vec3::from_array(position);
    assert!(
        position.length() > 1.0,
        "{position:?} is the world's origin, which is the bug"
    );
    assert!(
        (position - eye).length() < 64.0,
        "{position:?} is not in front of the camera at {eye:?}"
    );
}

#[test]
fn collision_resize_stops_flush() {
    let mut project = scratch_project("collide");
    let mut block = |x: f32| {
        let id = project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a block");
        project
            .document_mut()
            .set_reflected_property(
                id,
                "Geometry.Size",
                asterune_game_core::reflection::Variant::Vector3([4.0, 4.0, 4.0]),
            )
            .expect("size it");
        project
            .document_mut()
            .set_reflected_property(
                id,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([x, 2.0, 0.0]),
            )
            .expect("place it");
        id
    };
    let near = block(0.0);
    let far = block(9.3);
    project.document_mut().set_selection([near]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the Studio collision integration");
        return;
    }

    assert!(probe.press("Tool_Scale", 20), "the palette arms Scale");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let (handle, (ax, ay)) = handle_at(&mut probe, "Scale", "X");
    let travel = 400.0;
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * travel, handle.1 + ay * travel),
        4,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let (position, _, size) = transform(&host, near);
    let (other, _, other_size) = transform(&host, far);
    let grew = position[0] + size[0] / 2.0;
    let wall = other[0] - other_size[0] / 2.0;
    assert!(
        (grew - wall).abs() < 1e-2,
        "the face stopped at {grew} rather than flush against {wall}"
    );
    assert!(
        (position[0] - size[0] / 2.0 + 2.0).abs() < 1e-2,
        "{position:?}/{size:?} moved the anchored face"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    assert!(
        probe.press("Tool_Snap", 6) && probe.press("MenuEntry_snap-collide", 20),
        "the Snap menu turns collisions off"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let (handle, _) = handle_at(&mut probe, "Scale", "X");
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * travel, handle.1 + ay * travel),
        4,
    );
    let (_, _, through) = transform(&host, near);
    assert!(
        through[0] > size[0] + 1.0,
        "with collisions off the face should have carried on: {through:?}"
    );
}

#[test]
#[ignore = "manual Studio performance measurement; set ASTERUNE_STUDIO_BENCH_PROJECT"]
fn studio_interaction_benchmark() {
    use std::time::Instant;
    let path = asterune_env::STUDIO_BENCH_PROJECT
        .string()
        .expect("benchmark project");
    let warmup = asterune_env::STUDIO_BENCH_WARMUP
        .string()
        .map(|value| value.parse::<usize>().expect("warmup frame count"))
        .unwrap_or(30);
    assert!(
        warmup >= 30,
        "Studio benchmark needs at least 30 warmup frames"
    );
    eprintln!("STUDIO_SETUP warmup_frames={warmup}");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(path).unwrap());
    let (id, position, size) = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        let node = arena
            .iter()
            .find(|n| {
                matches!(
                    n.component,
                    asterune_game_core::instance::InstanceComponent::Object(_)
                ) && n.name != "Baseplate"
            })
            .unwrap();
        let asterune_game_core::instance::InstanceComponent::Object(part) = &node.component else {
            unreachable!()
        };
        (
            node.id,
            part.frame.position.to_array(),
            part.size().to_array(),
        )
    };
    host.invoke("document.select", &json!({"ids": [id]}))
        .unwrap();
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), warmup, true).unwrap();
    assert!(probe.occupied);
    probe.accumulate();
    for name in ["Position", "Rotation", "Size"] {
        let mut samples = Vec::new();
        for frame in 0..150 {
            let mut value = match name {
                "Position" => position,
                "Size" => size,
                _ => [0.0; 3],
            };
            value[0] += (frame as f32 * 0.1).sin() * if name == "Size" { 0.1 } else { 5.0 };
            let start = Instant::now();
            host.invoke("document.command", &json!({ "command": { "command": "transform", "name": name, "edits": [{"id": id, "value": value}] } })).unwrap();
            let edit = start.elapsed().as_secs_f64() * 1000.0;
            probe.step(1);
            let total = start.elapsed().as_secs_f64() * 1000.0;
            if asterune_env::STUDIO_BENCH_TRACE.flag() {
                eprintln!(
                    "STUDIO_SAMPLE {name} frame={frame} edit_ms={edit:.4} total_ms={total:.4}"
                );
            }
            if frame >= 30 {
                samples.push((edit, total));
            }
        }
        samples.sort_by(|a, b| a.1.total_cmp(&b.1));
        eprintln!(
            "STUDIO_BENCH {name}: edit_mean_ms={:.3} step_mean_ms={:.3} p50_ms={:.3} p99_ms={:.3}",
            samples.iter().map(|s| s.0).sum::<f64>() / samples.len() as f64,
            samples.iter().map(|s| s.1).sum::<f64>() / samples.len() as f64,
            samples[samples.len() / 2].1,
            samples[samples.len() * 99 / 100].1
        );
    }
    for scenario in ["idle", "orbit"] {
        let mut steps = Vec::new();
        let mut frames = Vec::new();
        for frame in 0..150 {
            let start = Instant::now();
            if scenario == "orbit" {
                probe
                    .viewport("orbit", json!({"x": 1.0, "y": 0.1}))
                    .unwrap();
            }
            probe.step(1);
            let step = start.elapsed().as_secs_f64() * 1000.0;
            probe.submit_frame().unwrap();
            if frame >= 30 {
                steps.push(step);
                frames.push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        steps.sort_by(f64::total_cmp);
        frames.sort_by(f64::total_cmp);
        eprintln!(
            "STUDIO_BENCH {scenario}: step_p50_ms={:.3} submitted_p50_ms={:.3} submitted_p99_ms={:.3}",
            steps[60], frames[60], frames[118]
        );
        let passes = probe.gpu_passes();
        if !passes.is_empty() {
            let total: f32 = passes.iter().map(|(_, ms)| ms).sum();
            let top: Vec<String> = passes
                .iter()
                .take(8)
                .map(|(pass, ms)| format!("{pass}={ms:.2}"))
                .collect();
            eprintln!(
                "STUDIO_GPU {scenario}: total_ms={total:.2} {}",
                top.join(" ")
            );
        }
    }
    if let Some(path) = asterune_env::STUDIO_BENCH_CAPTURE.string() {
        probe.capture();
        image::save_buffer(
            path,
            probe.rgba.as_ref().unwrap(),
            1600,
            900,
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
    assert!(probe.logs.is_empty(), "{:?}", probe.logs);
}

#[test]
fn transform_stream_coalesces() {
    let mut project = scratch_project("transform-stream");
    let id = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    assert!(host.document_scene().is_some());
    host.invoke("document.select", &json!({"ids": [id]}))
        .unwrap();
    assert!(
        host.document_scene().is_none(),
        "selection must not rebuild the world"
    );
    for x in [10.0, 20.0] {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "transform",
                "name": "Position", "edits": [{"id": id, "value": [x, 2.0, 3.0]}]
            }}),
        )
        .unwrap();
    }
    assert!(
        host.document_scene().is_none(),
        "transforms must not serialize the world"
    );
    let poses = host.document_transforms();
    assert_eq!(poses.len(), 1);
    assert_eq!(poses[0].position, glam::Vec3::new(20.0, 2.0, 3.0));
    assert!(host.document_transforms().is_empty());
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "transform",
            "name": "Size", "edits": [{"id": id, "value": [2.0, 3.0, 4.0]}]
        }}),
    )
    .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    assert!(host.document_scene().is_some());
    assert!(
        host.document_transforms().is_empty(),
        "undo's snapshot wins over pending samples"
    );
}

#[test]
fn gizmo_moves_projector_and_light() {
    let mut project = scratch_project("marker-transform");
    let document = project.document_mut();
    let lamp = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    let light = document
        .insert_instance(ClassId::PointLight, Some(lamp))
        .unwrap();
    let decal = document
        .insert_object(Recipe::DecalProjector, None)
        .unwrap();
    let start = {
        let region = document.arena().region(decal).unwrap();
        (region.position.to_array(), region.size.to_array())
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    assert!(host.document_scene().is_some());

    host.invoke("document.select", &json!({"ids": [light]}))
        .unwrap();
    let rows = host.invoke("document.transforms", &json!({})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(
        rows[0]["id"].as_u64(),
        Some(lamp),
        "a lamp is moved by its part: {rows}"
    );

    host.invoke("document.select", &json!({"ids": [decal]}))
        .unwrap();
    let rows = host.invoke("document.transforms", &json!({})).unwrap();
    assert_eq!(rows[0]["id"].as_u64(), Some(decal), "{rows}");
    for (name, value) in [
        ("Size", [6.0, 2.0, 4.0]),
        ("Position", [3.0, 1.0, -2.0]),
        ("Rotation", [0.0, 90.0, 0.0]),
    ] {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "transform",
                "name": name, "edits": [{"id": decal, "value": value}]
            }}),
        )
        .unwrap();
    }
    assert!(
        host.document_scene().is_none(),
        "a transform must not serialize the world"
    );
    let poses = host.document_transforms();
    assert_eq!(poses.len(), 1, "the viewport hears of the projector");
    assert_eq!(poses[0].position, glam::Vec3::new(3.0, 1.0, -2.0));
    assert_eq!(poses[0].size, glam::Vec3::new(6.0, 2.0, 4.0));
    let read = |host: &StudioHost| {
        let project = host.project.borrow();
        let region = project.document().arena().region(decal).unwrap();
        (region.position.to_array(), region.size.to_array())
    };
    assert_eq!(read(&host), ([3.0, 1.0, -2.0], [6.0, 2.0, 4.0]));
    for _ in 0..3 {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "undo" } }),
        )
        .unwrap();
    }
    assert_eq!(read(&host), start, "undo puts it back");
}

#[test]
fn light_marker_selects_light() {
    use asterune_game_core::instance::ClassId;
    let mut project = scratch_project("markers");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a part to hang a lamp from");
    let lamp = project
        .document_mut()
        .insert_instance(ClassId::PointLight, Some(part))
        .expect("a lamp");
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the marker integration");
        return;
    }
    probe.step(10);
    let marker = probe.rect("Marker_light").expect("the lamp wears a glyph");
    let centre = (marker[0] + marker[2] / 2.0, marker[1] + marker[3] / 2.0);
    probe.click_scene(centre.0, centre.1, 10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(selection, [lamp], "a click on the glyph takes the lamp");

    probe.step(10);
    assert!(probe.gizmo_shown(), "a selected lamp has handles");
    let x_of = |host: &StudioHost| {
        geometry::object_of(host.project.borrow().document().arena(), part)
            .map(|value| value.frame.position.x)
            .unwrap()
    };
    let before = x_of(&host);
    let (handle, (ax, ay)) = handle_at(&mut probe, "Move", "X");
    drag_in_view(
        &mut probe,
        handle,
        (handle.0 + ax * 200.0, handle.1 + ay * 200.0),
        4,
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        x_of(&host) > before + 0.5,
        "the lamp's part moved along X: {before} -> {}",
        x_of(&host)
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    probe.step(10);
    let marker = probe.rect("Marker_light").expect("the lamp wears a glyph");
    let centre = (marker[0] + marker[2] / 2.0, marker[1] + marker[3] / 2.0);

    probe.click_scene(centre.0 + 16.0, centre.1, 10);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(selection, [part], "a click beside it takes the part");

    assert!(probe.press("Tab_View", 10), "the tab row has a View tab");
    assert!(
        probe.press("Ribbon_markers", 10),
        "the View tab's Display group has Icons"
    );
    assert!(
        probe.rect("Marker_light").is_none(),
        "no glyph once they are off"
    );
    assert!(
        probe.press("Camera_Show", 6) && probe.press("MenuEntry_show-markers", 10),
        "the viewport's Show menu has Icons"
    );
    assert!(
        probe.rect("Marker_light").is_some(),
        "Show brought the glyph back"
    );
}

#[test]
fn object_with_two_box_components_has_two_markers() {
    use asterune_game_core::instance::object::{ComponentKind, Recipe};
    let mut project = scratch_project("two-markers");
    let document = project.document_mut();
    let room = document
        .insert_object(Recipe::ReflectionProbe, None)
        .expect("a reflection probe");
    document
        .add_builtin([room], ComponentKind::LightProbeVolume)
        .expect("a light probe volume on the same Object");
    document.set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the marker integration");
        return;
    }
    probe.step(10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let [left, _, width, _] = probe.rect("Marker_probe").expect("the probe's marker");
    let [other, _, other_width, _] = probe
        .rect("Marker_probe-grid")
        .expect("the probe volume's marker");
    assert!(
        left + width <= other || other + other_width <= left,
        "the markers overlap: {left}+{width} and {other}+{other_width}"
    );
}

#[test]
#[ignore]
fn marker_capture() {
    use asterune_game_core::instance::ClassId;
    use serde_json::json;

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the marker captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    let mut project = scratch_project("marker-capture");
    let document = project.document_mut();
    let part = |document: &mut crate::StudioDocument, position: [f64; 3], size: [f64; 3]| {
        let id = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a part");
        properties::set(document, id, "Size", &json!(size)).expect("size");
        properties::set(document, id, "Position", &json!(position)).expect("position");
        id
    };
    let floor = part(document, [0.0, -0.5, 0.0], [48.0, 1.0, 48.0]);
    let _ = floor;
    let post = part(document, [-8.0, 4.0, 0.0], [1.0, 8.0, 1.0]);
    let lamp = document
        .insert_instance(ClassId::PointLight, Some(post))
        .expect("lamp");
    let beam = part(document, [0.0, 7.0, -6.0], [2.0, 1.0, 2.0]);
    document
        .insert_instance(ClassId::SpotLight, Some(beam))
        .expect("spot");
    let panel = part(document, [8.0, 4.0, -6.0], [4.0, 3.0, 0.5]);
    document
        .insert_instance(ClassId::SurfaceLight, Some(panel))
        .expect("panel");
    let speaker = part(document, [8.0, 1.0, 4.0], [1.0, 2.0, 1.0]);
    document
        .insert_instance(ClassId::Sound, Some(speaker))
        .expect("sound");
    let torch = part(document, [-8.0, 0.5, 6.0], [1.0, 1.0, 1.0]);
    document
        .insert_instance(ClassId::ParticleEmitter, Some(torch))
        .expect("emitter");
    let camera = document
        .insert_instance(ClassId::Camera, None)
        .expect("a camera");
    let _ = properties::set(document, camera, "Position", &json!([4.0, 5.0, 14.0]));
    let mut decal = None;
    for (recipe, position) in [
        (Recipe::DecalProjector, [0.0, 0.0, 4.0]),
        (Recipe::FogVolume, [12.0, 2.0, 12.0]),
        (Recipe::ReflectionProbe, [-12.0, 4.0, -10.0]),
    ] {
        let id = document.insert_object(recipe, None).expect("a box");
        let _ = properties::set(document, id, "Position", &json!(position));
        decal = decal.or(Some(id));
    }
    document.set_selection([lamp]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the marker captures");
        return;
    }
    probe.step(30);
    let _ = probe.viewport("viewport.frameAll", json!({}));
    probe.step(120);
    std::fs::create_dir_all(&dir).expect("capture dir");
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join("studio-markers.png");
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
    host.invoke("document.select", &json!({ "ids": [decal] }))
        .expect("select the projector");
    assert!(probe.press("Tool_Scale", 10) || probe.press("Ribbon_scale", 10));
    probe.step(30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
        let path = dir.join("studio-markers-projector.png");
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
}

#[test]
fn inserted_volume_placed_on_surface() {
    let project = scratch_project("volume-surface");
    let host = StudioHost::new(project);
    let insert = |recipe: &str, point: [f32; 3], normal: [f32; 3]| {
        let id = host
            .invoke(
                "document.command",
                &json!({ "command": { "command": "insertObject", "recipe": recipe,
                    "surface": { "point": point, "normal": normal } } }),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let project = host.project.borrow();
        project.document().arena().region(id).unwrap()
    };
    for (recipe, height) in [
        ("FogVolume", 3.0),
        ("ReflectionProbe", 4.0),
        ("LightProbeVolume", 4.0),
        ("EntitySpawner", 10.0),
    ] {
        let placed = insert(recipe, [10.0, 0.0, 5.0], [0.0, 1.0, 0.0]);
        assert!(
            placed
                .position
                .distance(glam::Vec3::new(10.0, height * 0.5, 5.0))
                < 1e-3,
            "{recipe} rests on the floor under the pointer, not at {:?}",
            placed.position
        );
    }

    let placed = insert("DecalProjector", [-4.0, 3.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(placed.position.distance(glam::Vec3::new(-4.0, 3.0, 0.0)) < 1e-3);
    assert!(
        (placed.rotation * glam::Vec3::Y).distance(glam::Vec3::X) < 1e-3,
        "the projector looks into the wall it was dropped on"
    );
}

#[test]
#[ignore]
fn gizmo_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the gizmo captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let mut project = scratch_project("gizmo-capture");
    let document = project.document_mut();
    let part = |document: &mut crate::StudioDocument, position: [f64; 3], size: [f64; 3]| {
        let id = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a part");
        properties::set(document, id, "Size", &json!(size)).expect("size");
        properties::set(document, id, "Position", &json!(position)).expect("position");
        id
    };
    let _floor = part(document, [0.0, -0.5, 0.0], [64.0, 1.0, 64.0]);
    let block = part(document, [0.0, 1.0, 0.0], [4.0, 2.0, 2.0]);
    document.set_selection([block]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the gizmo capture");
        return;
    }
    probe
        .viewport("frameSelection", json!({}))
        .expect("the camera frames the block");
    probe.step(60);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let shoot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        let Some(rgba) = probe.rgba.take() else {
            return;
        };
        let frame = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let hole = probe.rect(VIEWPORT_FRAME).unwrap_or([0.0; 4]);
        let gizmo = probe
            .viewport("viewport.gizmo", json!({ "tool": "Move" }))
            .unwrap_or_default();
        let centre = (
            hole[0] + gizmo["origin"]["x"].as_f64().unwrap_or(400.0) as f32,
            hole[1] + gizmo["origin"]["y"].as_f64().unwrap_or(300.0) as f32,
        );
        let (w, h) = (420u32, 360u32);
        let left = (centre.0 as i64 - i64::from(w) / 2).clamp(0, 1600 - i64::from(w)) as u32;
        let top = (centre.1 as i64 - i64::from(h) / 2).clamp(0, 900 - i64::from(h)) as u32;
        let crop = image::imageops::crop_imm(&frame, left, top, w, h).to_image();
        let zoomed =
            image::imageops::resize(&crop, w * 2, h * 2, image::imageops::FilterType::Nearest);
        zoomed.save(dir.join(format!("{name}.png"))).expect("save");
        frame
            .save(dir.join(format!("{name}-frame.png")))
            .expect("save");
        eprintln!("wrote {name}");
    };
    for tool in ["Move", "Rotate", "Scale"] {
        assert!(probe.press(&format!("Tool_{tool}"), 20));
        probe.mouse_move((10.0, 890.0), 4);
        shoot(&mut probe, &format!("gizmo-{}", tool.to_lowercase()));
        let hovered = if tool == "Rotate" { "Z" } else { "X" };
        let (at, (ax, ay)) = handle_at(&mut probe, tool, hovered);
        probe.mouse_move(at, 4);
        shoot(&mut probe, &format!("gizmo-{}-hover", tool.to_lowercase()));
        probe.mouse_down(at, 4);
        let to = if tool == "Rotate" {
            (at.0 + 70.0, at.1 + 50.0)
        } else {
            (at.0 + ax * 70.0, at.1 + ay * 70.0)
        };
        probe.mouse_move(((at.0 + to.0) / 2.0, (at.1 + to.1) / 2.0), 4);
        probe.mouse_move(to, 4);
        shoot(&mut probe, &format!("gizmo-{}-drag", tool.to_lowercase()));
        probe.mouse_up(4);
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "undo" } }),
        )
        .expect("the document undoes");
        probe.step(10);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn document_guis_are_drawn_in_view() {
    let mut project = scratch_project("document-guis");
    let document = project.document_mut();
    let wall = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall");
    properties::set(document, wall, "Geometry.Size", &json!([8.0, 8.0, 1.0])).expect("size");
    let surface = document
        .insert_instance(ClassId::SurfaceGui, Some(wall))
        .expect("a SurfaceGui");
    properties::set(document, surface, "Face", &json!("Front")).expect("face");
    let red = document
        .insert_instance(ClassId::Frame, Some(surface))
        .expect("its frame");
    properties::set(document, red, "Size", &json!([1.0, 0, 1.0, 0])).expect("fills it");
    properties::set(document, red, "BackgroundColor", &json!([255, 0, 0])).expect("red");
    let post = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a post");
    properties::set(document, post, "Position", &json!([14.0, 0.0, 0.0])).expect("aside");
    let billboard = document
        .insert_instance(ClassId::BillboardGui, Some(post))
        .expect("a BillboardGui");
    properties::set(document, billboard, "Size", &json!([0.0, 160, 0.0, 80])).expect("size");
    properties::set(document, billboard, "ViewOffset", &json!([0.0, 4.0, 0.0])).expect("up");
    let green = document
        .insert_instance(ClassId::Frame, Some(billboard))
        .expect("its frame");
    properties::set(document, green, "Size", &json!([1.0, 0, 1.0, 0])).expect("fills it");
    properties::set(document, green, "BackgroundColor", &json!([0, 255, 0])).expect("green");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the document GUI capture");
        return;
    }
    probe
        .viewport(
            "lookAt",
            json!({ "eye": [7.0, 2.0, -34.0], "focus": [7.0, 1.0, 0.0], "now": true }),
        )
        .expect("the camera looks at the front faces");
    let count = |probe: &mut ShellProbe| {
        probe.step(30);
        probe.capture();
        let rgba = probe.rgba.take().expect("a frame");
        let hole = probe.rect(VIEWPORT_FRAME).expect("the hole");
        let widget = probe.rect("AxisWidget").unwrap_or([0.0; 4]);
        let (mut reds, mut greens) = (0, 0);
        for y in hole[1] as usize..(hole[1] + hole[3]) as usize {
            for x in hole[0] as usize..(hole[0] + hole[2]) as usize {
                let (fx, fy) = (x as f32, y as f32);
                if fx >= widget[0]
                    && fx < widget[0] + widget[2]
                    && fy >= widget[1]
                    && fy < widget[1] + widget[3]
                {
                    continue;
                }
                let at = (y * 1600 + x) * 4;
                let [r, g, b] = [rgba[at], rgba[at + 1], rgba[at + 2]].map(i32::from);
                if r > 150 && g < 80 && b < 80 {
                    reds += 1;
                }
                if g > 150 && r < 100 && b < 100 {
                    greens += 1;
                }
            }
        }
        (reds, greens)
    };
    let (reds, greens) = count(&mut probe);
    assert!(
        reds > 2000,
        "the SurfaceGui covers its face: {reds} red pixels"
    );
    assert!(
        greens > 2000,
        "the BillboardGui stands over its part: {greens} green pixels"
    );

    probe
        .viewport("setGuis", json!({ "visible": false }))
        .expect("the view hides GUIs");
    let (reds, greens) = count(&mut probe);
    assert_eq!((reds, greens), (0, 0), "hidden, neither is drawn");
}

#[test]
fn routed_click_and_band_select() {
    let mut project = scratch_project("routed-select");
    let mut parts = Vec::new();
    for offset in 0..3 {
        let id = project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("something to catch");
        project
            .document_mut()
            .set_reflected_property(
                id,
                "Position",
                asterune_game_core::reflection::Variant::Vector3([
                    offset as f32 * 8.0 - 8.0,
                    10.0,
                    0.0,
                ]),
            )
            .expect("space the parts out");
        parts.push(id);
    }
    project.document_mut().set_selection([]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the routed selection");
        return;
    }
    let capture = asterune_env::CAPTURE.os().map(std::path::PathBuf::from);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        let Some(dir) = &capture else { return };
        std::fs::create_dir_all(dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
        }
    };
    let hole = probe.rect("EngineViewport").expect("the hole is mounted");
    let mut on_part = None;
    'search: for row in 1..20 {
        for column in 1..30 {
            let at = (
                hole[0] + hole[2] * column as f32 / 30.0,
                hole[1] + hole[3] * row as f32 / 20.0,
            );
            if let Some(id) = probe.pick(at.0, at.1)
                && parts.contains(&id)
            {
                on_part = Some((at, id));
                break 'search;
            }
        }
    }
    let (at, id) = on_part.expect("a part is in view");
    probe.mouse_down(at, 4);
    probe.mouse_up(8);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(selection, [id], "the click chose the part under it");
    shoot(&mut probe, "routed-00-clicked.png");

    let corner = (hole[0] + 12.0, hole[1] + 12.0);
    let opposite = (hole[0] + hole[2] - 12.0, hole[1] + hole[3] - 12.0);
    assert!(
        probe.pick(corner.0, corner.1).is_none(),
        "the band starts on nothing"
    );
    probe.mouse_down(corner, 4);
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        probe.mouse_move(
            (
                corner.0 + (opposite.0 - corner.0) * t,
                corner.1 + (opposite.1 - corner.1) * t,
            ),
            2,
        );
    }
    assert!(
        probe.holds("ViewportMarquee"),
        "the band is drawn while dragging"
    );
    shoot(&mut probe, "routed-01-band.png");
    probe.mouse_up(8);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    for part in &parts {
        assert!(
            selection.contains(part),
            "the band missed {part}: {selection:?}"
        );
    }
    assert!(
        !probe.holds("ViewportMarquee"),
        "the band went with the release"
    );
    shoot(&mut probe, "routed-02-selected.png");
}

#[test]
fn selection_hud_stays_in_view() {
    let mut project = scratch_project("hud-edges");
    let block = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    project.document_mut().set_selection(Some(block));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the HUD placement");
        return;
    }
    probe.step(10);
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let mut seen = 0;
    for (which, dx, dy) in [
        ("right", 1.0, 0.0),
        ("left", -1.0, 0.0),
        ("down", 0.0, 1.0),
        ("up", 0.0, -1.0),
    ] {
        let mut moved = 0;
        for step in 0..60 {
            probe
                .viewport("pan", json!({ "x": dx * 15.0, "y": dy * 15.0 }))
                .expect("the camera pans");
            moved += 1;
            probe.step(3);
            let Some(hud) = probe.rect("SelectionHud") else {
                continue;
            };
            seen += 1;
            assert!(
                hud[0] >= hole[0] + 4.0
                    && hud[0] + hud[2] <= hole[0] + hole[2] - 4.0
                    && hud[1] >= hole[1] + 4.0
                    && hud[1] + hud[3] <= hole[1] + hole[3] - 4.0,
                "panned {which} {step} steps: the HUD {hud:?} is inside the view {hole:?}"
            );
        }
        for _ in 0..moved {
            probe
                .viewport("pan", json!({ "x": -dx * 15.0, "y": -dy * 15.0 }))
                .expect("the camera pans back");
        }
        probe.step(3);
    }
    assert!(
        seen > 20,
        "the HUD showed while the block was in view ({seen} times)"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn view_menu_selects_listed_views() {
    super::tasks::run_feature_spec(include_str!("viewport_feature.astra"), "viewport_feature");
}

#[test]
fn axis_widget_and_view_modes_place_choices() {
    super::tasks::run_feature_spec(
        include_str!("axis_widget_feature.astra"),
        "axis_widget_feature",
    );
}

#[test]
fn initial_view_contains_scene() {
    super::tasks::run_feature_spec(
        include_str!("viewport_opening_feature.astra"),
        "viewport_opening_feature",
    );
}

#[test]
fn axis_widget_turns_editor_camera() {
    let mut project = scratch_project("axis-widget");
    project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    let state = |probe: &mut ShellProbe| {
        probe
            .viewport("state", json!({}))
            .expect("the view's state")
    };
    let widget = probe.rect("AxisWidget").expect("the widget is drawn");
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    assert!(
        widget[0] + widget[2] <= hole[0] + hole[2] && widget[0] > hole[0] + hole[2] / 2.0,
        "the widget {widget:?} sits in the view's right half {hole:?}"
    );

    assert!(probe.press("AxisWidget_Right", 40));
    assert_eq!(
        state(&mut probe)["view"],
        "Right",
        "the X end looks from +X"
    );
    let right = probe.rect("AxisWidget_Right").expect("the X end");
    let centre = [widget[0] + widget[2] / 2.0, widget[1] + 42.0];
    assert!(
        (right[0] + right[2] / 2.0 - centre[0]).abs() < 4.0,
        "looking along X, its end sits at the centre ({right:?}, centre {centre:?})"
    );
    assert!(probe.press("AxisWidget_Right", 40));
    assert_eq!(
        state(&mut probe)["view"],
        "Left",
        "again: from the other side"
    );

    let before = state(&mut probe)["camera"].clone();
    assert!(probe.drag("AxisWidget_Orbit", (10.0, 10.0), (70.0, 10.0), 3));
    probe.step(10);
    let after = state(&mut probe);
    assert_ne!(after["camera"], before, "dragging the widget orbits");
    assert!(after["view"].is_null(), "and leaves the preset");

    let projection = |probe: &mut ShellProbe| state(probe)["orthographic"].as_bool();
    assert_eq!(projection(&mut probe), Some(false));
    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-ortho", 6),
        "the Camera menu switches projection"
    );
    assert_eq!(projection(&mut probe), Some(true));
    assert!(
        probe
            .text_under("Camera_Camera")
            .iter()
            .any(|line| line == "Ortho"),
        "and its button says so: {:?}",
        probe.text_under("Camera_Camera")
    );
    assert!(
        probe.holds("AxisWidget_Right"),
        "the widget stays drawn through the shell's redraw"
    );

    assert!(
        probe.press("Camera_ViewMode", 4),
        "the toolbar offers view modes"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("axis-widget.png")).unwrap();
        }
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn mesh_stats_follow_selection() {
    let mut project = scratch_project("mesh-stats");
    let block = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    assert!(
        !probe.holds("MeshStats_triangles"),
        "nothing selected, nothing to say"
    );
    host.invoke("document.select", &json!({ "ids": [block] }))
        .expect("select");
    probe.step(10);
    assert!(
        probe.holds("MeshStats_triangles") && !probe.holds("MeshStats_size"),
        "the selection's stats, on one line"
    );
    assert!(probe.press("MeshStats_More", 6), "the line opens");
    assert!(probe.holds("MeshStats_size"), "for the rest");
    let stats = probe.viewport("meshStats", json!({})).expect("the stats");
    assert_eq!(stats["objects"], 1);
    assert!(
        stats["full"]["triangles"]
            .as_u64()
            .is_some_and(|tris| tris >= 12),
        "a block: {stats}"
    );
    assert_eq!(stats["colliders"], json!(["Exact"]));
    assert!(probe.press("MeshStats_Lod", 4), "the level menu opens");
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("mesh-stats.png")).unwrap();
        }
    }
    host.invoke("document.select", &json!({ "ids": [] }))
        .expect("deselect");
    probe.step(10);
    assert!(
        !probe.holds("MeshStats_triangles"),
        "gone with the selection"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn tools_panel_follows_selection_and_agents_run_commands() {
    let mut project = scratch_project("tools-panel");
    let settings = project.root().join("studio-settings.json");
    std::fs::write(&settings, r#"{"mcp.enabled": true}"#).unwrap();
    crate::settings::pin_for_test(Some(settings.clone()));
    let block = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    let text = |answer: Value| {
        answer["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let listed = text(
        host.mcp_call("commands", &json!({ "action": "list", "query": "tool" }))
            .expect("list"),
    );
    assert!(
        listed.contains(r#""id":"tools.show""#),
        "agents see Studio's commands: {listed}"
    );
    let refused = host.mcp_call("commands", &json!({ "action": "run", "id": "no.such" }));
    assert!(refused.is_err(), "unknown ids are refused");
    assert!(
        probe.holds("ToolsPanel"),
        "the default layout shows the panel"
    );
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "layout.closePanel", "target": "Tools" }),
    )
    .expect("close");
    probe.step(6);
    assert!(!probe.holds("ToolsPanel"), "closed");
    host.mcp_call("commands", &json!({ "action": "run", "id": "tools.show" }))
        .expect("run");
    probe.step(6);
    assert!(probe.holds("ToolsPanel"), "an agent's run takes effect");
    let results = text(
        host.mcp_call("commands", &json!({ "action": "results" }))
            .expect("results"),
    );
    assert!(
        results.contains(r#""id":"tools.show","ran":true"#),
        "and is reported: {results}"
    );
    assert!(
        probe.holds("ToolsEmpty"),
        "nothing selected: it says what to select"
    );
    host.invoke("document.select", &json!({ "ids": [block] }))
        .expect("select");
    probe.step(10);
    assert!(
        probe.holds("ToolRun_make-editable"),
        "a primitive can be made editable"
    );
    assert!(
        probe.holds("ToolRun_wireframe") && !probe.holds("ToolRun_lod-1"),
        "a primitive has no levels"
    );
    assert!(probe.press("ToolPin_wireframe", 6), "pin");
    assert!(probe.holds("ToolsHeading_pinned"), "a pinned section");
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("tools-panel.png")).unwrap();
        }
    }
    drop(probe);
    crate::settings::flush();
    let saved = std::fs::read_to_string(&settings).unwrap_or_default();
    crate::settings::pin_for_test(None);
    assert!(
        saved.contains("tools.settings") && saved.contains("wireframe"),
        "pins are kept: {saved}"
    );
}

#[test]
fn viewport_menus_show_overlays_save_views_and_light_scene() {
    let mut project = scratch_project("viewport-menus");
    let settings = project.root().join("studio-settings.json");
    std::fs::write(&settings, "{}").unwrap();
    crate::settings::pin_for_test(Some(settings.clone()));
    let document = project.document_mut();
    let block = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    properties::set(document, block, "Position", &json!([0.0, 2.0, 0.0])).expect("position");
    let rig = document
        .insert_instance(ClassId::Object, None)
        .expect("a rig");
    document.rename(rig, "Shot").expect("name it");
    properties::set(document, rig, "Position", &json!([6.0, 3.0, 8.0])).expect("position");
    document.add_components(&[rig], "CameraRig").expect("a rig");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    let state = |probe: &mut ShellProbe| probe.viewport("state", json!({})).expect("state");

    assert!(probe.press("Camera_Show", 6), "Show opens");
    assert!(probe.press("MenuEntry_show-bounds", 6), "Bounds");
    assert_eq!(
        state(&mut probe)["shown"]["bounds"],
        true,
        "the engine draws them"
    );
    assert!(
        probe.press("Camera_Show", 6) && probe.press("MenuEntry_show-names", 12),
        "Names"
    );
    assert!(
        probe.holds(&format!("NameTag_{block}")),
        "the block's name is over it"
    );
    assert!(
        probe.press("Camera_Show", 6) && probe.press("MenuEntry_show-grid", 6),
        "the grid, off"
    );
    assert_eq!(state(&mut probe)["grid"], false);

    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-save", 6),
        "Save view"
    );
    let saved = probe.viewport("camera", json!({})).expect("camera")["eye"].clone();
    probe
        .viewport(
            "lookAt",
            json!({ "eye": [40.0, 40.0, 40.0], "focus": [0.0, 0.0, 0.0], "now": true }),
        )
        .expect("move");
    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-view-1", 90),
        "back to it"
    );
    let eye = probe.viewport("camera", json!({})).expect("camera")["eye"].clone();
    let near = |a: &Value, b: &Value| {
        (0..3).all(|i| (a[i].as_f64().unwrap() - b[i].as_f64().unwrap()).abs() < 0.05)
    };
    assert!(near(&eye, &saved), "the saved view: {eye} vs {saved}");
    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-look", 6),
        "Look through"
    );
    assert!(
        probe.press(&format!("MenuEntry_camera-look-{rig}"), 10),
        "the rig"
    );
    assert_eq!(
        state(&mut probe)["pilot"]["id"],
        rig,
        "the view is the rig's"
    );
    assert!(probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-look-stop", 6));
    assert!(
        state(&mut probe)["pilot"].is_null(),
        "and the editor's again"
    );
    let near_clip = |probe: &mut ShellProbe| {
        probe.viewport("feel", json!({})).expect("feel")["near"]
            .as_f64()
            .unwrap() as f32
    };
    assert_eq!(near_clip(&mut probe), 0.001);
    assert!(probe.press("Camera_Camera", 6), "Camera");
    assert!(
        probe.press("MenuEntry_camera-near", 6) && probe.press("MenuEntry_camera-near-0.5", 6),
        "near clip"
    );
    assert_eq!(near_clip(&mut probe), 0.5);

    assert!(
        probe.press("Camera_Environment", 6) && probe.press("MenuEntry_env-studio", 6),
        "Studio light"
    );
    assert!(probe.press("Camera_Environment", 6) && probe.press("MenuEntry_env-elevation", 6));
    assert!(probe.press("MenuEntry_env-elevation-25", 6), "a low sun");
    let look = probe.viewport("look", json!({})).expect("look");
    assert_eq!(
        (look["studio"].clone(), look["sunElevation"].clone()),
        (json!(true), json!(25.0)),
        "{look}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.press("Camera_Show", 6);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("viewport-menus.png")).unwrap();
        }
    }
    drop(probe);
    crate::settings::flush();
    let saved = std::fs::read_to_string(&settings).unwrap_or_default();
    crate::settings::pin_for_test(None);
    let saved: Value = serde_json::from_str(&saved).expect("settings JSON");
    assert_eq!(
        saved["viewport.settings"]["shown"]["names"], true,
        "kept: {saved}"
    );
    assert_eq!(
        saved["viewport.settings"]["look"]["studio"], true,
        "kept: {saved}"
    );
    assert_eq!(
        saved["viewport.settings"]["views"]
            .as_object()
            .map(|views| views.len()),
        Some(1),
        "a scene's views: {saved}"
    );
    assert_eq!(saved["camera.near"], 0.5, "the clip plane is a setting");
}

#[test]
fn tools_are_listed_for_selection_and_found_by_search() {
    super::tasks::run_feature_spec(include_str!("tools_feature.astra"), "tools_feature");
}

#[test]
fn rig_supports_preview_and_pilot() {
    let mut project = scratch_project("rig-preview");
    let document = project.document_mut();
    let block = |document: &mut StudioDocument, position: [f64; 3], size: [f64; 3]| {
        let id = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a block");
        properties::set(document, id, "Size", &json!(size)).expect("size");
        properties::set(document, id, "Position", &json!(position)).expect("position");
        id
    };
    let _floor = block(document, [0.0, -0.5, 0.0], [64.0, 1.0, 64.0]);
    let subject = block(document, [0.0, 1.0, 0.0], [2.0, 2.0, 2.0]);
    let rig = document
        .insert_instance(ClassId::Object, None)
        .expect("a rig");
    document.rename(rig, "Shot").expect("name it");
    properties::set(document, rig, "Position", &json!([4.0, 3.0, 10.0])).expect("position");
    document.add_components(&[rig], "CameraRig").expect("a rig");
    document.add_components(&[rig], "LookAt").expect("aimed");
    properties::set(document, rig, "LookAt.Target", &json!(subject)).expect("at the block");
    document.set_selection([rig]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the rig preview");
        return;
    }
    probe.step(10);
    let capture = asterune_env::CAPTURE.os().map(std::path::PathBuf::from);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        let Some(dir) = &capture else { return };
        std::fs::create_dir_all(dir).expect("capture dir");
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
        }
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(dir.join(name))
                .expect("save");
        }
    };
    let hole = probe.rect(VIEWPORT_FRAME).expect("the view");
    let caption = probe
        .rect("RigPreviewCaption")
        .expect("the preview is labelled");
    assert!(
        caption[0] > hole[0] + hole[2] * 0.5 && caption[1] > hole[1] + hole[3] * 0.5,
        "the caption {caption:?} is over the preview, bottom right of {hole:?}"
    );
    let state = probe.viewport("viewport.state", json!({})).expect("state");
    assert_eq!(state["rigPreview"]["id"], json!(rig));
    shoot(&mut probe, "rig-preview.png");

    let position = |host: &StudioHost| {
        let project = host.project.borrow();
        match &project.document().arena().get(rig).unwrap().component {
            asterune_game_core::instance::InstanceComponent::Object(object) => {
                object.frame.position
            }
            _ => unreachable!(),
        }
    };
    let before = position(&host);
    assert!(probe.press("RigPreviewPilot", 10), "Pilot");
    assert!(
        probe.rect("PilotBanner").is_some(),
        "a banner says what is piloted"
    );
    assert!(probe.rect("RigPreviewCaption").is_none());
    for _ in 0..6 {
        probe
            .viewport("pan", json!({ "x": 20.0, "y": 0.0 }))
            .expect("the view pans");
        probe.step(3);
    }
    shoot(&mut probe, "rig-pilot.png");
    let moved = position(&host);
    assert!(
        moved.distance(before) > 0.1,
        "moving the view moved the rig: {before} -> {moved}"
    );
    assert!(probe.press("PilotStop", 10), "Stop");
    assert!(probe.rect("PilotBanner").is_none());
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    probe.step(4);
    assert!(
        position(&host).distance(before) < 1e-4,
        "Pilot was one undo step"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn texture_graph_renders_live_previews_and_drags_cards() {
    let project = scratch_project("texture-graph-panel");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "texgraph.new", "target": "Material" }),
    )
    .expect("run");
    probe.step(16);
    assert!(
        probe.holds("TextureGraphPanel") && probe.holds("NodeCanvas"),
        "the panel shows the new graph: logs {:?}",
        probe.logs
    );
    for card in ["Node_1", "Node_3", "Node_5", "Node_7"] {
        assert!(probe.holds(card), "{card} is drawn");
    }
    let sample = |probe: &mut ShellProbe| -> [u8; 4] {
        for _ in 0..6 {
            probe.capture();
            probe.step(2);
        }
        probe.capture();
        let card = probe.rect("Node_3").expect("placed");
        let (x, y) = (card[0] + card[2] * 0.5, card[1] + card[3] * 0.6);
        let rgba = probe.rgba.as_ref().expect("captured");
        let index = ((y as usize) * 1600 + x as usize) * 4;
        rgba[index..index + 4].try_into().unwrap()
    };
    let brown = sample(&mut probe);
    assert!(
        brown[0] > brown[2] + 10 && brown[0] > 30,
        "the ramp's brown on BaseColor's card: {brown:?}"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        if let Some(rgba) = probe.rgba.clone() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("texture-graph-panel.png")).unwrap();
        }
    }

    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Red", "edits": [{ "op": "set", "id": 2, "name": "stops", "value": [
            { "at": 0, "color": [1, 0, 0, 1] }, { "at": 1, "color": [1, 0, 0, 1] } ] }] }),
    )
    .expect("edit");
    probe.step(6);
    let red = sample(&mut probe);
    assert!(
        red[0] > 200 && red[1] < 60 && red[2] < 60,
        "red after the edit: {red:?}"
    );

    assert_eq!(
        probe.content("SubjectClass").as_deref(),
        Some("Texture graph · 1024 × 1024"),
        "the open graph is the Inspector's"
    );
    assert!(probe.holds("Group_Parameters") && probe.holds("Group_Outputs"));
    if let Some(dir) = asterune_env::CAPTURE.os() {
        probe.capture();
        if let Some(rgba) = probe.rgba.clone() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(std::path::PathBuf::from(dir).join("texture-graph-graph.png"))
                .unwrap();
        }
    }

    let before = probe.rect("Node_1").expect("placed");
    let grip = (before[0] + before[2] * 0.5, before[1] + 4.0);
    assert!(probe.drag("NodePaint", grip, grip, 4));
    probe.step(4);
    assert!(
        probe.holds("TexGraphPicture") && probe.holds("Group_Values"),
        "the chosen node's picture and values: {:?}",
        probe.content("SubjectClass")
    );
    assert_eq!(
        probe.content("SubjectClass").as_deref(),
        Some("Generate node · Texture graph"),
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        probe.capture();
        if let Some(rgba) = probe.rgba.clone() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(std::path::PathBuf::from(dir).join("texture-graph-node.png"))
                .unwrap();
        }
    }
    assert!(
        probe.submit("Field_octaves", "3", 10),
        "octaves in the Inspector"
    );
    let octaves = |host: &StudioHost| -> Value {
        let view: Value = host.invoke("texgraph.view", &json!({})).expect("view");
        view["nodes"]
            .as_array()
            .and_then(|nodes| nodes.iter().find(|node| node["id"] == 1))
            .map(|node| node["values"]["octaves"].clone())
            .unwrap_or(Value::Null)
    };
    assert_eq!(
        octaves(&host).as_f64(),
        Some(3.0),
        "an Inspector edit reaches the graph"
    );
    assert!(probe.drag("NodePaint", grip, (grip.0 + 60.0, grip.1 + 40.0), 8));
    probe.step(6);
    let after = probe.rect("Node_1").expect("placed");
    assert!(
        (after[0] - before[0] - 60.0).abs() < 14.0 && (after[1] - before[1] - 40.0).abs() < 14.0,
        "moved with the pointer: {before:?} → {after:?}"
    );
    let view: Value = host.invoke("texgraph.view", &json!({})).expect("view");
    let noise = view["nodes"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["id"] == 1))
        .expect("noise");
    assert!(
        noise["at"][0].as_f64().unwrap() > -480.0,
        "the move reached the file: {noise}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn texture_graph_edits_choose_nodes_and_follow_host() {
    super::tasks::run_feature_spec(include_str!("texgraph_feature.astra"), "texgraph_feature");
}

#[test]
fn asset_workspace_opens_tabs_draws_in_view_and_moves_camera() {
    super::tasks::run_feature_spec(
        include_str!("asset_workspace_feature.astra"),
        "asset_workspace_feature",
    );
}

#[test]
fn image_view_displays_sources_and_picks_uv_faces() {
    super::tasks::run_feature_spec(include_str!("imageview_feature.astra"), "imageview_feature");
}

#[test]
fn image_view_caches_worker_generated_preview() {
    let project = scratch_project("image-view-large");
    let images = project.root().join("assets/Images");
    std::fs::create_dir_all(&images).unwrap();
    let mut seed = 7u32;
    let noise = image::RgbaImage::from_fn(1024, 1024, |_, _| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [r, g, b, _] = seed.to_le_bytes();
        image::Rgba([r, g, b, 255])
    });
    noise.save(images.join("noise.png")).unwrap();
    let corner = noise.get_pixel(0, 0).0;
    let host = StudioHost::new(project);
    let show = |channel: &str| {
        host.invoke(
            "image.show",
            &json!({ "source": "asset://Images/noise.png", "slot": "main", "channel": channel, "exposure": 0.0, "tiled": false }),
        )
        .expect("shown")
    };
    let made = |channel: &str| {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let shown = show(channel);
            if shown["ready"] == true {
                return shown;
            }
            assert!(std::time::Instant::now() < until, "made in time");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let first = show("rgb");
    assert_eq!(first["ready"], false, "read on a worker, not in the call");
    assert_eq!(
        (first["sourceWidth"].as_u64(), first["mips"].as_u64()),
        (Some(1024), Some(11)),
        "its size from its header at once"
    );
    assert_eq!(first["content"], "", "nothing of it to show yet");
    let rgb = made("rgb");
    assert_ne!(rgb["content"], "");
    assert_eq!(
        show("rgb")["content"],
        rgb["content"],
        "kept, not made again"
    );

    let red = show("r");
    assert_eq!(
        red["ready"], false,
        "a 1024² picture is presented on a worker too"
    );
    assert_eq!(
        red["content"], rgb["content"],
        "the last look of it shows meanwhile"
    );
    let red = made("r");
    assert_ne!(red["content"], rgb["content"]);
    let back = show("rgb");
    assert_eq!(
        (back["ready"].as_bool(), &back["content"]),
        (Some(true), &rgb["content"]),
        "shown again at once"
    );

    let pixel = host
        .invoke(
            "image.pixel",
            &json!({ "source": "asset://Images/noise.png", "x": 0, "y": 0 }),
        )
        .expect("read");
    let hex = format!("#{:02x}{:02x}{:02x}ff", corner[0], corner[1], corner[2]);
    assert_eq!(pixel["hex"], hex.as_str());
}

fn choose_channel(probe: &mut ShellProbe, channel: &str) -> bool {
    if probe.holds(&format!("Image_Channel_{channel}")) {
        return probe.press(&format!("Image_Channel_{channel}"), 10);
    }
    probe.press("Image_Channel", 10) && probe.press(&format!("MenuEntry_Channel.{channel}"), 10)
}

#[test]
fn image_view_shows_texture_by_channel_and_selects_faces_from_uvs() {
    use asterune_geometry::{Corner, EditableMesh, Face};
    use glam::{Vec2, Vec3};
    let mut project = scratch_project("image-view");
    let images = project.root().join("assets/Images");
    std::fs::create_dir_all(&images).unwrap();
    image::RgbaImage::from_fn(64, 32, |x, _| {
        if x < 32 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    })
    .save(images.join("split.png"))
    .unwrap();
    let document = project.document_mut();
    let block = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    let mesh = document.make_editable(block).expect("editable");
    document
        .edit_mesh(mesh, "two halves", |edit: &mut EditableMesh| {
            edit.positions = [
                [0.0, 0.0],
                [1.0, 0.0],
                [1.0, 1.0],
                [0.0, 1.0],
                [2.0, 0.0],
                [2.0, 1.0],
            ]
            .map(|[x, y]| Vec3::new(x, y, 0.0))
            .to_vec();
            let corner = |vertex: u32, u: f32, v: f32| Corner::new(vertex, Vec2::new(u, v));
            edit.faces = vec![
                Face::new(vec![
                    corner(0, 0.0, 1.0),
                    corner(1, 0.5, 1.0),
                    corner(2, 0.5, 0.0),
                    corner(3, 0.0, 0.0),
                ]),
                Face::new(vec![
                    corner(1, 0.5, 1.0),
                    corner(4, 1.0, 1.0),
                    corner(5, 1.0, 0.0),
                    corner(2, 0.5, 0.0),
                ]),
            ];
        })
        .expect("two faces");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    host.invoke("document.select", &json!({ "ids": [mesh] }))
        .expect("select");
    probe.step(10);
    let run = |id: &str, target: Value| {
        host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": id, "target": target }),
        )
        .expect("run");
    };
    run("image.open", json!("asset://Images/split.png"));
    probe.step(12);
    assert!(
        probe.holds("ImageViewPanel") && probe.holds("ImagePicture"),
        "the picture is shown: canvas {:?} status {:?} logs {:?}",
        probe.rect("ImageCanvas"),
        probe.content("ImageSize"),
        probe.logs
    );
    assert!(
        probe.holds("ImageUvs"),
        "with the selected mesh's UVs over it"
    );
    let picture = probe.rect("ImagePicture").expect("placed");
    let at = |fx: f32, fy: f32| (picture[0] + picture[2] * fx, picture[1] + picture[3] * fy);
    let sample = |probe: &mut ShellProbe, (x, y): (f32, f32)| -> [u8; 4] {
        for _ in 0..4 {
            probe.capture();
            probe.step(2);
        }
        probe.capture();
        let rgba = probe.rgba.as_ref().expect("captured");
        let index = ((y as usize) * 1600 + x as usize) * 4;
        rgba[index..index + 4].try_into().unwrap()
    };
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for _ in 0..5 {
            probe.capture();
            probe.step(2);
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("image-view-opened.png")).unwrap();
        }
    }
    let (left, right) = (at(0.25, 0.5), at(0.75, 0.5));
    let red = sample(&mut probe, left);
    let blue = sample(&mut probe, right);
    assert!(red[0] > 200 && red[2] < 60, "red on the left: {red:?}");
    assert!(blue[2] > 200 && blue[0] < 60, "blue on the right: {blue:?}");

    assert!(choose_channel(&mut probe, "r"), "the red channel");
    let (white, black) = (sample(&mut probe, left), sample(&mut probe, right));
    assert!(
        white[0] > 200 && white[1] > 200 && white[2] > 200,
        "red's R as white: {white:?}"
    );
    assert!(
        black[0] < 60 && black[1] < 60 && black[2] < 60,
        "blue's R as black: {black:?}"
    );
    assert!(choose_channel(&mut probe, "rgb"));

    assert_eq!(probe.content("ImageSize").as_deref(), Some("64 × 32"));
    probe.mouse_move(left, 6);
    assert_eq!(
        probe.content("ImagePixelValue").as_deref(),
        Some("#FF0000"),
        "the pixel under the pointer, opaque so without its alpha"
    );
    let at = probe.content("ImagePixelAt").unwrap_or_default();
    let x: u32 = at
        .split(", ")
        .next()
        .and_then(|x| x.parse().ok())
        .expect("its column");
    assert!(x < 32, "a pixel of the left half: {at}");

    run("modelling.editMesh", Value::Null);
    probe.step(10);
    probe.mouse_down(right, 4);
    probe.mouse_up(10);
    assert_eq!(
        probe.content("PickedText").as_deref(),
        Some("1 face selected"),
        "a click picks a face"
    );
    let filled = sample(&mut probe, right);
    let unfilled = sample(&mut probe, left);
    assert!(
        filled[1] > 40 && filled[2] > 200,
        "the picked right face is filled: {filled:?}"
    );
    assert!(
        unfilled[0] > 200 && unfilled[1] < 30,
        "the left one is not: {unfilled:?}"
    );

    let bounds = |host: &StudioHost| -> Vec<f64> {
        serde_json::from_value(
            host.invoke("uvs.describe", &json!({ "id": mesh, "faces": [1] }))
                .expect("describe")["bounds"]
                .clone(),
        )
        .expect("the face's box")
    };
    assert_eq!(bounds(&host), vec![0.5, 0.0, 1.0, 1.0]);
    let middle = |probe: &ShellProbe, name: &str| -> (f32, f32) {
        let rect = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is drawn"));
        (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
    };
    assert!(probe.holds("UvHandle_Scale3") && probe.holds("UvHandleBox"));
    let pivot = middle(&probe, "UvHandle_Move");
    let knob = middle(&probe, "UvHandle_Rotate");
    let history = host.project.borrow().document().history().len();
    drag_in_view(
        &mut probe,
        knob,
        (pivot.0 + (pivot.1 - knob.1).abs(), pivot.1),
        4,
    );
    probe.step(4);
    let turned = bounds(&host);
    assert!(
        (turned[2] - turned[0] - 1.0).abs() < 0.05 && (turned[3] - turned[1] - 0.5).abs() < 0.05,
        "half wide and whole tall turns to whole wide and half tall: {turned:?}"
    );
    assert!(
        ((turned[0] + turned[2]) / 2.0 - 0.75).abs() < 0.01
            && ((turned[1] + turned[3]) / 2.0 - 0.5).abs() < 0.01,
        "about its middle: {turned:?}"
    );
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1,
        "one step"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    let back = bounds(&host);
    for (now, was) in back.iter().zip([0.5, 0.0, 1.0, 1.0]) {
        assert!((now - was).abs() < 1e-5, "undone: {back:?}");
    }
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join("image-view.png")).unwrap();
        }
    }
}

#[test]
fn curve_points_drag_on_ground_and_undo_as_one_step() {
    let mut project = scratch_project("curve-edit");
    let curve = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
        .expect("a curve");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let run = |probe: &mut ShellProbe, id: &str, target: Value| {
        host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": id, "target": target }),
        )
        .expect("run");
        probe.step(3);
    };
    let shape = || {
        host.project
            .borrow()
            .document()
            .curve(curve)
            .expect("a Curve")
    };
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let handle = |probe: &mut ShellProbe, index: u64| -> (f32, f32) {
        let handles = probe
            .viewport("viewport.curveHandles", json!({}))
            .expect("the view answers");
        let found = handles
            .as_array()
            .expect("handles")
            .iter()
            .find(|handle| handle["index"] == index && handle["part"] == "point")
            .unwrap_or_else(|| panic!("point {index} on screen: {handles}"))
            .clone();
        (
            hole[0] + found["x"].as_f64().unwrap() as f32,
            hole[1] + found["y"].as_f64().unwrap() as f32,
        )
    };
    host.invoke("document.select", &json!({ "ids": [curve] }))
        .expect("select");
    probe.step(6);
    let framed = probe
        .viewport("viewport.frameSelection", json!({}))
        .expect("the view answers");
    assert_eq!(framed, json!(true), "a Curve frames by its line");
    probe.step(20);
    let first = handle(&mut probe, 0);
    host.invoke("document.select", &json!({ "ids": [] }))
        .expect("deselect");
    probe.step(6);
    probe.mouse_move(first, 4);
    probe.mouse_down(first, 4);
    probe.mouse_up(6);
    let selection: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(
        selection,
        vec![curve],
        "a click on the curve's line selects it"
    );
    probe.step(6);

    let history = host.project.borrow().document().history().len();
    let before = shape().points[1].position;
    let from = handle(&mut probe, 1);
    drag_in_view(&mut probe, from, (from.0 + 40.0, from.1 + 60.0), 4);
    probe.step(4);
    let after = shape().points[1].position;
    assert!(
        after.distance(before) > 0.5,
        "the point moved: {before} -> {after}"
    );
    assert!(
        after.y.abs() < 1e-3,
        "along the level plane through it: {after}"
    );
    assert_eq!(
        shape().points[0].position,
        glam::Vec3::new(-4.0, 0.0, 0.0),
        "the others stay"
    );
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1,
        "the drag is one step"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    probe.step(4);
    assert_eq!(shape().points[1].position, before, "undone");

    run(&mut probe, "curve.point", json!(0));
    run(&mut probe, "curve.addPoint", Value::Null);
    assert_eq!(shape().points.len(), 4, "a point added after the first");
    assert!(
        shape().points[1].position.x < 0.0 && shape().points[1].position.x > -4.0,
        "{:?}",
        shape().points[1]
    );
    run(&mut probe, "curve.removePoint", Value::Null);
    assert_eq!(shape().points.len(), 3, "and taken away again");
    run(&mut probe, "curve.closed", json!(true));
    assert!(shape().closed);
    run(&mut probe, "curve.type", json!("Bezier"));
    assert!(
        shape()
            .points
            .iter()
            .all(|point| point.handle_out.length() > 0.1),
        "Bezier gets handles"
    );
    probe.step(6);
    let handles = probe
        .viewport("viewport.curveHandles", json!({}))
        .expect("the view answers");
    assert_eq!(
        handles.as_array().unwrap().len(),
        9,
        "three points and their six handles: {handles}"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(dir.join("curve-edit.png"))
                .unwrap();
        }
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn road_sweep_tracks_curve_point_drag() {
    let mut project = scratch_project("curve-sweep");
    let curve = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
        .expect("a curve");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    host.invoke("document.select", &json!({ "ids": [curve] }))
        .expect("select");
    probe.step(6);
    probe
        .viewport("viewport.frameSelection", json!({}))
        .expect("the view answers");
    probe.step(20);
    let history = host.project.borrow().document().history().len();
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "curve.sweep", "target": "Road" }),
    )
    .expect("run");
    probe.step(4);
    let road: Vec<u64> = host.project.borrow().document().selection().collect();
    assert_eq!(road.len(), 1, "the road is selected");
    let road = road[0];
    let (parent, size) = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        (
            arena.get(road).and_then(|node| node.parent),
            arena.object(road).expect("an Object").size(),
        )
    };
    assert_eq!(parent, Some(curve), "under its curve");
    assert!(
        size.x > 7.0 && (size.y - 0.2).abs() < 1e-3,
        "a 0.2 m slab along the 8 m curve: {size}"
    );
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1,
        "made in one step"
    );

    host.invoke("document.select", &json!({ "ids": [curve] }))
        .expect("select");
    probe.step(6);
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let handles = probe
        .viewport("viewport.curveHandles", json!({}))
        .expect("the view answers");
    let last = handles
        .as_array()
        .expect("handles")
        .iter()
        .rev()
        .find(|handle| handle["part"] == "point")
        .expect("a point")
        .clone();
    let from = (
        hole[0] + last["x"].as_f64().unwrap() as f32,
        hole[1] + last["y"].as_f64().unwrap() as f32,
    );
    drag_in_view(&mut probe, from, (from.0 + 120.0, from.1), 4);
    probe.step(4);
    let grown = host
        .project
        .borrow()
        .document()
        .arena()
        .object(road)
        .unwrap()
        .size();
    assert!(
        grown.x > size.x + 0.3,
        "the road followed the point: {size} -> {grown}"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(dir.join("curve-sweep.png"))
                .unwrap();
        }
    }
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("undo");
    probe.step(4);
    let back = host
        .project
        .borrow()
        .document()
        .arena()
        .object(road)
        .unwrap()
        .size();
    assert!(
        (back.x - size.x).abs() < 1e-3,
        "undo takes the drag and the road back together: {back}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn fracture_brush_tracks_pointer_on_object() {
    use asterune_game_core::reflection::Variant;
    let mut project = scratch_project("fracture-paint-view");
    let block = {
        let document = project.document_mut();
        let id = document
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .unwrap();
        document
            .set_reflected_property(id, "Geometry.Size", Variant::Vector3([6.0, 6.0, 6.0]))
            .unwrap();
        id
    };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    host.invoke("document.select", &json!({ "ids": [block] }))
        .expect("select");
    probe.step(6);
    probe
        .viewport("viewport.frameSelection", json!({}))
        .expect("the view answers");
    probe.step(30);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "fracture.paintPoints" }),
    )
    .expect("run");
    probe.step(4);
    let history = host.project.borrow().document().history().len();
    let [x, y, width, height] = probe.rect(VIEWPORT_FRAME).expect("the hole is mounted");
    let middle = (x + width * 0.5, y + height * 0.5);
    drag_in_view(
        &mut probe,
        (middle.0 - width * 0.08, middle.1),
        (middle.0 + width * 0.08, middle.1),
        2,
    );
    probe.step(4);

    let points = crate::document::fracture::points_of(host.project.borrow().document(), block);
    assert!(
        points.len() >= 3,
        "a point every 0.25 m along the stroke: {}",
        points.len()
    );
    let document_ref = host.project.borrow();
    let document = document_ref.document();
    for point in &points {
        let at = document.arena().world_pose(*point).unwrap().position;
        assert!(
            at.abs().max_element() < 3.0 + 1e-3 && at.abs().max_element() > 2.9,
            "just under the block's surface: {at}"
        );
    }
    assert_eq!(
        document.selection().collect::<Vec<_>>(),
        vec![block],
        "the block stays selected"
    );
    assert_eq!(
        document.history().len(),
        history + 1,
        "the stroke is one step"
    );
    drop(document_ref);
    assert!(
        probe.holds("Mode_fracture") && probe.holds("Shelf_fracture-preview"),
        "painting is the edit mode: its chip and its shelf in the view"
    );
    assert!(
        probe.holds("Property_Fracture"),
        "its settings lead the Inspector"
    );
    probe.key("Escape", false, false, 10);
    assert!(
        !probe.holds("Property_Fracture") && !probe.holds("Shelf_fracture-preview"),
        "Esc puts the brush down"
    );
    let before = host.project.borrow().document().history().len();
    drag_in_view(
        &mut probe,
        (middle.0 - width * 0.08, middle.1 + height * 0.05),
        (middle.0 + width * 0.08, middle.1 + height * 0.05),
        2,
    );
    probe.step(4);
    assert_eq!(
        crate::document::fracture::points_of(host.project.borrow().document(), block).len(),
        points.len(),
        "a drag after Esc paints nothing (history {before})"
    );
}

#[test]
fn material_tab_uses_independent_asset_view() {
    let project = scratch_project("asset-workspace");
    let folder = project.root().join("assets/Materials/Paint");
    std::fs::create_dir_all(&folder).unwrap();
    image::RgbaImage::from_pixel(16, 16, image::Rgba([230, 30, 30, 255]))
        .save(folder.join("color.png"))
        .unwrap();
    std::fs::write(
        folder.join("material.json"),
        r#"{ "format": 1, "base": "Plastic", "maps": { "color": "color.png" } }"#,
    )
    .unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(6);
    let run = |probe: &mut ShellProbe, id: &str, target: Value| {
        host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": id, "target": target }),
        )
        .expect("run");
        probe.step(8);
    };
    run(
        &mut probe,
        "workspace.open",
        json!("asset://Materials/Paint"),
    );
    probe.step(20);
    assert!(
        probe.holds("AssetWorkspace") && probe.holds("AssetWorkspacePicture"),
        "the tab draws its own view: {:?} {:?}",
        probe.content("AssetWorkspaceStatus"),
        probe.logs
    );
    assert!(probe.holds("AxisWidget_Top"), "with the axis widget");
    assert!(
        probe.holds("AssetWorkspace_Picture_color") && probe.holds("ImageViewPanel"),
        "its pictures are listed and the 2D view sits beside it"
    );
    assert!(
        probe
            .content("ImageSize")
            .is_some_and(|size| size.contains('×')),
        "the 2D view shows its colour map"
    );
    let view = probe
        .rect("AssetWorkspaceView")
        .expect("the view is laid out");
    let camera = |host: &StudioHost| -> (glam::Vec3, glam::Vec3) {
        let frame = host
            .invoke(
                "workspace.render",
                &json!({ "id": 1, "width": view[2] as u32, "height": view[3] as u32 }),
            )
            .expect("render");
        let point = |value: &Value| {
            let at: Vec<f32> = serde_json::from_value(value.clone()).unwrap();
            glam::Vec3::from_slice(&at)
        };
        (point(&frame["eye"]), point(&frame["focus"]))
    };
    let (eye, focus) = camera(&host);
    let middle = (view[0] + view[2] / 2.0, view[1] + view[3] / 2.0);
    drag_in_view(&mut probe, middle, (middle.0 + 120.0, middle.1), 4);
    probe.step(4);
    let (orbited, kept) = camera(&host);
    assert!(orbited.distance(eye) > 0.5, "a drag orbits its camera");
    assert!(kept.distance(focus) < 1e-3, "about what it shows");
    let top = probe.rect("AxisWidget_Top").expect("the widget's Y end");
    probe.mouse_move((top[0] + top[2] / 2.0, top[1] + top[3] / 2.0), 2);
    probe.mouse_down((top[0] + top[2] / 2.0, top[1] + top[3] / 2.0), 2);
    probe.mouse_up(4);
    probe.step(4);
    let (above, under) = camera(&host);
    let from = above - under;
    assert!(
        from.y > 0.0 && from.x.abs().max(from.z.abs()) < from.y * 0.05,
        "its Y end looks down: {from}"
    );

    run(&mut probe, "closeTab", Value::Null);
    probe.step(6);
    assert!(!probe.holds("AssetWorkspace"), "the tab closed");
    assert_eq!(
        host.invoke("workspace.close", &json!({ "id": 1 })).unwrap(),
        json!(false),
        "and its workspace with it"
    );
}

#[test]
fn canvas_under_pointer_receives_keys() {
    let project = scratch_project("canvas-kit");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    probe.step(10);
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "texgraph.new", "target": "Material" }),
    )
    .expect("run");
    probe.step(16);
    let canvas = probe.rect("NodeCanvas").expect("the graph's canvas");
    let middle = (canvas[0] + canvas[2] / 2.0, canvas[1] + canvas[3] / 2.0);
    let framed = probe.rect("Node_1").expect("placed");

    assert!(probe.hover("NodePaint", middle, 2));
    assert!(!probe.holds("CanvasMinimap"));
    probe.key("KeyM", false, false, 4);
    assert!(probe.holds("CanvasMinimap"), "M shows the minimap");
    assert!(probe.wheel("NodePaint", 3.0, 4));
    let zoomed = probe.rect("Node_1").expect("placed");
    assert!(
        zoomed[2] > framed[2] * 1.2,
        "the wheel zooms: {framed:?} → {zoomed:?}"
    );
    probe.key("KeyF", false, true, 60);
    let again = probe.rect("Node_1").expect("placed");
    assert!(
        (again[2] - framed[2]).abs() < 1.0,
        "Shift+F frames everything: {framed:?} → {again:?}"
    );

    let grip = (again[0] + again[2] * 0.5, again[1] + 4.0);
    assert!(probe.drag("NodePaint", grip, grip, 4));
    assert!(probe.hover("NodePaint", middle, 2));
    probe.key("KeyF", false, false, 60);
    let chosen = probe.rect("Node_1").expect("placed");
    let centre = (chosen[0] + chosen[2] / 2.0, chosen[1] + chosen[3] / 2.0);
    assert!(
        (centre.0 - middle.0).abs() < 4.0 && (centre.1 - middle.1).abs() < 4.0,
        "F centres the chosen card: {centre:?} vs {middle:?}"
    );

    probe.unhover("NodePaint", 2);
    probe.key("KeyF", false, true, 60);
    let left = probe.rect("Node_1").expect("placed");
    assert_eq!(
        left, chosen,
        "Shift+F leaves a canvas the pointer left alone"
    );
    probe.key("KeyM", false, false, 4);
    assert!(probe.holds("CanvasMinimap"), "M too");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn canvas_kit_zooms_frames_maps_and_routes_keys() {
    super::tasks::run_feature_spec(include_str!("canvas_feature.astra"), "canvas_feature");
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn viewport_overlay_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the viewport overlay captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    for (tag, width, height) in [
        ("wide", 1600u32, 900u32),
        ("narrow", 1100, 700),
        ("tight", 960, 640),
        ("tiny", 880, 620),
    ] {
        let mut project = scratch_project("overlay-capture");
        let block = project
            .document_mut()
            .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
            .expect("a block");
        properties::set(
            project.document_mut(),
            block,
            "Position",
            &json!([0.0, 2.0, 0.0]),
        )
        .expect("position");
        project.document_mut().set_selection(Some(block));
        let host = StudioHost::new(project);
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, (width, height), 120, true)
            .expect("mount the Studio interface");
        if probe.rgba.is_none() {
            eprintln!("no GPU adapter; skipping the overlay captures");
            return;
        }
        probe.step(10);
        let shot = |probe: &mut ShellProbe, name: &str| {
            probe.step(4);
            probe.capture();
            if let Some(rgba) = probe.rgba.take() {
                let sheet = image::RgbaImage::from_raw(width, height, rgba).expect("rgba");
                let path = dir.join(format!("overlay-{tag}-{name}.png"));
                sheet.save(&path).expect("save the capture");
                eprintln!("wrote {}", path.display());
            }
        };
        shot(&mut probe, "move");
        for (cell, name) in [("Tool_Snap", "snap-menu"), ("Camera_Camera", "camera-menu")] {
            assert!(probe.press(cell, 6), "{cell} opens its menu");
            shot(&mut probe, name);
            probe.key("Escape", false, false, 6);
        }
        probe.hover("Tool_Snap", (0.5, 0.5), 30);
        shot(&mut probe, "hint");
        probe.unhover("Tool_Snap", 10);
        if probe.press("Mode_mesh", 20) {
            shot(&mut probe, "mesh");
        }
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    }
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn image_view_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the 2D view captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("image-view-capture");
    let images = project.root().join("assets/Images");
    std::fs::create_dir_all(&images).unwrap();
    let paint = |cool: bool| {
        image::RgbaImage::from_fn(64, 64, move |x, y| {
            let (fx, fy) = (x as f32 / 63.0, y as f32 / 63.0);
            let d = ((fx - 0.5).powi(2) + (fy - 0.5).powi(2)).sqrt();
            let alpha = ((d - 0.18) * 900.0).clamp(0.0, 255.0) as u8;
            let (r, g, b) = (255.0 * fx, 120.0 + 100.0 * fy, 255.0 * (1.0 - fx));
            if cool {
                image::Rgba([b as u8, g as u8, r as u8, alpha])
            } else {
                image::Rgba([r as u8, g as u8, b as u8, alpha])
            }
        })
    };
    paint(false).save(images.join("warm.png")).unwrap();
    paint(true).save(images.join("cool.png")).unwrap();
    let document = project.document_mut();
    let block = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a block");
    let mesh = document.make_editable(block).expect("editable");
    document
        .edit_mesh(
            mesh,
            "two faces",
            |edit: &mut asterune_geometry::EditableMesh| {
                use asterune_geometry::{Corner, Face};
                use glam::{Vec2, Vec3};
                edit.positions = [
                    [0.0, 0.0],
                    [1.0, 0.0],
                    [1.0, 1.0],
                    [0.0, 1.0],
                    [2.0, 0.0],
                    [2.0, 1.0],
                ]
                .map(|[x, y]| Vec3::new(x, y, 0.0))
                .to_vec();
                let corner = |vertex: u32, u: f32, v: f32| Corner::new(vertex, Vec2::new(u, v));
                edit.faces = vec![
                    Face::new(vec![
                        corner(0, 0.15, 0.7),
                        corner(1, 0.45, 0.7),
                        corner(2, 0.45, 0.3),
                        corner(3, 0.15, 0.3),
                    ]),
                    Face::new(vec![
                        corner(1, 0.55, 0.75),
                        corner(4, 0.85, 0.75),
                        corner(5, 0.85, 0.35),
                        corner(2, 0.55, 0.35),
                    ]),
                ];
            },
        )
        .expect("two faces");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    const W: u32 = 1600;
    const H: u32 = 1000;
    let mut probe =
        shell::probe(&config(), bridge, (W, H), 120, true).expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the 2D view captures");
        return;
    }
    let run = |probe: &mut ShellProbe, id: &str, target: Value| {
        host.mcp_call(
            "commands",
            &json!({ "action": "run", "id": id, "target": target }),
        )
        .expect("run");
        probe.step(8);
    };
    let shot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        probe.capture();
        let mut rect = probe
            .rect("ImageViewPanel")
            .expect("the 2D view is laid out");
        if let Some(open) = probe.rect("ReferencePicker") {
            let bottom = (rect[1] + rect[3])
                .max(open[1] + open[3] + 8.0)
                .min(H as f32);
            rect[3] = bottom - rect[1];
        }
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let crop = image::imageops::crop_imm(
                &sheet,
                rect[0] as u32,
                rect[1] as u32,
                rect[2] as u32,
                rect[3] as u32,
            )
            .to_image();
            let path = dir.join(format!("image-view-{name}.png"));
            crop.save(&path).unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    run(&mut probe, "layout.reveal", json!("Image"));
    probe.step(10);
    let drag = |probe: &mut ShellProbe, name: &str, dx: f32, dy: f32| {
        let rect = probe
            .rect(name)
            .unwrap_or_else(|| panic!("{name} is laid out"));
        let from = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
        probe.hold(name, from, (from.0 + dx, from.1 + dy), 10);
        probe.release(name, 10);
    };
    drag(&mut probe, "ConsoleSplitter", 0.0, -420.0);
    drag(&mut probe, "DockSplitter_under:1", 380.0, 0.0);
    probe.step(10);
    shot(&mut probe, "empty");
    run(&mut probe, "image.open", json!("asset://Images/warm.png"));
    run(&mut probe, "image.channel", json!("rgba"));
    shot(&mut probe, "alpha");
    let picture = probe.rect("ImagePicture").expect("placed");
    probe.mouse_move(
        (picture[0] + picture[2] * 0.8, picture[1] + picture[3] * 0.3),
        6,
    );
    shot(&mut probe, "pixel");
    probe.mouse_move((picture[0] - 40.0, picture[1] + 10.0), 6);
    shot(&mut probe, "pixel-kept");
    run(&mut probe, "image.captureViewport", Value::Null);
    for _ in 0..20 {
        probe.step(2);
        probe.capture();
    }
    run(&mut probe, "image.open", json!("asset://Images/warm.png"));
    assert!(
        probe.press("Image_Source", 12),
        "the source button opens the chooser"
    );
    shot(&mut probe, "chooser");
    probe.key("Escape", false, false, 12);
    run(&mut probe, "image.zoom", json!(16));
    shot(&mut probe, "texels");
    run(&mut probe, "image.fit", Value::Null);
    run(&mut probe, "image.tiled", json!(true));
    shot(&mut probe, "tiled");
    run(&mut probe, "image.tiled", json!(false));
    run(
        &mut probe,
        "image.compare",
        json!("asset://Images/cool.png"),
    );
    shot(&mut probe, "swipe");
    run(&mut probe, "image.compareMode", json!("side"));
    shot(&mut probe, "side");
    run(&mut probe, "image.compare", json!(""));
    run(&mut probe, "image.channel", json!("rgb"));
    host.invoke("document.select", &json!({ "ids": [mesh] }))
        .expect("select");
    probe.step(8);
    run(&mut probe, "modelling.editMesh", Value::Null);
    shot(&mut probe, "uvs");
    let picture = probe.rect("ImagePicture").expect("placed");
    let middle = (
        picture[0] + picture[2] * 0.7,
        picture[1] + picture[3] * 0.55,
    );
    probe.mouse_down(middle, 4);
    probe.mouse_up(10);
    shot(&mut probe, "uv-handles");

    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
