use asterune_engine::shell;
use asterune_engine::shell::{ShellProbe, VIEWPORT_FRAME};
use asterune_game_core::instance::ClassId;
use asterune_game_core::reflection::{UDimValue, Variant};

use super::*;
use crate::host::properties;

struct Card {
    panel: InstanceId,
    first: InstanceId,
    second: InstanceId,
}

fn template_screen(document: &mut crate::document::StudioDocument) -> InstanceId {
    let template_ui = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("the World a HUD scene's screens are in");
    document
        .insert_instance(ClassId::ScreenGui, Some(template_ui))
        .expect("a ScreenGui")
}

fn card_project(tag: &str) -> (StudioProject, Card) {
    let mut project = scratch_project(tag);
    let document = project.document_mut();
    let template_ui = document
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .map(|node| node.id)
        .expect("the World a HUD scene's screens are in");
    let screen = document
        .insert_instance(ClassId::ScreenGui, Some(template_ui))
        .expect("a ScreenGui");
    let panel = document
        .insert_instance(ClassId::Frame, Some(screen))
        .expect("a panel");
    properties::set(document, panel, "Name", &json!("Panel")).unwrap();
    properties::set(document, panel, "Position", &json!([0.0, 100, 0.0, 80])).unwrap();
    properties::set(document, panel, "Size", &json!([0.0, 200, 0.0, 120])).unwrap();
    properties::set(document, panel, "BackgroundColor", &json!([255, 0, 0])).unwrap();
    properties::set(document, panel, "BackgroundTransparency", &json!(0.0)).unwrap();
    document
        .add_components(&[panel], "Padding")
        .expect("padding");
    document
        .add_components(&[panel], "Layout")
        .expect("a layout");
    for side in ["Left", "Top", "Right", "Bottom"] {
        properties::set(
            document,
            panel,
            &format!("Padding.{side}"),
            &json!([0.0, 10]),
        )
        .unwrap();
    }
    properties::set(document, panel, "Layout.Flow", &json!("Row")).unwrap();
    properties::set(document, panel, "Layout.Gap", &json!([0.0, 8])).unwrap();
    let square = |document: &mut crate::document::StudioDocument, name: &str, order: i64| {
        let id = document
            .insert_instance(ClassId::Frame, Some(panel))
            .expect("a square");
        properties::set(document, id, "Name", &json!(name)).unwrap();
        properties::set(document, id, "Size", &json!([0.0, 40, 0.0, 40])).unwrap();
        properties::set(document, id, "BackgroundColor", &json!([0, 0, 255])).unwrap();
        properties::set(document, id, "BackgroundTransparency", &json!(0.0)).unwrap();
        properties::set(document, id, "LayoutOrder", &json!(order)).unwrap();
        id
    };
    let first = square(document, "First", 1);
    let second = square(document, "Second", 2);
    document.set_selection(Vec::<InstanceId>::new());
    (
        project,
        Card {
            panel,
            first,
            second,
        },
    )
}

fn udim2(host: &StudioHost, id: InstanceId, name: &str) -> [UDimValue; 2] {
    let project = host.project.borrow();
    match asterune_game_core::reflection::read(project.document().arena(), id, name).ok() {
        Some(Variant::UDim2(value)) => value,
        other => panic!("{name} of {id} is {other:?}"),
    }
}

fn udim(host: &StudioHost, id: InstanceId, name: &str) -> UDimValue {
    let project = host.project.borrow();
    match asterune_game_core::reflection::read(project.document().arena(), id, name).ok() {
        Some(Variant::UDim(value)) => value,
        other => panic!("{name} of {id} is {other:?}"),
    }
}

fn order(host: &StudioHost, id: InstanceId) -> i64 {
    let project = host.project.borrow();
    match asterune_game_core::reflection::read(project.document().arena(), id, "LayoutOrder").ok() {
        Some(Variant::Int(value)) => value,
        Some(Variant::Float(value)) => value as i64,
        other => panic!("LayoutOrder is {other:?}"),
    }
}

fn px(offset: i32) -> UDimValue {
    UDimValue { scale: 0.0, offset }
}

fn history(host: &StudioHost) -> usize {
    host.project.borrow().document().history().len()
}

fn overlay(probe: &mut ShellProbe) -> Value {
    let reply = probe
        .viewport("guiOverlay", json!({}))
        .expect("the view answers");
    if reply.is_null() {
        return reply;
    }
    assert_eq!(
        reply["kind"], "draw",
        "asked with no signature, it draws: {reply}"
    );
    reply["model"].clone()
}

