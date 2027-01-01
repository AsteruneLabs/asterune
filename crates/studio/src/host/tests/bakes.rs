use asterune_game_core::assets::AssetPath;
use asterune_game_core::instance::object::{ComponentKind, Recipe};
use glam::Vec3;

use std::rc::Rc;

use asterune_engine::shell;

use super::*;
use crate::StudioDocument;

fn wait(host: &StudioHost, task: u64) -> crate::tasks::State {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "the bake finishes");
        host.pump_tasks();
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    host.tasks.borrow().record(task).unwrap().state
}

fn block(document: &mut StudioDocument, recipe: Recipe, size: Vec3, color: [f32; 4]) -> InstanceId {
    let id = document.insert_object(recipe, None).expect("an object");
    document
        .edit("shape", |arena| {
            arena.edit_builtin(id, ComponentKind::Geometry, |object| {
                object.geometry.as_mut().unwrap().size = size;
            });
            arena.edit_builtin(id, ComponentKind::Renderable, |object| {
                object.renderable.as_mut().unwrap().color = color;
            });
            Ok(())
        })
        .unwrap();
    id
}

fn undo(host: &StudioHost) {
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
}

fn surface_map(host: &StudioHost, id: InstanceId, map: &str) -> String {
    let project = host.project.borrow();
    let mut look = project
        .document()
        .arena()
        .object(id)
        .unwrap()
        .renderable
        .clone()
        .unwrap();
    look.surface
        .as_mut()
        .and_then(|surface| surface.map_mut(map).map(|held| held.clone()))
        .unwrap_or_default()
}

fn decode(host: &StudioHost, content: &str) -> image::RgbaImage {
    let path = AssetPath::parse(content).unwrap().join(&host.assets_root());
    image::open(path).expect("a written map").to_rgba8()
}

fn lid(document: &mut StudioDocument) -> InstanceId {
    use asterune_geometry::{Corner, EditableMesh, Face};
    let id = block(document, Recipe::Block, Vec3::splat(4.0), [1.0; 4]);
    let mesh = document.make_editable(id).expect("editable");
    document
        .edit_mesh(mesh, "lid", |edit: &mut EditableMesh| {
            edit.positions = [[-2.0, -2.0], [2.0, -2.0], [2.0, 2.0], [-2.0, 2.0]]
                .map(|[x, z]| Vec3::new(x, 2.0, z))
                .to_vec();
            let corner = |vertex: u32, u: f32, v: f32| Corner::new(vertex, glam::Vec2::new(u, v));
            edit.faces = vec![Face::new(vec![
                corner(3, 0.0, 1.0),
                corner(2, 1.0, 1.0),
                corner(1, 1.0, 0.0),
                corner(0, 0.0, 0.0),
            ])];
        })
        .expect("a quad");
    id
}

#[test]
fn detail_bake_to_low_mesh_supports_undo() {
    let mut project = scratch_project("bake-maps");
    let document = project.document_mut();
    let low = lid(document);
    let high = block(document, Recipe::Ball, Vec3::splat(4.0), [1.0; 4]);
    let host = StudioHost::new(project);

    let view = host
        .invoke(
            "bake.newMaps",
            &json!({ "low": low, "high": high, "run": false }),
        )
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    assert_eq!(view["stale"], true, "never run");
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 64, "height": 64, "samples": 8, "distance": 1.0, "maps": ["Normal"] } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);

    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert_eq!(view["stale"], false, "{view}");
    let normal = view["outputs"][0]["file"].as_str().unwrap().to_owned();
    let picture = decode(&host, &normal);
    assert_eq!(picture.dimensions(), (64, 64));
    let middle = picture.get_pixel(32, 32);
    assert!(
        middle[0].abs_diff(128) < 8 && middle[1].abs_diff(128) < 8 && middle[2] > 248,
        "{middle:?}"
    );
    for (x, y) in [(48, 32), (16, 32), (32, 48), (32, 16)] {
        let texel = picture.get_pixel(x, y);
        let lean = texel[0].abs_diff(128).max(texel[1].abs_diff(128));
        let level = texel[0].abs_diff(128).min(texel[1].abs_diff(128));
        assert!(
            (56..=76).contains(&lean) && level < 10,
            "({x}, {y}) {texel:?}"
        );
        assert!(texel[2].abs_diff(238) <= 6, "({x}, {y}) {texel:?}");
    }
    assert_eq!(
        surface_map(&host, low, "NormalMap"),
        normal,
        "put on the low mesh"
    );

    undo(&host);
    assert_eq!(
        surface_map(&host, low, "NormalMap"),
        "",
        "putting it on is one step"
    );

    host.project
        .borrow_mut()
        .document_mut()
        .edit("shrink", |arena| {
            arena.edit_builtin(high, ComponentKind::Geometry, |object| {
                object.geometry.as_mut().unwrap().size = Vec3::splat(3.0);
            });
            Ok(())
        })
        .unwrap();
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert_eq!(view["stale"], true, "its high mesh changed");
}

