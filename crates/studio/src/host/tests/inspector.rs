use super::*;

fn fixture(name: &str) -> std::path::PathBuf {
    let from =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/editor-tools");
    let root = asterune_testkit::scratch_path(name);
    super::editor_tools_project::copy_dir(&from, &root);
    root
}

fn run(host: &StudioHost, probe: &mut ShellProbe, id: &str, target: Value) {
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": id, "target": target }),
    )
    .unwrap_or_else(|error| panic!("{id}: {error:?}"));
    probe.step(8);
}

fn find(host: &StudioHost, name: &str) -> InstanceId {
    host.project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == name)
        .map(|node| node.id)
        .unwrap_or_else(|| panic!("{name} is in the fixture"))
}

fn select(host: &StudioHost, probe: &mut ShellProbe, id: InstanceId) {
    host.mcp_call("select_instances", &json!({ "ids": [id] }))
        .expect("select");
    probe.step(8);
}

#[test]
#[ignore = "pictures for a person to look at"]
fn inspector_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let root = fixture("studio-inspector-capture");
    let picture = image::RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([150 + x as u8, 70 + y as u8, 40, 255])
    });
    std::fs::create_dir_all(root.join("assets/Images")).unwrap();
    picture.save(root.join("assets/Images/Brick.png")).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).expect("the fixture opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    probe.step(10);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..6 {
            probe.step(3);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
        }
    };
    shoot(&mut probe, "inspector-00-place.png");
    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    shoot(&mut probe, "inspector-01-object.png");
    probe.step(20);
    probe.submit("PropertiesSearchBox", "mesh", 8);
    shoot(&mut probe, "inspector-01b-mesh.png");
    probe.submit("PropertiesSearchBox", "", 8);
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://TextureGraphs/Stone.texgraph"),
    );
    shoot(&mut probe, "inspector-02-graph.png");
    run(&host, &mut probe, "focus.back", Value::Null);
    shoot(&mut probe, "inspector-03-back.png");

    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://TextureGraphs/Stone.texgraph"),
    );
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://TextureGraphs/Stone.texgraph#node=1"),
    );
    shoot(&mut probe, "inspector-04-node.png");
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://Images/Brick.png"),
    );
    shoot(&mut probe, "inspector-05-image.png");
    let pages: Vec<String> =
        serde_json::from_value(host.invoke("lighting.viewLightmaps", &json!({})).unwrap()).unwrap();
    if let Some(page) = pages.first() {
        run(&host, &mut probe, "inspector.follow", json!(page));
        shoot(&mut probe, "inspector-06-lightmap.png");
    }
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("setting:viewport:editor.collisions"),
    );
    shoot(&mut probe, "inspector-07-setting.png");
    let task = host
        .invoke(
            "tasks.track",
            &json!({ "title": "Baking lights", "icon": "bake" }),
        )
        .unwrap();
    host.invoke(
        "tasks.report",
        &json!({ "id": task, "progress": 0.4, "stage": "Probes" }),
    )
    .unwrap();
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!(format!("task:{task}")),
    );
    shoot(&mut probe, "inspector-08-task.png");
    let curve = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let curve = document
            .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
            .unwrap();
        document.rename(curve, "Path").unwrap();
        curve
    };
    select(&host, &mut probe, curve);
    run(&host, &mut probe, "curve.point", json!(1));
    shoot(&mut probe, "inspector-09-point.png");
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!(format!("instance:{monolith}")),
    );
    run(&host, &mut probe, "inspector.new", Value::Null);
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://TextureGraphs/Stone.texgraph"),
    );
    shoot(&mut probe, "inspector-10-second-locked.png");
}

#[test]
fn stale_lineage_overrides_derived_marker() {
    super::tasks::run_feature_spec(include_str!("lineage_feature.astra"), "lineage_feature");
}

#[test]
fn edit_modes_enter_leave_and_follow_selection() {
    super::tasks::run_feature_spec(include_str!("modes_feature.astra"), "modes_feature");
}

#[test]
fn panel_focus_navigation_supports_backtracking() {
    super::tasks::run_feature_spec(include_str!("focus_feature.astra"), "focus_feature");
}

fn open(name: &str) -> (Rc<StudioHost>, ShellProbe) {
    open_with(name, false)
}

fn open_with(name: &str, drawn: bool) -> (Rc<StudioHost>, ShellProbe) {
    let root = fixture(name);
    let host = StudioHost::new(crate::StudioProject::open(&root).expect("the fixture opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, drawn).unwrap();
    probe.step(10);
    (host, probe)
}

#[test]
fn empty_selection_shows_scene_inspector() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-place");
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Main"));
    assert!(probe.holds("Group_Lighting") && probe.holds("Group_Output"));
    assert!(
        probe.holds("Action_lighting.viewLightmaps"),
        "the lightmaps open in the 2D view"
    );
    assert!(
        !probe.holds("PropertiesSearch"),
        "a short page needs no filter"
    );

    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Monolith"));
    host.mcp_call("select_instances", &json!({ "ids": [] }))
        .expect("select none");
    probe.step(8);
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Main"),
        "choosing nothing comes back to the place"
    );
    assert!(probe.press("Action_projects.settings", 20));
    assert!(probe.holds("Rail_runtime"), "the game's settings open");
}