fn handle(probe: &mut ShellProbe, name: &str) -> (f32, f32) {
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole");
    let shown = overlay(probe);
    let entry = shown["handles"]
        .as_array()
        .and_then(|handles| handles.iter().find(|handle| handle["name"] == name))
        .unwrap_or_else(|| panic!("no {name} handle: {shown}"));
    (
        hole[0] + entry["x"].as_f64().unwrap() as f32,
        hole[1] + entry["y"].as_f64().unwrap() as f32,
    )
}

fn drag(probe: &mut ShellProbe, from: (f32, f32), to: (f32, f32)) {
    probe.mouse_move(from, 3);
    probe.mouse_down(from, 3);
    for step in 1..=4 {
        let t = step as f32 / 4.0;
        probe.mouse_move(
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
            3,
        );
    }
    probe.mouse_up(4);
}

fn click(probe: &mut ShellProbe, at: (f32, f32)) {
    probe.mouse_move(at, 2);
    probe.mouse_down(at, 2);
    probe.mouse_up(4);
}

fn selection(host: &StudioHost) -> Vec<InstanceId> {
    host.project.borrow().document().selection().collect()
}

#[test]
fn screen_guis_are_drawn_picked_and_edited_in_view() {
    let (project, card) = card_project("gui-box");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the GUI box gizmo");
        return;
    }
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole");
    let at = |x: f32, y: f32| (hole[0] + x, hole[1] + y);

    probe.step(10);
    probe.capture();
    let rgba = probe.rgba.take().expect("a frame");
    let pixel = |(x, y): (f32, f32)| {
        let i = (y as usize * 1600 + x as usize) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let red = pixel(at(280.0, 150.0));
    assert!(
        red[0] > 200 && red[1] < 60 && red[2] < 60,
        "the panel is drawn red: {red:?}"
    );
    let blue = pixel(at(130.0, 110.0));
    assert!(
        blue[2] > 200 && blue[0] < 60,
        "its first square, blue, inside its padding: {blue:?}"
    );

    let groups = {
        let project = host.project.borrow();
        properties::groups(project.document(), Some(card.panel), None)
    };
    let row = groups
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["properties"].as_array().into_iter().flatten())
        .find(|row| row["name"] == "Padding.Left")
        .cloned()
        .expect("a Padding.Left row");
    assert_eq!(
        (row["kind"].clone(), row["value"].clone()),
        (json!("udim"), json!([0.0, 10])),
        "{row}"
    );
    for (value, offset) in [(json!([0.0, 12]), 12), (json!(10), 10)] {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "setProperty", "id": card.panel, "name": "Padding.Left", "value": value } }),
        )
        .expect("Padding.Left takes a length");
        assert_eq!(udim(&host, card.panel, "Padding.Left"), px(offset));
    }

    click(&mut probe, at(280.0, 150.0));
    assert_eq!(selection(&host), vec![card.panel]);
    let shown = overlay(&mut probe);
    assert_eq!(shown["items"][0]["id"], json!(card.panel), "{shown}");
    assert_eq!(
        shown["handles"].as_array().map(Vec::len),
        Some(8),
        "eight resize handles: {shown}"
    );
    assert_eq!(
        shown["box"]["padding"],
        json!([10.0, 10.0, 10.0, 10.0]),
        "its box: {shown}"
    );
    assert_eq!(
        shown["box"]["gaps"].as_array().map(Vec::len),
        Some(1),
        "one gap between its squares: {shown}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let steps = history(&host);
    let corner = handle(&mut probe, "BottomRight");
    assert_eq!(corner, at(300.0, 200.0));
    drag(&mut probe, corner, (corner.0 + 40.0, corner.1 + 20.0));
    assert_eq!(udim2(&host, card.panel, "Size"), [px(240), px(140)]);
    assert_eq!(
        udim2(&host, card.panel, "Position"),
        [px(100), px(80)],
        "the top left stays"
    );
    assert_eq!(history(&host), steps + 1, "one undo step for the drag");

    let left = handle(&mut probe, "Left");
    drag(&mut probe, left, (left.0 - 20.0, left.1));
    assert_eq!(udim2(&host, card.panel, "Size"), [px(260), px(140)]);
    assert_eq!(udim2(&host, card.panel, "Position"), [px(80), px(80)]);

    drag(&mut probe, at(300.0, 160.0), at(330.0, 170.0));
    assert_eq!(udim2(&host, card.panel, "Position"), [px(110), px(90)]);
    assert_eq!(
        selection(&host),
        vec![card.panel],
        "dragging keeps the selection"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    probe.step(4);
    assert_eq!(
        udim2(&host, card.panel, "Position"),
        [px(80), px(80)],
        "undo takes the move back whole"
    );

    probe
        .viewport(
            "setComponentFocus",
            json!({ "rows": [{ "id": card.panel, "name": "Padding" }] }),
        )
        .unwrap();
    probe.step(2);
    assert_eq!(
        overlay(&mut probe)["handles"].as_array().map(Vec::len),
        Some(4),
        "four padding handles in place of the resize ones"
    );
    let pad = handle(&mut probe, "PadLeft");
    drag(&mut probe, pad, (pad.0 + 6.0, pad.1));
    assert_eq!(udim(&host, card.panel, "Padding.Left"), px(16));
    assert_eq!(
        udim(&host, card.panel, "Padding.Right"),
        px(10),
        "one side at a time"
    );

    probe
        .viewport(
            "setComponentFocus",
            json!({ "rows": [{ "id": card.panel, "name": "Layout" }] }),
        )
        .unwrap();
    probe.step(2);
    let gap = handle(&mut probe, "Gap");
    drag(&mut probe, gap, (gap.0 + 4.0, gap.1));
    assert_eq!(udim(&host, card.panel, "Layout.Gap"), px(12));
    probe
        .viewport("setComponentFocus", json!({ "rows": [] }))
        .unwrap();

    let shown = overlay(&mut probe);
    let children = shown["box"]["children"]
        .as_array()
        .cloned()
        .expect("its children");
    let centre = |rect: &Value| {
        let read = |i: usize| rect[i].as_f64().unwrap() as f32;
        at(read(0) + read(2) / 2.0, read(1) + read(3) / 2.0)
    };
    let (from, past) = (centre(&children[0]), centre(&children[1]));
    click(&mut probe, from);
    assert_eq!(selection(&host), vec![card.first]);
    assert_eq!(overlay(&mut probe)["items"][0]["placed"], json!(true));
    drag(&mut probe, from, (past.0 + 12.0, past.1));
    assert_eq!(
        (order(&host, card.first), order(&host, card.second)),
        (2, 1),
        "it now comes second"
    );
    assert_eq!(
        udim2(&host, card.first, "Position"),
        [px(0), px(0)],
        "a placed element's Position is left alone"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let drop = probe
        .viewport(
            "guiDrop",
            json!({ "x": at(250.0, 170.0).0, "y": at(250.0, 170.0).1 }),
        )
        .expect("the view answers");
    assert_eq!(drop["parent"], json!(card.panel), "{drop}");
    let steps = history(&host);
    let insert = |drop: &Value| {
        host.invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject", "recipe": "Button", "parent": drop["parent"], "guiDrop": drop } }),
        )
        .expect("the button is made")
        ["id"].as_u64()
        .expect("its id")
    };
    let button = insert(&drop);
    assert_eq!(history(&host), steps + 1, "made and placed in one step");
    assert_eq!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(button)
            .unwrap()
            .parent,
        Some(card.panel)
    );
    assert_eq!(order(&host, button), 3, "last in the row");
    probe.step(2);
    let lead = probe
        .viewport(
            "guiDrop",
            json!({ "x": at(88.0, 110.0).0, "y": at(88.0, 110.0).1 }),
        )
        .expect("the view answers");
    let ahead = insert(&lead);
    assert_eq!(order(&host, ahead), 1, "first in the row: {lead}");
    assert_eq!(
        (
            order(&host, card.second),
            order(&host, card.first),
            order(&host, button)
        ),
        (2, 3, 4)
    );
    let free = probe
        .viewport(
            "guiDrop",
            json!({ "x": at(600.0, 400.0).0, "y": at(600.0, 400.0).1 }),
        )
        .expect("the view answers");
    let screen = host
        .project
        .borrow()
        .document()
        .arena()
        .get(card.panel)
        .unwrap()
        .parent
        .unwrap();
    assert_eq!(free["parent"], json!(screen), "{free}");
    assert_eq!(free["at"], json!([600.0, 400.0]));
    let placed = insert(&free);
    let (size, anchor) = {
        let project = host.project.borrow();
        match &project.document().arena().get(placed).unwrap().component {
            asterune_game_core::instance::InstanceComponent::GuiObject(gui) => {
                (gui.size, gui.anchor_point)
            }
            _ => panic!("a GUI object"),
        }
    };
    assert!(size[0].scale == 0.0 && size[1].scale == 0.0, "{size:?}");
    let expect = |at: f32, size: i32, anchor: f32| {
        (at - size as f32 * 0.5 + size as f32 * anchor).round() as i32
    };
    assert_eq!(
        udim2(&host, placed, "Position"),
        [
            px(expect(600.0, size[0].offset, anchor[0])),
            px(expect(400.0, size[1].offset, anchor[1]))
        ],
        "its centre on the point"
    );

    probe
        .viewport("setGuis", json!({ "visible": false }))
        .unwrap();
    probe.step(2);
    assert_eq!(overlay(&mut probe), Value::Null);
    assert_ne!(
        probe.pick(at(300.0, 150.0).0, at(300.0, 150.0).1),
        Some(card.panel)
    );
}