#[test]
fn material_bake_writes_colour_in_srgb() {
    let mut project = scratch_project("bake-material");
    let document = project.document_mut();
    let target = block(
        document,
        Recipe::Block,
        Vec3::splat(2.0),
        [0.2, 1.0, 0.0, 1.0],
    );
    let host = StudioHost::new(project);
    let view = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 32, "height": 32, "maps": ["Color", "Roughness"] } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    let outputs = view["outputs"].as_array().unwrap();
    assert_eq!(outputs.len(), 2, "{view}");
    let color = outputs
        .iter()
        .find(|output| output["map"] == "Color")
        .unwrap()["file"]
        .as_str()
        .unwrap();
    let picture = decode(&host, color);
    let covered = picture
        .pixels()
        .find(|p| p[1] > 200)
        .expect("a covered texel");
    assert!(
        covered[0].abs_diff(124) <= 2 && covered[2] <= 2,
        "{covered:?}"
    );
    assert_eq!(
        surface_map(&host, target, "ColorMap"),
        "",
        "not put on unless asked"
    );

    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "apply": true } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    assert_eq!(surface_map(&host, target, "ColorMap"), color);
    let look = host
        .project
        .borrow()
        .document()
        .arena()
        .object(target)
        .unwrap()
        .renderable
        .clone()
        .unwrap();
    assert_eq!(
        &look.color[..3],
        &[1.0, 1.0, 1.0],
        "its colour is in the map now"
    );
    undo(&host);
    let look = host
        .project
        .borrow()
        .document()
        .arena()
        .object(target)
        .unwrap()
        .renderable
        .clone()
        .unwrap();
    assert_eq!(&look.color[..3], &[0.2, 1.0, 0.0], "one step");
}

#[test]
fn material_bake_invalidates_only_on_input_changes() {
    let root = scratch_project("bake-fresh").root().to_path_buf();
    let picture = root.join("assets/Images/Speck.png");
    std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))
        .save(&picture)
        .unwrap();
    let mut project = crate::StudioProject::open(&root).unwrap();
    let document = project.document_mut();
    let scene = document
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .map(|node| node.id);
    let target = block(
        document,
        Recipe::Block,
        Vec3::splat(2.0),
        [0.2, 1.0, 0.0, 1.0],
    );
    document.reparent(target, scene).unwrap();
    let host = StudioHost::new(project);
    let edit = |target: InstanceId,
                change: fn(&mut asterune_game_core::instance::object::Renderable)| {
        host.project
            .borrow_mut()
            .document_mut()
            .edit("look", |arena| {
                arena.edit_builtin(target, ComponentKind::Renderable, |object| {
                    change(object.renderable.as_mut().unwrap())
                });
                Ok(())
            })
            .unwrap();
    };
    edit(target, |look| {
        look.texture = Some("asset://Images/Speck.png".into())
    });
    let view = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 16, "height": 16 } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let stale = || {
        host.invoke("bake.view", &json!({ "path": path })).unwrap()["stale"]
            .as_bool()
            .unwrap()
    };
    assert!(!stale(), "fresh once run");

    edit(target, |look| look.cast_shadow = false);
    assert!(!stale(), "its shadow is not what it bakes");
    edit(target, |look| look.color = [1.0, 0.0, 0.0, 1.0]);
    assert!(stale(), "its colour is");
    edit(target, |look| look.color = [0.2, 1.0, 0.0, 1.0]);
    assert!(!stale(), "and back as it was");

    host.project.borrow_mut().save().unwrap();
    host.reload_scene_from_disk().unwrap();
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert!(
        view["problem"].is_null() && view["stale"] == false,
        "reopened, it is what it was: {view}"
    );

    std::thread::sleep(std::time::Duration::from_millis(20));
    image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255]))
        .save(&picture)
        .unwrap();
    assert!(stale(), "its picture changed");
}

