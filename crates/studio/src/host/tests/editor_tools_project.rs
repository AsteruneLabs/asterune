use asterune_game_core::baked_lighting::{BAKE_STATE_BAKED, BAKE_STATE_STALE};
use asterune_game_core::instance::InstanceComponent;
use asterune_game_core::instance::object::Recipe;
use asterune_game_core::reflection::Variant;

use super::*;
use crate::document::fracture::pieces_of;

fn wait(host: &StudioHost, task: u64) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(600);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "task {task} finishes");
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let tasks = host.tasks.borrow();
    let record = tasks.record(task).unwrap();
    assert_eq!(
        record.state,
        crate::tasks::State::Done,
        "{:?}",
        record.error
    );
}

fn command(host: &StudioHost, command: Value) -> Value {
    host.invoke("document.command", &json!({ "command": command }))
        .unwrap_or_else(|error| panic!("{command}: {error:?}"))
}

fn set(host: &StudioHost, id: InstanceId, name: &str, value: Variant) {
    host.project
        .borrow_mut()
        .document_mut()
        .set_reflected_property(id, name, value)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
}

fn read(host: &StudioHost, id: InstanceId, name: &str) -> Variant {
    asterune_game_core::reflection::read(host.project.borrow().document().arena(), id, name)
        .unwrap_or_else(|error| panic!("{name}: {error:?}"))
}

fn color_map(host: &StudioHost, id: InstanceId) -> String {
    let project = host.project.borrow();
    let object = project.document().arena().object(id).unwrap();
    let mut surface = object
        .renderable
        .as_ref()
        .and_then(|look| look.surface.clone())
        .unwrap_or_default();
    surface
        .map_mut("ColorMap")
        .map(|held| held.clone())
        .unwrap_or_default()
}

fn content(value: Variant) -> String {
    match value {
        Variant::ContentId(text) | Variant::String(text) => text,
        other => panic!("not a content id: {other:?}"),
    }
}

fn object(
    host: &StudioHost,
    recipe: Recipe,
    name: &str,
    size: [f32; 3],
    position: [f32; 3],
) -> InstanceId {
    let mut project = host.project.borrow_mut();
    let document = project.document_mut();
    let id = document.insert_object(recipe, None).unwrap();
    document.rename(id, name).unwrap();
    if document.has_named_component(id, "RigidBody") {
        document
            .remove_components(&[id], "RigidBody", false)
            .unwrap();
    }
    drop(project);
    set(host, id, "Geometry.Size", Variant::Vector3(size));
    set(host, id, "Position", Variant::Vector3(position));
    id
}