#[test]
fn locked_inspector_edits_unselected_object() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-lock");
    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    assert!(probe.press("InspectorLock", 8), "the lock");
    let other = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| {
            node.class == asterune_game_core::instance::ClassId::Object && node.id != monolith
        })
        .map(|node| node.id)
        .expect("another Object");
    select(&host, &mut probe, other);
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Monolith"),
        "locked, the Inspector keeps the Monolith"
    );
    assert!(probe.holds("InspectorAway"), "and says the focus moved");
    assert!(
        probe.submit("Field_Transparency", "0.5", 10),
        "its Transparency"
    );
    let shown: Value = host
        .invoke("document.propertiesOf", &json!({ "id": monolith }))
        .expect("its cards");
    let transparency = shown["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["properties"].as_array().cloned().unwrap_or_default())
        .find(|row| row["name"] == "Renderable.Transparency")
        .and_then(|row| row["value"].as_f64());
    assert_eq!(
        transparency,
        Some(0.5),
        "the edit reaches the locked Object, not the chosen one"
    );
    assert!(probe.press("InspectorLock", 8), "unlocked");
    assert_ne!(
        probe.content("SubjectName").as_deref(),
        Some("Monolith"),
        "unlocked, it follows the focus again"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn object_inspector_adds_mesh_card() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open_with("studio-inspector-mesh", true);
    host.mcp_call(
        "edit_scene",
        &json!({ "label": "Add a crate", "operations": [{ "op": "create", "class": "Object", "recipe": "Block",
            "physics": "Static", "properties": { "Name": "Crate", "Geometry.Size": [2, 3, 4] } }] }),
    )
    .expect("a block");
    probe.step(4);
    let crate_id = find(&host, "Crate");
    host.invoke("document.select", &json!({ "ids": [crate_id] }))
        .expect("select");
    probe.step(20);
    assert!(probe.holds("Group_Mesh"), "a mesh's cost has a card");
    assert!(!probe.holds("Property_Triangles"), "it starts folded");
    assert!(probe.press("Group_Mesh", 8), "and opens");
    assert_eq!(
        probe
            .text_under("Property_Triangles")
            .first()
            .map(String::as_str),
        Some("12")
    );
    assert_eq!(
        probe
            .text_under("Property_Vertices")
            .first()
            .map(String::as_str),
        Some("24")
    );
    let actions = inspector_tools(&mut probe);
    assert!(
        !actions.is_empty() && actions.len() <= 4,
        "a menu of the tools that lead for it: {actions:?}"
    );
    assert!(
        actions.iter().any(|name| name == "fracture"),
        "a shape can be fractured from the Inspector: {actions:?}"
    );
    host.mcp_call(
        "edit_scene",
        &json!({ "label": "Add a folder", "operations": [{ "op": "create", "class": "Folder",
            "properties": { "Name": "Props" } }] }),
    )
    .expect("a folder");
    let folder = find(&host, "Props");
    host.invoke("document.select", &json!({ "ids": [folder] }))
        .expect("select");
    probe.step(20);
    assert!(!probe.holds("Group_Mesh"), "a Folder draws nothing");
    assert!(
        !inspector_tools(&mut probe)
            .iter()
            .any(|name| name == "fracture"),
        "nor can it be fractured"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn lineage(host: &StudioHost, subject: &str) -> Value {
    host.invoke("lineage.of", &json!({ "subject": subject }))
        .unwrap_or_else(|error| panic!("lineage of {subject}: {error}"))
}

fn subjects(links: &Value) -> Vec<String> {
    links
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|link| link["subject"].as_str().map(str::to_owned))
        .collect()
}

#[test]
fn lineage_joins_pieces_texture_slots_and_graph_users() {
    let root = fixture("studio-lineage");
    let host = StudioHost::new(crate::StudioProject::open(&root).expect("the fixture opens"));
    let monolith = find(&host, "Monolith");
    let graph = "asset://TextureGraphs/Stone.texgraph";

    let of_monolith = lineage(&host, &format!("instance:{monolith}"));
    let made_from = subjects(&of_monolith["madeFrom"]);
    assert!(
        made_from.contains(&format!("{graph}#BaseColor")),
        "its colour map is a graph output: {made_from:?}"
    );
    let pieces: Vec<u64> = of_monolith["usedBy"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|link| link["relation"] == "piece")
        .filter_map(|link| {
            link["subject"]
                .as_str()?
                .strip_prefix("instance:")?
                .parse()
                .ok()
        })
        .collect();
    assert_eq!(
        pieces.len(),
        8,
        "the fixture's Monolith is cut into eight pieces"
    );

    let of_piece = lineage(&host, &format!("instance:{}", pieces[0]));
    assert_eq!(
        of_piece["madeBy"]["subject"],
        json!(format!("instance:{monolith}")),
        "a piece is made by the Monolith"
    );

    let users = subjects(&lineage(&host, &format!("{graph}#BaseColor"))["usedBy"]);
    assert!(
        users.contains(&format!("instance:{monolith}")),
        "the output's users: {users:?}"
    );
    let of_output = lineage(&host, &format!("{graph}#Normal"));
    assert_eq!(
        subjects(&of_output["madeFrom"]),
        vec![graph.to_owned()],
        "an output is made from its graph"
    );

    assert!(
        host.invoke("lineage.of", &json!({ "subject": "Workspace" }))
            .is_err(),
        "a name is not a subject"
    );
}

#[test]
fn object_lineage_resolves_texture_graph_node() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-made-from");
    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    probe.step(10);
    assert!(
        probe.holds("Group_MadeFrom"),
        "an Object says what it is made from"
    );
    assert!(
        probe.holds("Group_Destruction"),
        "and the fractured one its pieces"
    );
    assert!(
        probe.press("ReferenceGoTo_Renderable.Surface.ColorMap", 10),
        "its colour map's arrow"
    );
    probe.step(10);
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Stone"),
        "the arrow follows it to its graph, opened for the Inspector"
    );
    assert!(probe.holds("Group_Nodes"), "the graph lists its nodes");
    if probe.names_with_prefix("ReferenceGoTo_").is_empty() {
        assert!(probe.press("Group_Nodes", 8), "a long list starts folded");
    }
    let node = probe
        .names_with_prefix("ReferenceGoTo_")
        .into_iter()
        .next()
        .expect("a node's arrow");
    assert!(probe.press(&node, 10), "a node's arrow");
    probe.step(6);
    assert!(probe.holds("InspectorBack"), "Back is offered");
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Noise 1"),
        "the node's page"
    );
    run(&host, &mut probe, "focus.back", Value::Null);
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Stone"),
        "Back returns to the graph"
    );
    run(&host, &mut probe, "focus.back", Value::Null);
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Monolith"),
        "and to the Monolith"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn generated_image_reports_size_and_opens_in_2d() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-image");
    let pages: Vec<String> = serde_json::from_value(
        host.invoke("lighting.viewLightmaps", &json!({}))
            .expect("the fixture's lightmaps"),
    )
    .unwrap();
    let page = pages.first().expect("a lightmap page").clone();
    run(&host, &mut probe, "inspector.follow", json!(page));
    probe.step(6);
    assert!(probe.holds("ImagePicture"), "its picture leads");
    assert!(probe.holds("Group_Image"));
    let size = probe
        .text_under("Property_Size")
        .first()
        .cloned()
        .unwrap_or_default();
    assert!(
        size.contains('×')
            && size
                .split('×')
                .all(|side| side.trim().parse::<u32>().is_ok_and(|n| n > 0)),
        "its size in pixels: {size:?}"
    );
    assert!(
        probe.holds("Image_Source"),
        "the 2D view comes with the image"
    );
    assert!(probe.holds("TabPin_Image"), "and offers to stay");
    let monolith = format!("instance:{}", find(&host, "Monolith"));
    run(&host, &mut probe, "inspector.follow", json!(monolith));
    assert!(
        !probe.holds("DockPanel_Image"),
        "it goes when the focus moves on"
    );
    run(&host, &mut probe, "inspector.follow", json!(page));
    assert!(probe.press("TabPin_Image", 6), "Keep This Panel");
    assert!(
        probe.holds("TabClose_Image"),
        "a kept panel closes like any other"
    );
    run(&host, &mut probe, "inspector.follow", json!(monolith));
    assert!(probe.holds("DockPanel_Image"), "a kept panel stays");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn second_inspector_lock_survives_restart() {
    let path = asterune_testkit::scratch_path("studio-inspector-second").with_extension("json");
    let _ = std::fs::remove_file(&path);
    crate::settings::pin_for_test(Some(path.clone()));
    let _process = asterune_engine::GpuLease::acquire();
    let root = fixture("studio-inspector-second");
    let mount = || {
        let host = StudioHost::new(crate::StudioProject::open(&root).expect("the fixture opens"));
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
        probe.step(10);
        (host, probe)
    };
    let (host, mut probe) = mount();
    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    run(&host, &mut probe, "inspector.new", Value::Null);
    probe.step(10);
    let second = probe
        .rect("DockPanel_Inspector2")
        .expect("the second Inspector docks");
    let first = probe
        .rect("DockPanel_Properties")
        .expect("beside the first");
    assert!(
        second[0] >= first[0] + first[2]
            || second[1] >= first[1] + first[3]
            || first[0] >= second[0] + second[2]
            || first[1] >= second[1] + second[3],
        "both on screen, not one behind the other: {first:?} {second:?}"
    );
    let other = find(&host, "Wall");
    select(&host, &mut probe, other);
    let in_second = probe.text_under("DockPanel_Inspector2");
    assert!(
        in_second.iter().any(|text| text == "Monolith"),
        "the second keeps the Monolith: {in_second:?}"
    );
    let in_first = probe.text_under("DockPanel_Properties");
    assert!(
        in_first.iter().any(|text| text == "Wall"),
        "the first follows the focus: {in_first:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    drop(probe);
    drop(host);

    let (host, mut probe) = mount();
    crate::settings::pin_for_test(None);
    let _ = std::fs::remove_file(&path);
    select(&host, &mut probe, other);
    let in_second = probe.text_under("DockPanel_Inspector2");
    assert!(
        in_second.iter().any(|text| text == "Monolith"),
        "the lock is kept with the layout: {in_second:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn reference_menu_lists_type_specific_openers() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-open");
    let monolith = find(&host, "Monolith");
    select(&host, &mut probe, monolith);
    probe.step(10);
    assert!(
        probe.right_click("ReferenceValue_Renderable.Surface.ColorMap", 10),
        "the colour map's reference"
    );
    assert!(
        probe.holds("MenuEntry_subject-open"),
        "the shared rows lead"
    );
    assert!(probe.holds("MenuEntry_subject-open-with"));
    assert!(probe.holds("MenuEntry_subject-inspect"));
    assert!(probe.press("MenuEntry_subject-open", 12));
    assert!(
        probe.holds("DockPanel_TextureGraph"),
        "the graph opens in its editor"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn row_value(host: &StudioHost, id: InstanceId, row: &str) -> Value {
    let shown: Value = host
        .invoke("document.propertiesOf", &json!({ "id": id }))
        .expect("its cards");
    shown["groups"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["properties"].as_array().cloned().unwrap_or_default())
        .find(|entry| entry["name"] == row)
        .map(|entry| entry["value"].clone())
        .unwrap_or(Value::Null)
}

#[test]
fn reference_drop_shows_hint_and_supports_undo() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-drag");
    let monolith = find(&host, "Monolith");
    let before = row_value(&host, monolith, "Renderable.TextureId");
    select(&host, &mut probe, monolith);
    assert!(probe.submit("PropertiesSearchBox", "texture", 8));
    probe.step(4);
    let from = probe
        .rect("Reference_Destructible.InsideTexture")
        .expect("the Made from row");
    let to = probe
        .rect("Reference_Texture")
        .expect("the Renderable's texture slot");
    let centre = |rect: [f32; 4]| (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    let (start, end) = (centre(from), centre(to));
    probe.mouse_move(start, 2);
    probe.mouse_down(start, 2);
    for step in 1..=8 {
        let t = step as f32 / 8.0;
        probe.mouse_move(
            (
                start.0 + (end.0 - start.0) * t,
                start.1 + (end.1 - start.1) * t,
            ),
            2,
        );
    }
    let ghost = probe.content("DragGhostLabel").unwrap_or_default();
    assert!(
        ghost.contains("Use as Texture"),
        "the ghost says what the drop does: {ghost:?}"
    );
    probe.mouse_up(8);
    let inside = row_value(&host, monolith, "Destructible.InsideTexture");
    assert!(
        inside
            .as_str()
            .is_some_and(|value| value.contains(".texgraph#")),
        "a graph output: {inside}"
    );
    assert_eq!(
        row_value(&host, monolith, "Renderable.TextureId"),
        inside,
        "the slot takes what was dragged"
    );
    host.mcp_call("undo", &json!({})).expect("undo");
    probe.step(4);
    assert_eq!(
        row_value(&host, monolith, "Renderable.TextureId"),
        before,
        "one undo takes the drop back"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn holds_within(probe: &ShellProbe, within: &str, name: &str) -> bool {
    let Some(outer) = probe.rect(within) else {
        return false;
    };
    probe.elements.iter().any(|(candidate, rect)| {
        candidate == name
            && rect[0] >= outer[0]
            && rect[1] >= outer[1]
            && rect[0] + rect[2] <= outer[0] + outer[2] + 0.5
            && rect[1] + rect[3] <= outer[1] + outer[3] + 0.5
    })
}

#[test]
fn derived_pieces_identify_source_across_views() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-derived");
    let monolith = find(&host, "Monolith");
    let derived: Value = host.invoke("lineage.derived", &json!({})).expect("derived");
    let pieces: Vec<u64> = derived
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["source"] == json!(monolith) && entry["relation"] == "piece")
        .filter_map(|entry| entry["id"].as_u64())
        .collect();
    assert_eq!(
        pieces.len(),
        8,
        "the fixture's Monolith is cut into eight pieces: {derived}"
    );
    let piece = pieces[0];
    select(&host, &mut probe, piece);
    probe.step(10);
    assert!(
        holds_within(&probe, &format!("Row_{piece}"), "RowDerived"),
        "the piece's row says another made it"
    );
    assert!(
        !holds_within(&probe, &format!("Row_{monolith}"), "RowDerived"),
        "its maker's does not"
    );

    let said = probe.content("MadeByText").unwrap_or_default();
    assert!(
        said == "Fracturing Monolith again replaces this piece.",
        "the Inspector names its maker: {said:?}"
    );
    let row = probe.rect("Reference_piece").expect("its Made from row");
    assert!(probe.hover(
        "Reference_piece",
        (row[0] + row[2] / 2.0, row[1] + row[3] / 2.0),
        6
    ));
    let lit = probe
        .viewport("viewport.state", json!({}))
        .expect("view state")["treeHover"]
        .clone();
    assert_eq!(
        lit,
        json!(monolith),
        "pointing at the row lights its maker in the view"
    );
    assert!(probe.unhover("Reference_piece", 6));
    let lit = probe
        .viewport("viewport.state", json!({}))
        .expect("view state")["treeHover"]
        .clone();
    assert_ne!(lit, json!(monolith), "and leaving it stops");

    assert!(probe.press("MadeByEditSource", 10), "the way to the source");
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Monolith"),
        "Edit the Source shows the Monolith"
    );

    let stale: Value = host.invoke("lineage.stale", &json!({})).expect("stale");
    let stale_objects = stale
        .as_array()
        .into_iter()
        .flatten()
        .filter(|link| {
            link["subject"]
                .as_str()
                .is_some_and(|subject| subject.starts_with("instance:"))
        })
        .count();
    run(
        &host,
        &mut probe,
        "viewport.show",
        json!({ "name": "stale", "on": true }),
    );
    let state = probe
        .viewport("viewport.state", json!({}))
        .expect("view state");
    assert_eq!(
        state["marked"],
        json!(pieces.len() + stale_objects),
        "Stale Results outlines the derived and the stale"
    );
    run(
        &host,
        &mut probe,
        "viewport.show",
        json!({ "name": "stale", "on": false }),
    );
    let state = probe
        .viewport("viewport.state", json!({}))
        .expect("view state");
    assert_eq!(state["marked"], json!(0), "and stops");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn stale_count_opens_inspector_review() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-stale-chip");
    let stale = |host: &StudioHost| -> Vec<String> {
        let links: Value = host.invoke("lineage.stale", &json!({})).expect("stale");
        subjects(&links)
    };
    assert!(
        stale(&host).is_empty() && !probe.holds("StaleChip"),
        "the fixture starts up to date: {:?}",
        stale(&host)
    );
    let (wall, monolith) = (find(&host, "Wall"), find(&host, "Monolith"));
    let made = host
        .invoke(
            "bake.newMaps",
            &json!({ "low": wall, "high": monolith, "run": false }),
        )
        .expect("a bake, never run");
    probe.step(12);
    let now = stale(&host);
    assert_eq!(now.len(), 1, "the new bake is stale: {now:?}");
    assert!(
        now[0].ends_with(made["path"].as_str().unwrap()),
        "{now:?} names {made}"
    );
    assert_eq!(
        probe.content("StaleCount").as_deref(),
        Some("1 stale"),
        "the chip counts it"
    );

    assert!(probe.press("StaleChip", 12), "the chip");
    let name = probe.content("SubjectName").unwrap_or_default();
    let file = made["path"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".bake");
    assert!(
        name.contains(file),
        "the Inspector shows the stale bake: {name:?} for {file}"
    );
    assert!(probe.holds("SubjectStale"), "and says it is out of date");
    assert_eq!(
        inspector_tools(&mut probe).first().map(String::as_str),
        Some("bring-up-to-date"),
        "Bring Up to Date leads its Tools"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn agents_inspect_subject_and_act_on_rows() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-agents");
    let monolith = find(&host, "Monolith");
    let subject = format!("instance:{monolith}");
    let call = |name: &str, args: Value| -> Value {
        let answer = host
            .mcp_call(name, &args)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        serde_json::from_str(answer["content"][0]["text"].as_str().expect("text")).expect("json")
    };
    let ask = |probe: &mut ShellProbe, args: Value| -> Value {
        let queued = call("inspect", args);
        let request = queued["request"].as_u64().expect("a request number");
        probe.step(4);
        call("inspect", json!({ "request": request }))
    };
    let row = |page: &Value, name: &str| -> Value {
        page["cards"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|card| card["rows"].as_array().cloned().unwrap_or_default())
            .find(|row| row["name"] == name)
            .unwrap_or_else(|| panic!("{name} in {page}"))
    };
    let outcome = |probe: &mut ShellProbe, queued: Value| -> Value {
        probe.step(4);
        let request = queued["request"].clone();
        call("commands", json!({ "action": "results" }))
            .as_array()
            .and_then(|results| {
                results
                    .iter()
                    .find(|result| result["request"] == request)
                    .cloned()
            })
            .unwrap_or_else(|| panic!("an outcome for {queued}"))
    };

    let page = ask(&mut probe, json!({ "subject": subject }));
    assert_eq!(page["found"], json!(true));
    assert_eq!(page["title"], json!("Monolith"));
    assert_eq!(page["kind"], json!("Object"));
    assert_eq!(row(&page, "Renderable.Transparency")["value"], json!("0"));
    assert_eq!(row(&page, "Parent")["readOnly"], json!(true));

    let set = call(
        "act",
        json!({ "subject": subject, "verb": "set", "name": "Renderable.Transparency", "value": 0.5 }),
    );
    assert_eq!(set["kind"], json!("instance"));
    assert_eq!(outcome(&mut probe, set)["ran"], json!(true));
    let page = ask(&mut probe, json!({ "subject": subject }));
    assert_eq!(row(&page, "Renderable.Transparency")["value"], json!("0.5"));
    assert!(host.project.borrow().document().can_undo());

    let missing = call(
        "act",
        json!({ "subject": subject, "verb": "set", "name": "Renderable.Nothing", "value": 1 }),
    );
    let refused = outcome(&mut probe, missing);
    assert_eq!(refused["ran"], json!(false));
    assert_eq!(refused["reason"], json!("Row not found"));
    let read_only = call(
        "act",
        json!({ "subject": subject, "verb": "set", "name": "Parent", "value": 1 }),
    );
    assert_eq!(
        outcome(&mut probe, read_only)["reason"],
        json!("Row is read-only")
    );
    assert!(
        host.mcp_call(
            "act",
            &json!({ "subject": "nothing at all", "verb": "focus" })
        )
        .is_err()
    );

    let focus = call("act", json!({ "subject": subject, "verb": "focus" }));
    assert_eq!(outcome(&mut probe, focus)["ran"], json!(true));
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Monolith"));
    let shown = ask(&mut probe, json!({}));
    assert_eq!(shown["subject"], json!(subject));
    assert_eq!(shown["title"], json!("Monolith"));
    let again = call(
        "act",
        json!({ "subject": subject, "verb": "set", "name": "Renderable.Transparency", "value": 0.25 }),
    );
    assert_eq!(outcome(&mut probe, again)["ran"], json!(true));
    let page = ask(&mut probe, json!({ "subject": subject }));
    assert_eq!(
        row(&page, "Renderable.Transparency")["value"],
        json!("0.25")
    );

    let gone = ask(&mut probe, json!({ "subject": "instance:999999" }));
    assert_eq!(gone["found"], json!(false));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn asset_hover_previews_and_selection_commits_once() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-try-on");
    let wall = find(&host, "Wall");
    select(&host, &mut probe, wall);
    show_panel(&host, &mut probe, "Assets");
    run(&host, &mut probe, "assets.navigate", json!("TextureGraphs"));
    let colour_map = || {
        host.project
            .borrow()
            .document()
            .arena()
            .object(wall)
            .and_then(|object| {
                object
                    .renderable
                    .as_ref()?
                    .surface
                    .as_ref()
                    .map(|surface| surface.color_map.clone())
            })
            .unwrap_or_default()
    };
    let preview = || {
        host.project
            .borrow()
            .document()
            .preview()
            .map(|open| open.label.clone())
    };
    let last_step = || {
        host.project
            .borrow()
            .document()
            .undo_label()
            .map(str::to_owned)
    };
    let bare = colour_map();
    const STONE: &str = "asset://TextureGraphs/Stone.texgraph#BaseColor";
    assert_ne!(bare, STONE);
    let history = last_step();
    let [x, y, w, h] = probe.rect("LibraryAsset_Stone").expect("the graph's tile");
    let middle = (x + w * 0.5, y + h * 0.5);

    probe.hover("LibraryAsset_Stone", middle, 6);
    assert_eq!(
        preview().as_deref(),
        Some("Use Stone on Wall"),
        "hovered, it is tried on"
    );
    assert_eq!(colour_map(), STONE, "its maps are on the Wall");
    assert_eq!(last_step(), history, "and nothing is recorded yet");

    probe.unhover("LibraryAsset_Stone", 6);
    assert_eq!(preview(), None, "moving away takes it back");
    assert_eq!(colour_map(), bare);

    probe.hover("LibraryAsset_Stone", middle, 6);
    assert!(probe.press("LibraryAsset_Stone", 6), "a press chooses it");
    assert_eq!(colour_map(), STONE, "still tried on while chosen");
    run(
        &host,
        &mut probe,
        "assets.use",
        json!("TextureGraphs/Stone.texgraph"),
    );
    assert_eq!(preview(), None);
    assert_eq!(colour_map(), STONE, "kept");
    assert_eq!(
        last_step().as_deref(),
        Some("Use Stone on Wall"),
        "as one step naming both"
    );
    probe.unhover("LibraryAsset_Stone", 6);
    assert_eq!(colour_map(), STONE, "leaving a kept one changes nothing");

    host.command("undo", &json!({})).expect("undo");
    probe.step(4);
    assert_eq!(colour_map(), bare, "one undo takes it all back");
    assert_eq!(last_step(), history);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn image_asset_displays_thumbnail_and_graph_icon() {
    let root = fixture("studio-inspector-pictures");
    let picture = image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 90, 40, 255]));
    std::fs::create_dir_all(root.join("assets/Images")).unwrap();
    picture.save(root.join("assets/Images/Brick.png")).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).expect("the fixture opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    probe.step(10);

    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://Images/Brick.png"),
    );
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Brick"));
    assert!(
        probe.holds("SubjectPicture") && !probe.holds("SubjectIcon"),
        "an image shows itself, as its tile does"
    );
    let said = probe.text_under("PropertiesPanel");
    for (label, value) in [("Texture format", "RGBA, 8-bit"), ("Mip levels", "5")] {
        let at = said
            .iter()
            .position(|text| text == label)
            .unwrap_or_else(|| panic!("{label} in {said:?}"));
        assert!(
            said[at.saturating_sub(1)..=at + 1]
                .iter()
                .any(|text| text == value),
            "{label}: {value} in {said:?}"
        );
    }
    run(
        &host,
        &mut probe,
        "inspector.follow",
        json!("asset://TextureGraphs/Stone.texgraph"),
    );
    assert!(
        !probe.holds("SubjectPicture") && probe.holds("SubjectIcon"),
        "a graph shows its kind's glyph"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn inspector_edits_settings_inline() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-setting");
    let subject = "setting:viewport:editor.collisions";
    let collides = |host: &StudioHost| -> Value {
        host.invoke("settings.state", &json!({}))
            .expect("the settings")["studio"]["editor.collisions"]
            .clone()
    };
    assert_eq!(collides(&host), json!(true));
    run(&host, &mut probe, "inspector.follow", json!(subject));
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Stop at collisions")
    );
    let said = probe.text_under("PropertiesPanel");
    assert!(
        said.iter().any(|text| text == "Viewport › Editing"),
        "it says where it lives: {said:?}"
    );

    let call = |name: &str, args: Value| -> Value {
        let answer = host
            .mcp_call(name, &args)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        serde_json::from_str(answer["content"][0]["text"].as_str().expect("text")).expect("json")
    };
    call(
        "act",
        json!({ "subject": subject, "verb": "set", "name": "value", "value": false }),
    );
    probe.step(6);
    assert_eq!(
        collides(&host),
        json!(false),
        "the page's switch writes the preference"
    );
    call(
        "act",
        json!({ "subject": subject, "verb": "press", "name": "default" }),
    );
    probe.step(6);
    assert_eq!(collides(&host), json!(true), "Reset puts the default back");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn inspector_edits_curve_points_inline() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-inspector-point");
    let curve = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let curve = document
            .insert_object(asterune_game_core::instance::object::Recipe::Curve, None)
            .unwrap();
        document.rename(curve, "Path").unwrap();
        curve
    };
    let points = |host: &StudioHost| -> Vec<Value> {
        host.invoke("curves.describe", &json!({ "id": curve }))
            .expect("the curve")["points"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let count = points(&host).len();
    assert!(count >= 2, "a new Curve has points");
    select(&host, &mut probe, curve);
    run(&host, &mut probe, "curve.point", json!(1));
    assert_eq!(
        probe.content("SubjectName"),
        Some(format!("Point 2 of {count}")),
        "choosing a point focuses it"
    );
    assert!(
        probe
            .text_under("PropertiesPanel")
            .iter()
            .any(|text| text == "Curve")
    );

    {
        let call = |name: &str, args: Value| -> Value {
            let answer = host.mcp_call(name, &args).unwrap();
            serde_json::from_str(answer["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        let queued = call("inspect", json!({ "subject": format!("point:{curve}:1") }));
        probe.step(4);
        let page = call("inspect", json!({ "request": queued["request"] }));
        assert_eq!(page["title"], json!("Point 2 of 3"));
        assert_eq!(
            page["cards"][1]["rows"][0]["name"],
            json!("Roll"),
            "agents read the same page: {page}"
        );
    }
    assert!(
        probe.submit("Field_Point scale", "2*0.75", 10),
        "its scale row takes a value"
    );
    assert_eq!(
        points(&host)[1]["scale"],
        json!(1.5),
        "the scale is written on that point"
    );
    assert!(host.project.borrow().document().can_undo());

    assert!(run_inspector_tool(&mut probe, "addPoint", 8));
    assert_eq!(
        points(&host).len(),
        count + 1,
        "Add Point puts one after it"
    );
    assert_eq!(
        probe.content("SubjectName"),
        Some(format!("Point 3 of {}", count + 1)),
        "and the new point is the focus"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn inspector_and_mcp_support_same_edit_workflow() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open_with("studio-acceptance-walk", true);
    let call = |name: &str, args: Value| -> Value {
        let answer = host
            .mcp_call(name, &args)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        serde_json::from_str(answer["content"][0]["text"].as_str().expect("text"))
            .unwrap_or(Value::Null)
    };
    let graph = "asset://TextureGraphs/Stone.texgraph";
    let node = format!("{graph}#node=1");
    let view = |call: &dyn Fn(&str, Value) -> Value| -> Value {
        call(
            "texture_graph",
            json!({ "action": "view", "path": "TextureGraphs/Stone.texgraph" }),
        )
    };
    let octaves = |view: &Value| -> f64 {
        view["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == 1)
            .unwrap()["values"]["octaves"]
            .as_f64()
            .unwrap()
    };
    let base_color = |view: &Value| -> String {
        let nodes = view["nodes"].as_array().unwrap();
        nodes.iter().find(|n| n["output"] == "BaseColor").unwrap()["thumbnail"].to_string()
    };
    let stale = |host: &StudioHost| -> Vec<String> {
        subjects(&host.invoke("lineage.stale", &json!({})).expect("stale"))
    };
    let wall = find(&host, "Wall");
    view(&call);
    call("texture_graph", json!({ "action": "apply", "ids": [wall] }));
    call(
        "texture_graph",
        json!({ "action": "export", "format": "Png" }),
    );
    probe.step(12);
    host.invoke("lineage.refresh", &json!({})).expect("rebuild");
    for _ in 0..600 {
        if stale(&host).is_empty() {
            break;
        }
        probe.step(5);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        stale(&host).is_empty(),
        "the walk starts up to date: {:?}",
        stale(&host)
    );

    select(&host, &mut probe, wall);
    probe.step(20);
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Wall"));
    assert!(
        probe.holds("Group_Renderable") && probe.holds("Group_Collider"),
        "its components"
    );
    if !probe.holds("Property_Lightmap") {
        assert!(probe.press("Group_Mesh", 8), "its Mesh card");
    }
    let lightmap = probe
        .text_under("Property_Lightmap")
        .first()
        .cloned()
        .unwrap_or_default();
    assert!(lightmap.ends_with("texels"), "its lightmap: {lightmap:?}");
    assert!(probe.holds("Group_MadeFrom"), "what it is made from");
    assert!(
        probe.press("ReferenceGoTo_Renderable.Surface.ColorMap", 10),
        "follow its colour map"
    );
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Stone"),
        "to the graph"
    );
    if !probe.holds("ReferenceGoTo_node:1") && probe.names_with_prefix("ReferenceGoTo_").is_empty()
    {
        assert!(probe.press("Group_Nodes", 8));
    }
    let first = probe
        .names_with_prefix("ReferenceGoTo_")
        .into_iter()
        .next()
        .expect("a node's arrow");
    assert!(probe.press(&first, 10), "follow a node");
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Noise 1"));
    let before = base_color(&view(&call));
    assert!(probe.submit("Field_octaves", "2", 30), "change its value");
    probe.step(20);
    let after = view(&call);
    assert_eq!(octaves(&after), 2.0, "the node takes it");
    assert_ne!(
        base_color(&after),
        before,
        "the colour the Wall wears is made again"
    );
    assert_eq!(
        stale(&host).len(),
        3,
        "its three exports are stale: {:?}",
        stale(&host)
    );
    assert_eq!(
        probe.content("StaleCount").as_deref(),
        Some("3 stale"),
        "the chip counts them"
    );
    assert!(probe.press("StaleChip", 12));
    assert!(
        probe.holds("SubjectStale"),
        "the Inspector shows them out of date"
    );
    assert!(
        run_inspector_tool(&mut probe, "bring-up-to-date", 30),
        "Bring Up to Date"
    );
    probe.step(10);
    assert!(
        stale(&host).is_empty(),
        "exported again: {:?}",
        stale(&host)
    );
    assert!(!probe.holds("StaleChip"), "and the chip goes");
    for _ in 0..3 {
        probe.press_key("ArrowLeft", false, false, true, None, 8);
    }
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Wall"),
        "Alt+← walks back to the Wall"
    );

    let ask = |probe: &mut ShellProbe, subject: &str| -> Value {
        let queued = call("inspect", json!({ "subject": subject }));
        let request = queued["request"].as_u64().expect("a request number");
        probe.step(4);
        call("inspect", json!({ "request": request }))
    };
    let act = |probe: &mut ShellProbe, args: Value| {
        let queued = call("act", args.clone());
        probe.step(12);
        let results = call("commands", json!({ "action": "results" }));
        let outcome = results
            .as_array()
            .and_then(|all| {
                all.iter()
                    .find(|one| one["request"] == queued["request"])
                    .cloned()
            })
            .unwrap_or_else(|| panic!("an outcome for {args}"));
        assert_eq!(outcome["ran"], true, "{args}: {outcome}");
    };
    let page = ask(&mut probe, &format!("instance:{wall}"));
    let cards: Vec<&str> = page["cards"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|card| card["name"].as_str())
        .collect();
    assert!(
        cards.contains(&"Renderable") && cards.contains(&"Mesh"),
        "{cards:?}"
    );
    let mesh = page["cards"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["name"] == "Mesh")
        .unwrap();
    assert!(
        mesh["rows"].to_string().contains("texels"),
        "the lightmap: {mesh}"
    );
    let output = format!("{graph}#BaseColor");
    assert!(
        page["madeFrom"]
            .as_array()
            .unwrap()
            .iter()
            .any(|from| from == &json!(output)),
        "{}",
        page["madeFrom"]
    );
    act(&mut probe, json!({ "subject": output, "verb": "focus" }));
    act(&mut probe, json!({ "subject": graph, "verb": "focus" }));
    act(&mut probe, json!({ "subject": node, "verb": "focus" }));
    let shown = ask(&mut probe, &node);
    assert!(
        shown["cards"].to_string().contains("\"octaves\""),
        "the node's values: {shown}"
    );
    let before = base_color(&view(&call));
    act(
        &mut probe,
        json!({ "subject": node, "verb": "set", "name": "octaves", "value": 4 }),
    );
    let after = view(&call);
    assert_eq!(octaves(&after), 4.0);
    assert_ne!(base_color(&after), before);
    let export = "asset://Images/Stone/Stone_BaseColor.png";
    let page = ask(&mut probe, export);
    assert_eq!(page["freshness"], "stale", "{page}");
    assert_eq!(page["madeBy"], graph);
    assert_eq!(
        page["actions"][0]["key"], "bring-up-to-date",
        "{}",
        page["actions"]
    );
    act(
        &mut probe,
        json!({ "subject": export, "verb": "action", "name": "bring-up-to-date" }),
    );
    assert!(
        stale(&host).is_empty(),
        "exported again: {:?}",
        stale(&host)
    );
    act(
        &mut probe,
        json!({ "subject": format!("instance:{wall}"), "verb": "focus" }),
    );
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Wall"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn node_page_refreshes_after_external_edit() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = open("studio-acceptance-walk");
    let graph = "asset://TextureGraphs/Stone.texgraph";
    run(&host, &mut probe, "texgraph.open", json!(graph));
    run(
        &host,
        &mut probe,
        "inspector.show",
        json!(format!("{graph}#node=1")),
    );
    probe.step(10);
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Noise 1"));
    let octaves = |probe: &ShellProbe| probe.text_under("Field_octaves").join(" ");
    assert!(
        !octaves(&probe).contains('7'),
        "not yet: {:?}",
        octaves(&probe)
    );
    host.invoke(
        "texgraph.edit",
        &json!({
            "label": "octaves",
            "edits": [{ "op": "set", "id": 1, "name": "octaves", "value": 7 }],
        }),
    )
    .expect("edit");
    probe.step(10);
    assert!(
        octaves(&probe).contains('7'),
        "the page shows it: {:?}",
        octaves(&probe)
    );
}