#[test]
fn bake_is_scoped_to_source_scene() {
    let mut project = scratch_project("bake-place");
    let target = block(
        project.document_mut(),
        Recipe::Block,
        Vec3::splat(2.0),
        [0.2, 1.0, 0.0, 1.0],
    );
    let host = StudioHost::new(project);
    let place = host.project.borrow().scene_key().unwrap().to_owned();
    let view = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    let file = AssetPath::parse(&path).unwrap().join(&host.assets_root());
    let mut bake = asterune_bake::Bake::parse(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(bake.place, place, "made here");

    bake.place = "Caves".to_owned();
    std::fs::write(&file, bake.to_bytes()).unwrap();
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert!(
        view["problem"].as_str().unwrap().contains("Caves"),
        "{view}"
    );
    assert!(
        host.invoke("bake.run", &json!({ "path": path })).is_err(),
        "not run on this place's Object"
    );
}

#[test]
fn missing_source_blocks_bake() {
    let mut project = scratch_project("bake-gone");
    let document = project.document_mut();
    let low = block(document, Recipe::Block, Vec3::ONE, [1.0; 4]);
    let high = block(document, Recipe::Ball, Vec3::ONE, [1.0; 4]);
    let host = StudioHost::new(project);
    let path = host
        .invoke(
            "bake.newMaps",
            &json!({ "low": low, "high": high, "run": false }),
        )
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_owned();
    host.project
        .borrow_mut()
        .document_mut()
        .delete([high])
        .unwrap();
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert!(
        view["problem"]
            .as_str()
            .is_some_and(|problem| problem == "Bake source missing: World/Ball"),
        "{view}"
    );
    assert!(host.invoke("bake.run", &json!({ "path": path })).is_err());
    undo(&host);
    undo(&host);
    assert!(
        host.invoke("bake.view", &json!({ "path": path })).is_err(),
        "making it is one step"
    );
}

#[test]
fn bake_commands_follow_selection_and_host() {
    super::tasks::run_feature_spec(include_str!("bakes_feature.astra"), "bakes_feature");
}

#[test]
fn bakes_panel_lists_bake_and_opens_maps() {
    let mut project = scratch_project("bake-panel");
    let document = project.document_mut();
    let low = lid(document);
    let high = block(document, Recipe::Ball, Vec3::splat(4.0), [1.0; 4]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let view = host
        .invoke(
            "bake.newMaps",
            &json!({ "low": low, "high": high, "name": "Lid", "run": false }),
        )
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    host.invoke("bake.set", &json!({ "path": path, "changes": { "width": 256, "height": 256, "distance": 1.0, "maps": ["Normal", "Occlusion", "Curvature"] } }))
        .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);

    let selected: Vec<_> = host.project.borrow().document().selection().collect();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(12);
    assert!(
        !probe.holds("BakesPanel"),
        "a saved bake does not open its panel on load"
    );
    assert_ne!(
        probe.content("SubjectName").as_deref(),
        Some("Lid"),
        "nor takes the Inspector"
    );
    assert_eq!(
        host.project
            .borrow()
            .document()
            .selection()
            .collect::<Vec<_>>(),
        selected,
        "nor changes the selection"
    );
    host.mcp_call(
        "commands",
        &json!({ "action": "run", "id": "bake.open", "target": path }),
    )
    .expect("open");
    probe.step(12);
    assert!(
        probe.holds("BakesPanel") && probe.holds("BakeRow_Lid"),
        "the bake is listed: {:?}",
        probe.logs
    );
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Lid"),
        "the chosen bake is the Inspector's"
    );
    assert_eq!(
        probe.text_under("BakeState"),
        vec!["Up to date".to_owned()],
        "and says where it stands"
    );
    assert!(
        probe.holds("BakeOutput_Curvature"),
        "its outputs are offered"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for _ in 0..4 {
            probe.capture();
            probe.step(2);
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(dir.join("bakes-panel.png"))
                .unwrap();
        }
    }
    assert!(probe.press("BakeOutput_Normal", 12));
    assert!(
        probe.holds("ImageViewPanel") && probe.holds("ImagePicture"),
        "the map opens in the 2D view"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        for _ in 0..5 {
            probe.capture();
            probe.step(2);
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .expect("rgba")
                .save(std::path::PathBuf::from(dir).join("bakes-normal-map.png"))
                .unwrap();
        }
    }
}