#[test]
fn editor_tools_scene_remains_source_editable() {
    let written = asterune_env::WRITE_DEMO.os().map(std::path::PathBuf::from);
    let project = test_support::scratch_project("studio-editor-tools", "Editor Tools");
    let host = StudioHost::new(project);

    let ground = object(
        &host,
        Recipe::Block,
        "Ground",
        [48.0, 1.0, 48.0],
        [0.0, -0.5, 0.0],
    );
    set(
        &host,
        ground,
        "Renderable.Color",
        Variant::Color([0.42, 0.45, 0.4]),
    );
    let wall = object(
        &host,
        Recipe::Block,
        "Wall",
        [16.0, 5.0, 1.0],
        [0.0, 2.5, -6.0],
    );
    set(
        &host,
        wall,
        "Renderable.Color",
        Variant::Color([0.8, 0.78, 0.72]),
    );

    let graph = host
        .invoke(
            "texgraph.create",
            &json!({ "name": "Stone", "template": "Material" }),
        )
        .unwrap();
    let graph = graph["path"].as_str().unwrap().to_owned();
    assert_eq!(graph, "asset://TextureGraphs/Stone.texgraph");
    let monolith = object(
        &host,
        Recipe::Block,
        "Monolith",
        [3.0, 4.0, 1.2],
        [0.0, 2.0, -2.0],
    );
    host.project
        .borrow_mut()
        .document_mut()
        .make_editable(monolith)
        .unwrap();
    for channel in ["Texture", "Lightmap"] {
        command(
            &host,
            json!({ "command": "uv.unwrap", "id": monolith, "channel": channel }),
        );
    }
    let applied = host
        .invoke("texgraph.apply", &json!({ "ids": [monolith] }))
        .unwrap();
    assert_eq!(applied, json!([monolith]));
    let colour = color_map(&host, monolith);
    assert!(colour.starts_with(&format!("{graph}#")), "{colour}");

    let inside = format!("{graph}#BaseColor");
    host.project
        .borrow_mut()
        .document_mut()
        .add_components(&[monolith], "Destructible")
        .unwrap();
    set(
        &host,
        monolith,
        "Destructible.InsideTexture",
        Variant::ContentId(inside.clone()),
    );
    let started = command(
        &host,
        json!({ "command": "fracture.apply", "id": monolith, "pieces": 8, "seed": 3 }),
    );
    wait(&host, started["task"].as_u64().unwrap());
    let pieces = pieces_of(host.project.borrow().document(), monolith);
    assert_eq!(pieces.len(), 8);

    let curve = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let curve = document.insert_object(Recipe::Curve, None).unwrap();
        document.rename(curve, "Path").unwrap();
        curve
    };
    set(&host, curve, "Position", Variant::Vector3([0.0, 0.02, 6.0]));
    host.project
        .borrow_mut()
        .document_mut()
        .edit_curve(curve, "Lay out the road", |line| {
            line.points = [[-20.0, 4.0], [-8.0, -2.0], [6.0, 3.0], [20.0, -1.0]]
                .map(|[x, z]| asterune_geometry::CurvePoint::at(glam::Vec3::new(x, 0.0, z)))
                .to_vec();
            Ok(())
        })
        .unwrap();
    command(
        &host,
        json!({ "command": "curve.sweep", "id": curve, "profile": "Road" }),
    );
    let road = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .children(curve)
            .iter()
            .copied()
            .find(|id| arena.object(*id).is_some())
            .expect("the road")
    };
    set(
        &host,
        road,
        "Renderable.Color",
        Variant::Color([0.16, 0.16, 0.17]),
    );
    let road_size = |host: &StudioHost| {
        host.project
            .borrow()
            .document()
            .arena()
            .object(road)
            .unwrap()
            .size()
    };
    let before = road_size(&host);

    let lighting = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .find(|node| matches!(node.component, InstanceComponent::Environment(_)))
            .map(|node| node.id)
            .unwrap()
    };
    set(&host, lighting, "ClockTime", Variant::Float(15.8));
    host.project
        .borrow_mut()
        .document_mut()
        .add_components(&[lighting], "Lightmaps")
        .unwrap();
    let quality = if written.is_some() {
        "production"
    } else {
        "preview"
    };
    if written.is_none() {
        set(
            &host,
            lighting,
            "Lightmaps.TexelsPerMetre",
            Variant::Float(1.0),
        );
        set(&host, lighting, "Lightmaps.Samples", Variant::Int(16));
    }
    let started = host
        .invoke("lighting.bakeLightmaps", &json!({ "quality": quality }))
        .unwrap();
    wait(&host, started["task"].as_u64().unwrap());
    let status = host
        .invoke("lighting.lightmapStatus", &json!(null))
        .unwrap();
    assert_eq!(status["state"], json!(BAKE_STATE_BAKED), "{status}");
    let drawn_pieces = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        pieces
            .iter()
            .flat_map(|&piece| std::iter::once(piece).chain(arena.children(piece).to_vec()))
            .filter(|&id| {
                arena
                    .object(id)
                    .is_some_and(|object| object.geometry.is_some())
            })
            .count()
    };
    assert!(drawn_pieces > pieces.len(), "the pieces have cut faces");
    assert_eq!(status["objects"], json!(3 + drawn_pieces), "{status}");

    if let Some(folder) = &written {
        host.invoke("project.save", &json!(null)).unwrap();
        let root = host.project.borrow().root().to_path_buf();
        let _ = std::fs::remove_dir_all(folder);
        copy_dir(&root, folder);
    }

    let pixels = |host: &StudioHost| {
        asterune_game_core::assets::read_content(
            &color_map(host, monolith),
            asterune_game_core::assets::AssetKind::Image,
        )
        .expect("the graph's colour output")
    };
    let stone = pixels(&host);
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Finer stone", "edits": [{ "op": "setParameter", "name": "Scale", "default": 14.0 }] }),
    )
    .unwrap();
    assert_ne!(
        pixels(&host),
        stone,
        "the monolith's texture follows its graph"
    );
    let again = command(
        &host,
        json!({ "command": "fracture.apply", "id": monolith, "pieces": 5, "seed": 3 }),
    );
    wait(&host, again["task"].as_u64().unwrap());
    assert_eq!(
        pieces_of(host.project.borrow().document(), monolith).len(),
        5,
        "fractured again from its mesh"
    );
    assert_eq!(
        content(read(&host, monolith, "Destructible.InsideTexture")),
        inside
    );
    command(
        &host,
        json!({ "command": "curve.movePoint", "id": curve, "index": 3, "position": [20.0, 0.0, 9.0] }),
    );
    assert_ne!(road_size(&host), before, "the road follows its curve");
    let status = host
        .invoke("lighting.lightmapStatus", &json!(null))
        .unwrap();
    assert_eq!(
        status["state"],
        json!(BAKE_STATE_STALE),
        "the lightmaps know: {status}"
    );
}