#[test]
fn turned_scrolled_and_world_guis_in_view() {
    let mut project = scratch_project("gui-turned");
    let document = project.document_mut();
    let screen = template_screen(document);
    let frame = |document: &mut crate::document::StudioDocument,
                 class: ClassId,
                 parent: InstanceId,
                 name: &str,
                 settings: &[(&str, Value)]| {
        let id = document
            .insert_instance(class, Some(parent))
            .expect("a GUI element");
        properties::set(document, id, "Name", &json!(name)).unwrap();
        properties::set(document, id, "BackgroundTransparency", &json!(0.0)).unwrap();
        for (property, value) in settings {
            properties::set(document, id, property, value)
                .unwrap_or_else(|error| panic!("{name}.{property}: {error}"));
        }
        id
    };
    let dial = frame(
        document,
        ClassId::Frame,
        screen,
        "Dial",
        &[
            ("Position", json!([0.0, 300, 0.0, 100])),
            ("Size", json!([0.0, 200, 0.0, 100])),
            ("Rotation", json!(90.0)),
            ("BackgroundColor", json!([255, 0, 0])),
        ],
    );
    let scroller = frame(
        document,
        ClassId::ScrollingFrame,
        screen,
        "Scroller",
        &[
            ("Position", json!([0.0, 600, 0.0, 100])),
            ("Size", json!([0.0, 200, 0.0, 200])),
            ("CanvasSize", json!([0.0, 300, 0.0, 600])),
        ],
    );
    let inner = frame(
        document,
        ClassId::Frame,
        scroller,
        "Inner",
        &[
            ("Position", json!([0.3, 0, 0.0, 20])),
            ("Size", json!([0.2, 0, 0.0, 40])),
            ("BackgroundColor", json!([0, 0, 255])),
        ],
    );
    let camera = document
        .insert_instance(ClassId::Camera, None)
        .expect("a camera");
    properties::set(document, camera, "Position", &json!([0.0, 2.0, 10.0])).unwrap();
    let wall = document
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("a wall");
    properties::set(document, wall, "Size", &json!([40.0, 40.0, 1.0])).unwrap();
    properties::set(document, wall, "Position", &json!([0.0, 2.0, 0.0])).unwrap();
    properties::set(document, wall, "Renderable.Color", &json!([0, 255, 0])).unwrap();
    let monitor = frame(
        document,
        ClassId::SceneFrame,
        screen,
        "Monitor",
        &[
            ("Position", json!([0.0, 900, 0.0, 400])),
            ("Size", json!([0.0, 200, 0.0, 150])),
            ("BackgroundColor", json!([0, 0, 0])),
            ("ShowsWorld", json!(true)),
            ("CurrentCamera", json!(camera)),
        ],
    );
    document.set_selection(Vec::<InstanceId>::new());
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the turned GUI checks");
        return;
    }
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole");
    let at = |x: f32, y: f32| (hole[0] + x, hole[1] + y);
    let shot = |probe: &mut ShellProbe, name: &str| {
        let Some(dir) = asterune_env::CAPTURE.os() else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).expect("capture dir");
        probe.step(4);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            sheet.save(dir.join(name)).expect("save the capture");
        }
    };

    probe.step(12);
    probe.capture();
    let rgba = probe.rgba.take().expect("a frame");
    let pixel = |(x, y): (f32, f32)| {
        let i = (y as usize * 1600 + x as usize) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2]]
    };
    let shown = pixel(at(1000.0, 475.0));
    assert!(
        shown[1] > 80 && shown[1] > shown[0] + 30 && shown[1] > shown[2] + 30,
        "the monitor shows the green wall: {shown:?}"
    );
    let _ = monitor;

    click(&mut probe, at(400.0, 230.0));
    assert_eq!(selection(&host), vec![dial]);
    let right = handle(&mut probe, "Right");
    assert!(
        (right.0 - at(400.0, 250.0).0).abs() < 1.5 && (right.1 - at(400.0, 250.0).1).abs() < 1.5,
        "its right side faces down: {right:?}"
    );
    shot(&mut probe, "gui-turned-selected.png");
    let cursor = probe
        .viewport("guiHandleAt", json!({ "x": right.0, "y": right.1 }))
        .expect("the view answers");
    assert_eq!(cursor["cursor"], json!("NsResize"), "{cursor}");
    drag(&mut probe, right, (right.0, right.1 + 30.0));
    assert_eq!(udim2(&host, dial, "Size"), [px(230), px(100)]);
    assert_eq!(udim2(&host, dial, "Position"), [px(285), px(115)]);
    let left = handle(&mut probe, "Left");
    assert!(
        (left.1 - at(400.0, 50.0).1).abs() < 1.5,
        "the far side stays: {left:?}"
    );

    click(&mut probe, at(720.0, 140.0));
    assert_eq!(selection(&host), vec![inner]);
    drag(&mut probe, at(720.0, 140.0), at(750.0, 140.0));
    let position = udim2(&host, inner, "Position");
    assert!(
        (position[0].scale - 0.4).abs() < 1e-4 && position[0].offset == 0,
        "30 of the canvas's 300 pixels: {position:?}"
    );

    let marquee = probe
        .viewport(
            "marquee",
            json!({ "x": at(330.0, 30.0).0, "y": at(330.0, 30.0).1, "width": 460.0, "height": 260.0 }),
        )
        .expect("the view answers");
    let mut caught: Vec<u64> = marquee
        .as_array()
        .expect("ids")
        .iter()
        .filter_map(Value::as_u64)
        .collect();
    caught.sort();
    let mut wanted = vec![dial, inner];
    wanted.sort();
    assert_eq!(caught, wanted, "{marquee}");

    probe.viewport("setGuiGrid", json!({ "step": 8 })).unwrap();
    click(&mut probe, at(400.0, 150.0));
    assert_eq!(selection(&host), vec![dial]);
    let before = udim2(&host, dial, "Position");
    {
        let from = at(400.0, 150.0);
        probe.mouse_move(from, 3);
        probe.mouse_down(from, 3);
        probe.mouse_move((from.0 + 6.0, from.1), 3);
        probe.mouse_move((from.0 + 13.0, from.1), 3);
        shot(&mut probe, "gui-turned-grid.png");
        probe.mouse_up(4);
    }
    probe.step(2);
    let held = udim2(&host, dial, "Position");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    probe.step(2);
    assert_eq!(udim2(&host, dial, "Position"), before);
    drag(&mut probe, at(400.0, 150.0), at(413.0, 150.0));
    assert_eq!(udim2(&host, dial, "Position"), held, "the same move twice");
    let after = udim2(&host, dial, "Position");
    assert_ne!(before, after, "it moved");
    let shown = overlay(&mut probe);
    let bounds = shown["items"][0]["bounds"].clone();
    let edge = bounds[0].as_f64().unwrap();
    assert!(
        (edge - 360.0).abs() < 0.02,
        "its left edge on the grid line at 360 (hole {hole:?}): {bounds}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn gui_box_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the GUI box captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let (mut project, card) = card_project("gui-box-capture");
    project.document_mut().set_selection([card.panel]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.announce_selection();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.step(6);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    probe.step(20);
    shot(&mut probe, "gui-box-selected.png");
    for (row, name) in [
        ("Padding", "gui-box-padding.png"),
        ("Layout", "gui-box-layout.png"),
    ] {
        host.invoke(
            "document.focusComponents",
            &json!({ "rows": [{ "id": card.panel, "name": row }], "targets": [] }),
        )
        .unwrap();
        probe
            .viewport(
                "setComponentFocus",
                json!({ "rows": [{ "id": card.panel, "name": row }] }),
            )
            .unwrap();
        shot(&mut probe, name);
    }
    probe
        .viewport("setComponentFocus", json!({ "rows": [] }))
        .unwrap();
    let hole = probe.rect(VIEWPORT_FRAME).expect("the hole");
    let from = (hole[0] + 280.0, hole[1] + 150.0);
    probe.mouse_move(from, 3);
    probe.mouse_down(from, 3);
    let centre = hole[0] + hole[2] / 2.0;
    probe.mouse_move((from.0 + 20.0, from.1 + 6.0), 3);
    probe.mouse_move((centre + 82.0, from.1 + 12.0), 3);
    shot(&mut probe, "gui-box-dragging.png");
    probe.mouse_up(4);
    let _ = card.second;
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn edit_commands_report_rejections() {
    super::tasks::run_feature_spec(include_str!("edit_feature.astra"), "edit_feature");
}