#[test]
fn self_bake_exposes_uv_mask_to_texture_graph() {
    use asterune_geometry::{Corner, EditableMesh, Face};
    let mut project = scratch_project("bake-uv-mask");
    let document = project.document_mut();
    let low = lid(document);
    document
        .edit_mesh(low, "half", |edit: &mut EditableMesh| {
            let corner = |vertex: u32, u: f32, v: f32| Corner::new(vertex, glam::Vec2::new(u, v));
            edit.faces = vec![Face::new(vec![
                corner(3, 0.0, 1.0),
                corner(2, 0.5, 1.0),
                corner(1, 0.5, 0.0),
                corner(0, 0.0, 0.0),
            ])];
        })
        .unwrap();
    let host = StudioHost::new(project);

    let view = host
        .invoke("bake.newMaps", &json!({ "low": low, "run": false }))
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    assert_eq!(
        view["maps"],
        json!(["Occlusion", "Curvature", "UvMask", "UvIslands"]),
        "{view}"
    );
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 32, "height": 32, "samples": 4 } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    let mask = view["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|output| output["map"] == "UvMask")
        .expect("a mask")["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let picture = decode(&host, &mask);
    assert_eq!(picture.get_pixel(8, 16).0, [255; 4], "inside the island");
    assert_eq!(picture.get_pixel(24, 16).0, [0, 0, 0, 255], "outside it");

    host.invoke(
        "texgraph.create",
        &json!({ "name": "Masked", "template": "Blank" }),
    )
    .unwrap();
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Mask", "edits": [
            { "op": "add", "kind": "Image", "at": [0, 0], "values": { "image": mask } },
            { "op": "add", "kind": "Output", "at": [200, 0], "from": 2, "values": { "name": "Mask" } },
        ] }),
    )
    .unwrap();
    let bytes = asterune_game_core::assets::read_content(
        "asset://TextureGraphs/Masked.texgraph#Mask?size=32",
        asterune_game_core::assets::AssetKind::Image,
    )
    .expect("the graph's output");
    let graph = crate::host::image_view::decode(&bytes).expect("the 2D view reads it");
    assert!(graph.texel(8, 16)[0] > 0.95, "{:?}", graph.texel(8, 16));
    assert!(graph.texel(24, 16)[0] < 0.05, "{:?}", graph.texel(24, 16));
}

#[test]
fn distance_bake_preserves_near_material() {
    let mut project = scratch_project("bake-far-look");
    let target = block(
        project.document_mut(),
        Recipe::Block,
        Vec3::splat(2.0),
        [0.2, 1.0, 0.0, 1.0],
    );
    let host = StudioHost::new(project);
    let path = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_owned();
    let view = host
        .invoke(
            "bake.set",
            &json!({ "path": path, "changes": { "width": 16, "height": 16, "maps": ["Color"], "apply": true, "farLevel": 2 } }),
        )
        .unwrap();
    assert_eq!(view["farLevel"], 2, "{view}");
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let color = host.invoke("bake.view", &json!({ "path": path })).unwrap()["outputs"][0]["file"]
        .as_str()
        .unwrap()
        .to_owned();

    let worn = |host: &StudioHost| {
        let project = host.project.borrow();
        let object = project.document().arena().object(target).unwrap().clone();
        (
            object.renderable.as_ref().unwrap().color,
            object.far_look().cloned(),
        )
    };
    let (own, far) = worn(&host);
    assert_eq!(
        &own[..3],
        &[0.2, 1.0, 0.0],
        "close up it keeps its own look"
    );
    let far = far.expect("a far look");
    assert_eq!(
        (far.from_level, far.color_map.as_deref()),
        (2, Some(color.as_str()))
    );
    assert_eq!(
        surface_map(&host, target, "ColorMap"),
        "",
        "the map is not on its own surface"
    );
    undo(&host);
    assert!(
        worn(&host).1.is_none(),
        "one undo step takes the far look off"
    );

    let refused = host.invoke(
        "bake.set",
        &json!({ "path": host.invoke("bake.newMaps", &json!({ "low": target, "run": false })).unwrap()["path"], "changes": { "farLevel": 1 } }),
    );
    assert!(refused.is_err(), "a maps bake is not a look");
}