pub(super) fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') || name == "sourcemap.json" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(&name));
        } else {
            std::fs::copy(&path, to.join(&name)).unwrap();
        }
    }
}

#[test]
#[ignore = "pictures for a person to look at"]
fn editor_tools_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sample =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/editor-tools");
    let root = asterune_testkit::scratch_path("studio-editor-tools-capture");
    copy_dir(&sample, &root);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(crate::StudioProject::open(&root).expect("the sample opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    probe.step(10);
    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [14.0, 9.0, 16.0], "focus": [0.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..12 {
            probe.step(4);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        probe.capture();
        let hole = probe
            .rect(asterune_engine::shell::VIEWPORT_FRAME)
            .expect("the viewport");
        let picture = image::RgbaImage::from_raw(1600, 900, probe.rgba.take().unwrap()).unwrap();
        let [x, y, width, height] = hole.map(|value| value.max(0.0) as u32);
        image::imageops::crop_imm(&picture, x, y, width.min(1600 - x), height.min(900 - y))
            .to_image()
            .save(dir.join(name))
            .unwrap();
    };
    shoot(&mut probe, "editor-tools-lit.png");
    let lighting = {
        let project = host.project.borrow();
        project
            .document()
            .arena()
            .iter()
            .find(|node| matches!(node.component, InstanceComponent::Environment(_)))
            .map(|node| node.id)
            .unwrap()
    };
    set(&host, lighting, "Lightmaps.Enabled", Variant::Bool(false));
    shoot(&mut probe, "editor-tools-unbaked.png");
    set(&host, lighting, "Lightmaps.Enabled", Variant::Bool(true));
    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [2.5, 3.0, 2.5], "focus": [0.0, 2.0, -2.0], "now": true }),
        )
        .unwrap();
    shoot(&mut probe, "editor-tools-monolith.png");
    probe
        .viewport(
            "viewport.lookAt",
            json!({ "eye": [14.0, 9.0, 16.0], "focus": [0.0, 1.0, 0.0], "now": true }),
        )
        .unwrap();
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "preferences.renderView", "target": 35 }),
    )
    .expect("the lightmap density view");
    shoot(&mut probe, "editor-tools-lightmap-density.png");
}