#[test]
fn model_file_bake_skips_editable_conversion() {
    use asterune_game_core::reflection::Variant;
    let mut project = scratch_project("bake-model-file");
    let document = project.document_mut();
    let head = block(document, Recipe::Block, Vec3::ONE, [1.0; 4]);
    let glb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../mesh-import/fixtures/waver.glb")
        .to_string_lossy()
        .into_owned();
    document
        .set_reflected_property(head, "Geometry.Asset", Variant::ContentId(glb))
        .unwrap();
    let host = StudioHost::new(project);
    let view = host
        .invoke("bake.newMaps", &json!({ "low": head, "run": false }))
        .unwrap();
    let path = view["path"].as_str().unwrap().to_owned();
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 32, "height": 32, "samples": 4 } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    assert_eq!(view["stale"], false, "{view}");
    let mask = view["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|output| output["map"] == "UvMask")
        .expect("a mask")["file"]
        .as_str()
        .unwrap()
        .to_owned();
    let picture = decode(&host, &mask);
    let white = picture.pixels().filter(|pixel| pixel.0[0] == 255).count();
    assert!(
        white > 32 && white < 32 * 32,
        "{white} of {} texels",
        32 * 32
    );
}

#[test]
fn material_bake_uses_project_material() {
    let mut project = scratch_project("bake-project-material");
    let root = crate::library::root(&project);
    let sources = asterune_testkit::scratch_path("bake-project-material-sources");
    std::fs::create_dir_all(&sources).unwrap();
    let picture = sources.join("Split_Color.png");
    image::RgbaImage::from_fn(64, 64, |x, _| {
        if x < 32 {
            image::Rgba([255, 0, 0, 255])
        } else {
            image::Rgba([0, 0, 255, 255])
        }
    })
    .save(&picture)
    .unwrap();
    crate::library::import_material(
        &root,
        &crate::library::MaterialRequest {
            name: "Split".into(),
            folder: vec!["materials".into()],
            base: "Brick".into(),
            maps: std::collections::BTreeMap::from([(
                "color".to_owned(),
                crate::library::prepare_map(&picture).unwrap(),
            )]),
            tuning: Default::default(),
        },
        crate::library::Conflict::KeepBoth,
    )
    .unwrap();
    let document = project.document_mut();
    let target = block(document, Recipe::Block, Vec3::splat(1.0), [1.0; 4]);
    let brick = asterune_game_core::enums::MATERIALS
        .iter()
        .position(|(name, _)| *name == "Brick")
        .unwrap() as u8;
    use asterune_game_core::reflection::Variant;
    let service = document
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Materials)
        .map(|node| node.id)
        .unwrap();
    let variant = document
        .insert_instance(
            asterune_game_core::instance::ClassId::MaterialVariant,
            Some(service),
        )
        .unwrap();
    document.rename(variant, "Split").unwrap();
    let brick_value = asterune_game_core::enums::MATERIALS[usize::from(brick)].1;
    for (property, value) in [
        (
            "BaseMaterial",
            Variant::Enum(asterune_game_core::reflection::EnumValue {
                enum_name: "Material",
                value: brick_value,
            }),
        ),
        (
            "MaterialAsset",
            Variant::String("asset://materials/Split".into()),
        ),
        ("MetersPerTile", Variant::Float(0.28)),
    ] {
        document
            .set_reflected_property(variant, property, value)
            .unwrap();
    }
    document
        .edit("material", |arena| {
            arena.edit_builtin(target, ComponentKind::Renderable, |object| {
                let look = object.renderable.as_mut().unwrap();
                look.material = brick;
                look.material_variant = Some("Split".into());
            });
            Ok(())
        })
        .unwrap();
    let host = StudioHost::new(project);
    let path = host
        .invoke("bake.newMaterial", &json!({ "id": target, "run": false }))
        .unwrap()["path"]
        .as_str()
        .unwrap()
        .to_owned();
    host.invoke(
        "bake.set",
        &json!({ "path": path, "changes": { "width": 64, "height": 64, "maps": ["Color"] } }),
    )
    .unwrap();
    let task = host.invoke("bake.run", &json!({ "path": path })).unwrap()["task"]
        .as_u64()
        .unwrap();
    assert_eq!(wait(&host, task), crate::tasks::State::Done);
    let view = host.invoke("bake.view", &json!({ "path": path })).unwrap();
    let color = view["outputs"][0]["file"].as_str().unwrap().to_owned();
    let picture = decode(&host, &color);
    let red = picture.pixels().filter(|p| p[0] > 150 && p[2] < 60).count();
    let blue = picture.pixels().filter(|p| p[2] > 150 && p[0] < 60).count();
    assert!(red > 64 && blue > 64, "red {red}, blue {blue}: {view}");
}

#[test]
fn graph_edit_reloads_only_consumers() {
    use asterune_game_core::assets::{AssetChange, AssetWatch};
    let host = StudioHost::new(scratch_project("graph-edit-touches"));
    for name in ["Base", "Other"] {
        host.invoke(
            "texgraph.create",
            &json!({ "name": name, "template": "Blank" }),
        )
        .unwrap();
    }
    host.invoke(
        "texgraph.create",
        &json!({ "name": "Reader", "template": "Blank" }),
    )
    .unwrap();
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Read", "edits": [
            { "op": "add", "kind": "Image", "at": [0, 0], "values": { "image": "asset://TextureGraphs/Base.texgraph#Out?size=8" } },
        ] }),
    )
    .unwrap();
    host.invoke(
        "texgraph.open",
        &json!({ "path": "asset://TextureGraphs/Base.texgraph" }),
    )
    .unwrap();
    let mut watch = AssetWatch::new();
    host.invoke(
        "texgraph.edit",
        &json!({ "label": "Add", "edits": [{ "op": "add", "kind": "Image", "at": [0, 0] }] }),
    )
    .unwrap();
    let change = watch.poll();
    let AssetChange::Files(files) = &change else {
        panic!("not the whole library: {change:?}");
    };
    assert_eq!(
        files,
        &vec![
            "asset://TextureGraphs/Base.texgraph".to_owned(),
            "asset://TextureGraphs/Reader.texgraph".to_owned(),
        ],
        "the graph and the graph reading it"
    );
    assert!(change.reaches("asset://TextureGraphs/Reader.texgraph#Out"));
    assert!(!change.reaches("asset://TextureGraphs/Other.texgraph#Out"));
}

#[test]
fn cross_graph_drag_undo_restores_both_graphs() {
    let host = StudioHost::new(scratch_project("graph-drag-two-files"));
    for name in ["First", "Second"] {
        host.invoke(
            "texgraph.create",
            &json!({ "name": name, "template": "Blank" }),
        )
        .unwrap();
    }
    let root = host.assets_root();
    let file = |name: &str| root.join(format!("TextureGraphs/{name}.texgraph"));
    let before =
        [file("First"), file("Second")].map(|path| std::fs::read_to_string(path).expect("written"));
    for name in ["First", "Second"] {
        host.invoke(
            "texgraph.open",
            &json!({ "path": format!("asset://TextureGraphs/{name}.texgraph") }),
        )
        .unwrap();
        host.invoke(
            "texgraph.edit",
            &json!({ "label": "Rename", "coalesce": "1:name", "edits": [{ "op": "set", "id": 1, "name": "name", "value": "Dragged" }] }),
        )
        .unwrap();
    }
    undo(&host);
    let after = [file("First"), file("Second")].map(|path| std::fs::read_to_string(path).ok());
    assert_eq!(
        after,
        before.map(Some),
        "both graphs as they were, neither deleted"
    );
}
