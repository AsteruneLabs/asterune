use std::collections::HashSet;
use std::path::Path;

use super::*;
use crate::instance::{InstanceArena, InstanceId};
use crate::layout::{self, Changes, SaveOptions};
use crate::reflection::Variant;
use crate::serialize::json::encode_id;
use crate::world::World;

#[test]
fn derived_ids_resolve_to_source() {
    for instance in [1u64, 42, 0x8000_0000_0000_0001, u64::MAX - 7] {
        for source in [1u64, 7, 0x0123_4567_89ab_cdef, u64::MAX - 1] {
            let derived = derive_id(instance, source);
            assert_ne!(derived, source);
            assert_eq!(source_id(instance, derived), source);
        }
    }
    assert_ne!(
        derive_id(10, 5),
        derive_id(11, 5),
        "two instances of one scene have their own ids"
    );
    assert_ne!(derive_id(10, 5), derive_id(10, 6));
}

#[test]
fn scene_keys_are_paths() {
    assert!(is_scene_key("lobby"));
    assert!(is_scene_key("props/perk-machines/Juggernog"));
    for refused in ["", "a//b", "/a", "a/", ".hidden", "a/../b", "a\\b"] {
        assert!(!is_scene_key(refused), "{refused:?}");
    }
    assert_eq!(root_name("props/Crate"), "Crate");
}

const LID: u64 = 101;
const SIDE: u64 = 102;
const BOTTOM: u64 = 103;
const CRATE: u64 = 100;
const INSTANCE: u64 = 500;
const HANDLE: u64 = 600;

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn crate_scene(lid_height: f32) -> String {
    format!(
        r#"{{
	"class": "Object",
	"id": "{crate}",
	"children": [
		{{ "class": "Object", "id": "{bottom}", "name": "Bottom" }},
		{{ "class": "Object", "id": "{lid}", "name": "Lid",
		   "properties": {{ "LocalTransform": {{ "position": [0, {lid_height}, 0] }} }} }},
		{{ "class": "Object", "id": "{side}", "name": "Side", "attributes": {{ "Hue": 1 }} }}
	]
}}
"#,
        crate = encode_id(CRATE),
        bottom = encode_id(BOTTOM),
        lid = encode_id(LID),
        side = encode_id(SIDE),
    )
}

fn instance_file() -> String {
    format!(
        r#"{{
	"class": "Object",
	"id": "{instance}",
	"properties": {{ "LocalTransform": {{ "position": [4, 0, 0] }} }},
	"scene": {{
		"source": "props/Crate",
		"overrides": {{
			"{side}": {{ "attributes": {{ "Hue": 2 }} }},
			"{bottom}": {{ "removed": true }},
			"{lid}": {{ "children": [ {{ "class": "Object", "id": "{handle}", "name": "Handle" }} ] }}
		}}
	}}
}}
"#,
        instance = encode_id(INSTANCE),
        side = encode_id(SIDE),
        bottom = encode_id(BOTTOM),
        lid = encode_id(LID),
        handle = encode_id(HANDLE),
    )
}

fn project(name: &str) -> std::path::PathBuf {
    let root = crate::layout::tests::new_project(name);
    write(&root.join("scenes/props/Crate.json"), &crate_scene(1.0));
    write(&root.join("scenes/main/Crate.json"), &instance_file());
    root
}

fn read(root: &Path) -> (World, layout::SceneFiles) {
    layout::read_scene_world_with(
        root,
        "main",
        &layout::ReadOptions {
            cache: false,
            ..layout::ReadOptions::default()
        },
    )
    .map(|(world, files, _)| (world, files))
    .unwrap()
}

fn named(arena: &InstanceArena, under: InstanceId, name: &str) -> Option<InstanceId> {
    arena.find_first_child(under, name, false)
}

fn instance_root(world: &World) -> InstanceId {
    let scene = crate::layout::tests::scene_root(world);
    named(world.instances(), scene, "Crate").expect("the instance is in the scene")
}

#[test]
fn instance_is_source_with_overrides() {
    let root = project("scene-expand");
    let (world, files) = read(&root);
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    let arena = world.instances();
    let instance = instance_root(&world);
    let node = arena.get(instance).unwrap();
    assert_eq!(node.unique_id, Some(INSTANCE));
    assert_eq!(node.scene.as_deref(), Some(&SceneLink::new("props/Crate")));

    let lid = named(arena, instance, "Lid").expect("the source's nodes are the instance's");
    assert_eq!(arena.unique_id(lid), Some(derive_id(INSTANCE, LID)));
    assert_eq!(source_id(INSTANCE, arena.unique_id(lid).unwrap()), LID);
    let side = named(arena, instance, "Side").unwrap();
    assert_eq!(
        arena.get(side).unwrap().attributes.get("Hue"),
        Some(&Variant::Float(2.0)),
        "overridden"
    );
    assert!(named(arena, instance, "Bottom").is_none(), "removed");
    let handle = named(arena, lid, "Handle").expect("added under a node of the source");
    assert_eq!(arena.unique_id(handle), Some(HANDLE));
    assert!(
        (arena.world_pose(lid).unwrap().position.x - 4.0).abs() < 1e-5,
        "moved with its root"
    );
    assert!(files.templates.contains_key("props/Crate"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_serializes_only_instance_overrides() {
    let root = project("scene-save");
    let (mut world, files) = read(&root);
    let written = layout::write_scene(&root, &files, world.instances_mut(), false).unwrap();
    let text = std::fs::read_to_string(root.join("scenes/main/Crate.json")).unwrap();
    assert!(text.contains("\"source\": \"props/Crate\""), "{text}");
    for (id, what) in [(SIDE, "Hue"), (BOTTOM, "removed"), (LID, "Handle")] {
        assert!(text.contains(&encode_id(id)), "{id}: {text}");
        assert!(text.contains(what), "{what}: {text}");
    }
    assert!(
        !text.contains("\"Lid\""),
        "the source's nodes are not written: {text}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("scenes/props/Crate.json")).unwrap(),
        crate_scene(1.0),
        "the source is not written by the scene that instances it"
    );

    let (world, files) = read(&root);
    let plan = layout::plan_save(
        &root,
        &files,
        world.instances(),
        Changes::Some {
            changed: &HashSet::new(),
            touched: &HashSet::new(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    assert!(plan.is_empty(), "{plan:#?}");
    let _ = written;

    let (mut world, files) = read(&root);
    let instance = instance_root(&world);
    let lid = named(world.instances(), instance, "Lid").unwrap();
    world.instances_mut().set_name(lid, "Top".into()).unwrap();
    let changed: HashSet<InstanceId> = [lid].into();
    let plan = layout::plan_save(
        &root,
        &files,
        world.instances(),
        Changes::Some {
            changed: &changed,
            touched: &HashSet::new(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    assert_eq!(
        plan.writes.len(),
        1,
        "{:?}",
        plan.writes.iter().map(|w| &w.0).collect::<Vec<_>>()
    );
    assert_eq!(plan.writes[0].0, "scenes/main/Crate.json");
    let text = String::from_utf8(plan.writes[0].1.clone()).unwrap();
    assert!(text.contains("\"name\": \"Top\""), "{text}");
    layout::apply_plan(&root, plan, &mut |_| {}).unwrap();
    let (world, _) = read(&root);
    let instance = instance_root(&world);
    assert!(named(world.instances(), instance, "Top").is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn source_changes_propagate_to_instances() {
    let root = project("scene-source-change");
    write(&root.join("scenes/props/Crate.json"), &crate_scene(3.0));
    let (world, _) = read(&root);
    let arena = world.instances();
    let instance = instance_root(&world);
    let lid = named(arena, instance, "Lid").unwrap();
    assert!(
        (arena.world_pose(lid).unwrap().position.y - 3.0).abs() < 1e-5,
        "the lid follows its source"
    );
    let side = named(arena, instance, "Side").unwrap();
    assert_eq!(
        arena.get(side).unwrap().attributes.get("Hue"),
        Some(&Variant::Float(2.0)),
        "an override stays"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn source_node_removal_preserves_override() {
    let root = project("scene-stale");
    write(
        &root.join("scenes/props/Crate.json"),
        &format!(
            r#"{{ "class": "Object", "id": "{crate}", "children": [
                {{ "class": "Object", "id": "{bottom}", "name": "Bottom" }},
                {{ "class": "Object", "id": "{lid}", "name": "Lid" }}
            ] }}"#,
            crate = encode_id(CRATE),
            bottom = encode_id(BOTTOM),
            lid = encode_id(LID),
        ),
    );
    let (mut world, files) = read(&root);
    assert!(
        files
            .warnings
            .iter()
            .any(|warning| warning.contains("kept until it is resolved")),
        "{:?}",
        files.warnings
    );
    layout::write_scene(&root, &files, world.instances_mut(), false).unwrap();
    let saved = std::fs::read_to_string(root.join("scenes/main/Crate.json")).unwrap();
    assert!(
        saved.contains(&encode_id(SIDE)),
        "never silently dropped: {saved}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_source_preserves_instance_data() {
    let root = project("scene-missing");
    std::fs::remove_file(root.join("scenes/props/Crate.json")).unwrap();
    let (mut world, files) = read(&root);
    assert!(
        files
            .warnings
            .iter()
            .any(|warning| warning.contains("props/Crate")),
        "{:?}",
        files.warnings
    );
    let instance = instance_root(&world);
    assert!(world.instances().get(instance).unwrap().scene.is_some());
    layout::write_scene(&root, &files, world.instances_mut(), false).unwrap();
    let saved = std::fs::read_to_string(root.join("scenes/main/Crate.json")).unwrap();
    for id in [SIDE, BOTTOM, LID] {
        assert!(saved.contains(&encode_id(id)), "{saved}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_loader_warns_on_self_reference() {
    let root = project("scene-cycle");
    write(
        &root.join("scenes/props/Crate.json"),
        &format!(
            r#"{{ "class": "Object", "id": "{crate}", "children": [
                {{ "class": "Object", "id": "{inner}", "name": "Inner", "scene": {{ "source": "props/Crate" }} }}
            ] }}"#,
            crate = encode_id(CRATE),
            inner = encode_id(777),
        ),
    );
    let (_, files) = read(&root);
    assert!(
        files
            .warnings
            .iter()
            .any(|warning| warning.contains("instances itself")),
        "{:?}",
        files.warnings
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn nested_scene_expands_at_instance_location() {
    let root = project("scene-nested");
    write(
        &root.join("scenes/props/Shelf.json"),
        &format!(
            r#"{{ "class": "Object", "id": "{shelf}", "children": [
                {{ "class": "Object", "id": "{held}", "name": "Crate", "scene": {{ "source": "props/Crate" }} }}
            ] }}"#,
            shelf = encode_id(200),
            held = encode_id(201),
        ),
    );
    let side_in_shelf = derive_id(201, SIDE);
    write(
        &root.join("scenes/main/Shelf.json"),
        &format!(
            r#"{{ "class": "Object", "id": "{instance}", "scene": {{ "source": "props/Shelf", "overrides": {{
                "{side}": {{ "attributes": {{ "Hue": 9 }} }}
            }} }} }}"#,
            instance = encode_id(300),
            side = encode_id(side_in_shelf),
        ),
    );
    let (mut world, files) = read(&root);
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    let arena = world.instances();
    let scene = crate::layout::tests::scene_root(&world);
    let shelf = named(arena, scene, "Shelf").unwrap();
    let held = named(arena, shelf, "Crate").unwrap();
    assert!(
        arena.get(held).unwrap().scene.is_some(),
        "the inner instance knows its source"
    );
    let side = named(arena, held, "Side").unwrap();
    assert_eq!(arena.unique_id(side), Some(derive_id(300, side_in_shelf)));
    assert_eq!(
        arena.get(side).unwrap().attributes.get("Hue"),
        Some(&Variant::Float(9.0))
    );
    layout::write_scene(&root, &files, world.instances_mut(), false).unwrap();
    let saved = std::fs::read_to_string(root.join("scenes/main/Shelf.json")).unwrap();
    assert!(saved.contains(&encode_id(side_in_shelf)), "{saved}");
    assert!(
        !saved.contains("\"Crate\""),
        "the shelf's content is its source's: {saved}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn world_loads_instances_and_unloads_scenes() {
    use crate::scene::live::{LoadOptions, MemoryScenes, SceneEventKind, SceneState};
    let blobs = crate::blobs::MemoryBlobs::default();
    let mut world = World::new();
    world.set_scene_source(std::sync::Arc::new(MemoryScenes::new().with(
        SceneTemplate::from_json("props/Crate", &crate_scene(1.0), &blobs).unwrap(),
    )));
    let handle = crate::world_api::WorldEdit::new(&mut world)
        .load_scene("props/Crate", LoadOptions::default())
        .unwrap();
    assert_eq!(
        world.loaded_scene(handle).unwrap().state,
        SceneState::Loading
    );
    for _ in 0..200 {
        world.step_scenes();
        if world.loaded_scene(handle).unwrap().is_loaded() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let root = world.loaded_scene(handle).unwrap().root.unwrap();
    let lid = named(world.instances(), root, "Lid").unwrap();
    assert_eq!(world.scene_of(lid), Some(handle));
    assert_eq!(
        world.instances().get(root).unwrap().parent,
        Some(world.world_root_id())
    );
    let uid = world.instances().unique_id(root).unwrap();
    assert_eq!(
        crate::scene::source_id(uid, world.instances().unique_id(lid).unwrap()),
        LID
    );

    assert_eq!(world.pool_scene("props/Crate", 2), Ok(2));
    let one = world
        .instantiate_scene("props/Crate", Some(root), None)
        .unwrap();
    assert_eq!(world.pooled_count("props/Crate"), 1);
    assert!(world.return_to_pool(one));
    assert_eq!(world.pooled_count("props/Crate"), 2);

    assert!(world.unload_scene(handle));
    world.step_scenes();
    assert!(world.loaded_scene(handle).is_none());
    assert!(
        world.node(root).is_none(),
        "an unloaded scene's subtree is gone"
    );
    let kinds: Vec<SceneEventKind> = world
        .scene_events()
        .since(0)
        .map(|event| event.kind.clone())
        .collect();
    assert_eq!(
        kinds,
        [
            SceneEventKind::Loading,
            SceneEventKind::Loaded,
            SceneEventKind::Unloading,
            SceneEventKind::Unloaded
        ]
    );
}

#[test]
fn session_plays_with_scenes_from_bundle() {
    let root = project("play-with-bundle");
    let mut bundle = crate::game::load_bundle(&crate::game::pack_game(&root).unwrap()).unwrap();
    bundle.additive = vec!["props/Crate".into()];
    let arena = crate::serialize::load_astx(&bundle.by_key("main").unwrap().astx).unwrap();
    let mut world =
        World::from_instance_arena(crate::datamodel::RuntimeContext::Server, arena).unwrap();
    crate::game::begin_session(&mut world, &bundle, "main");
    assert_eq!(
        world.main_scene().map(|scene| scene.key.as_str()),
        Some("main")
    );
    for _ in 0..400 {
        world.step_scenes();
        if world.loaded_scenes().iter().all(|scene| scene.is_loaded()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    let crate_scene = world
        .loaded_scenes()
        .iter()
        .find(|scene| scene.key == "props/Crate")
        .expect("the scene played with is loaded");
    assert!(crate_scene.is_loaded(), "{:?}", crate_scene.error);
    let root_id = crate_scene.root.unwrap();
    assert!(named(world.instances(), root_id, "Lid").is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scenes_are_named_found_and_renamed() {
    let root = project("assets-module");
    write(
        &root.join("Server/Spawner.script.astra"),
        "local Assets = require(game:GetService(\"Shared\").Assets)\n\
         local crate = Assets.Scenes.Props.Crate\n\
         local name = \"props/Crate\"\n",
    );
    let written = layout::write_assets_module(&root, false)
        .unwrap()
        .expect("written");
    let module = std::fs::read_to_string(&written).unwrap();
    assert!(
        module.contains("Crate = scene(\"props/Crate\")"),
        "{module}"
    );
    assert!(module.contains("Main = scene(\"main\")"), "{module}");
    assert_eq!(
        layout::write_assets_module(&root, false).unwrap(),
        None,
        "unchanged: not written"
    );

    let found = layout::scene_references(&root, "props/Crate").unwrap();
    let hows: Vec<(&str, &str)> = found
        .iter()
        .map(|reference| (reference.file.as_str(), reference.how))
        .collect();
    assert!(
        hows.contains(&("scenes/main/Crate.json", "instance")),
        "{hows:?}"
    );
    assert!(
        hows.contains(&("Server/Spawner.script.astra", "module")),
        "{hows:?}"
    );
    assert!(
        hows.contains(&("Server/Spawner.script.astra", "text")),
        "{hows:?}"
    );

    let renamed = layout::rename_scene(&root, "props/Crate", "props/Box").unwrap();
    assert!(root.join("scenes/props/Box.json").is_file());
    let instance = std::fs::read_to_string(root.join("scenes/main/Crate.json")).unwrap();
    assert!(instance.contains("\"source\": \"props/Box\""), "{instance}");
    let script = std::fs::read_to_string(root.join("Server/Spawner.script.astra")).unwrap();
    assert!(script.contains("Assets.Scenes.Props.Box"), "{script}");
    assert!(
        script.contains("\"props/Crate\""),
        "a string is left for a person: {script}"
    );
    assert_eq!(renamed.strings.len(), 1);
    let (world, _) = read(&root);
    let crate_root = instance_root(&world);
    assert!(named(world.instances(), crate_root, "Lid").is_some());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_rename_prunes_emptied_folder() {
    let root = project("rename-prune");
    write(&root.join("scenes/kit/parts/Lamp.json"), &crate_scene(1.0));
    write(&root.join("scenes/kit/Keep.json"), &crate_scene(1.0));
    layout::rename_scene(&root, "kit/parts/Lamp", "Lamp").unwrap();
    assert!(root.join("scenes/Lamp.json").is_file());
    assert!(
        !root.join("scenes/kit/parts").exists(),
        "parts held only the lamp"
    );
    assert!(
        root.join("scenes/kit/Keep.json").is_file(),
        "kit still holds a scene"
    );
    assert!(
        layout::scene_key_free(&root, "kit/parts"),
        "the emptied folder's key is free again"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn renaming_directory_scene_leaves_file_name_prefixes_in_place() {
    let root = project("rename-prefix");
    write(
        &root.join("scenes/mainland.json"),
        &instance_file().replace("props/Crate", "main"),
    );
    let renamed = layout::rename_scene(&root, "main", "start").unwrap();
    assert!(root.join("scenes/start/Crate.json").is_file());
    let land = std::fs::read_to_string(root.join("scenes/mainland.json")).unwrap();
    assert!(land.contains("\"source\": \"start\""), "{land}");
    assert!(
        renamed
            .rewritten
            .iter()
            .any(|file| file == "scenes/mainland.json"),
        "{renamed:?}"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rust_module_names_scenes_as_constants() {
    let root = project("assets-module-rust");
    let tree = layout::assets_module::catalogue(&root).unwrap();
    let text = layout::assets_module::rust_module(&tree);
    assert!(text.contains("pub mod scenes {"), "{text}");
    assert!(text.contains("pub mod props {"), "{text}");
    assert!(
        text.contains(
            "pub const CRATE: asterune::SceneRef = asterune::SceneRef::new(\"props/Crate\");"
        ),
        "{text}"
    );
    assert_eq!(
        layout::assets_module::identifier("perk-machines"),
        "PerkMachines"
    );
    write(
        &root.join("asterune.json"),
        r#"{ "format": 1, "name": "R", "start": "main", "runtime": { "format": 1, "language": "rust", "gameplay": "game" } }"#,
    );
    std::fs::create_dir_all(root.join("game/src")).unwrap();
    let written = layout::write_assets_module(&root, true)
        .unwrap()
        .expect("written");
    assert_eq!(written, root.join("game/src/assets.rs"));
    assert_eq!(layout::assets_module::identifier("2d"), "_2d");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_deletion_requires_no_references() {
    let root = project("delete-scene");
    write(
        &root.join("scenes/props/Lamp.json"),
        r#"{ "class": "Object" }"#,
    );
    write(
        &root.join("scenes/rooms/Hall/scene.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &root.join("scenes/rooms/Hall/Light.json"),
        r#"{ "class": "Object" }"#,
    );
    write(
        &root.join("Server/Note.script.astra"),
        "local name = \"props/Lamp\"\n",
    );

    let used = layout::delete_scene(&root, "props/Crate")
        .unwrap_err()
        .to_string();
    assert!(
        used.contains("instance in scenes/main/Crate.json"),
        "{used}"
    );
    assert!(root.join("scenes/props/Crate.json").is_file());
    let start = layout::delete_scene(&root, "main").unwrap_err().to_string();
    assert!(start.contains("start"), "the game starts in it: {start}");

    assert_eq!(
        layout::delete_scene(&root, "props/Lamp").unwrap(),
        ["scenes/props/Lamp.json"]
    );
    assert!(
        !root.join("scenes/props/Lamp.json").exists(),
        "a string spelling it does not hold it"
    );
    assert_eq!(
        layout::delete_scene(&root, "rooms/Hall").unwrap(),
        ["scenes/rooms/Hall"]
    );
    assert!(
        !root.join("scenes/rooms").exists(),
        "a directory scene goes whole, and the folder it emptied with it"
    );
    assert!(
        root.join("scenes/props").is_dir(),
        "props still holds the crate"
    );
    let keys = layout::scene_keys(&root).unwrap();
    assert!(
        !keys
            .iter()
            .any(|key| key == "props/Lamp" || key == "rooms/Hall"),
        "{keys:?}"
    );
    assert!(layout::delete_scene(&root, "props/Lamp").is_err(), "gone");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_metadata_round_trips_in_place() {
    let root = project("scene-about");
    write(
        &root.join("scenes/props/Lamp.json"),
        "{\n\t\"class\": \"Object\",\n\t\"about\": { \"features\": [\"@me/kit:glow\"] }\n}\n",
    );
    let tags = vec!["light".to_owned(), "prop".to_owned()];
    layout::set_scene_about(&root, "props/Lamp", " Desk lamp ", "Warm, low", &tags).unwrap();
    let text = std::fs::read_to_string(root.join("scenes/props/Lamp.json")).unwrap();
    let order: Vec<usize> = ["\"title\"", "\"summary\"", "\"tags\"", "\"features\""]
        .iter()
        .map(|key| text.find(key).unwrap_or_else(|| panic!("{key} in {text}")))
        .collect();
    assert!(
        order.windows(2).all(|pair| pair[0] < pair[1]),
        "a save's order: {text}"
    );
    assert!(text.contains("\"Desk lamp\""), "trimmed: {text}");
    let manifest = layout::read_manifest(&root).unwrap();
    let lamp = manifest.scene("props/Lamp").expect("listed");
    assert_eq!(
        (lamp.title.as_str(), lamp.summary.as_str()),
        ("Desk lamp", "Warm, low")
    );
    assert_eq!(lamp.tags, tags);

    layout::set_scene_about(&root, "props/Lamp", "", "", &[]).unwrap();
    let text = std::fs::read_to_string(root.join("scenes/props/Lamp.json")).unwrap();
    assert!(
        !text.contains("title") && !text.contains("tags"),
        "emptied, left out: {text}"
    );
    assert!(text.contains("@me/kit:glow"), "its features stay: {text}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_progress_counts_own_asset_loads() {
    use crate::scene::live::{AssetStream, LoadOptions, MemoryScenes};
    let blobs = crate::blobs::MemoryBlobs::default();
    let smoke = format!(
        r#"{{
	"class": "Object",
	"id": "{root}",
	"children": [
		{{ "class": "ParticleEmitter", "id": "{a}", "name": "Smoke", "properties": {{ "Texture": "asset://smoke.png" }} }},
		{{ "class": "ParticleEmitter", "id": "{b}", "name": "Spark", "properties": {{ "Texture": "asset://spark.png" }} }}
	]
}}
"#,
        root = encode_id(CRATE),
        a = encode_id(BOTTOM),
        b = encode_id(LID),
    );
    let mut world = World::new();
    world.set_scene_source(std::sync::Arc::new(
        MemoryScenes::new().with(SceneTemplate::from_json("fx/Smoke", &smoke, &blobs).unwrap()),
    ));
    let report = |pending: &[&str]| AssetStream {
        pending: pending.len() as u32,
        completed: 0,
        pending_sources: pending.iter().map(|source| (*source).to_owned()).collect(),
    };
    world.note_asset_stream(report(&[]));
    let handle = crate::world_api::WorldEdit::new(&mut world)
        .load_scene("fx/Smoke", LoadOptions::default())
        .unwrap();
    assert_eq!(world.loaded_scene(handle).unwrap().progress(), 0.0);
    for _ in 0..200 {
        world.step_scenes();
        if world.loaded_scene(handle).unwrap().is_loaded() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    let progress = |world: &World| world.loaded_scene(handle).unwrap().progress();
    assert_eq!(progress(&world), 0.25, "read, nothing streamed yet");
    world.note_asset_stream(report(&[
        "asset://smoke.png",
        "asset://spark.png",
        "asset://other.png",
    ]));
    assert_eq!(progress(&world), 0.25);
    world.note_asset_stream(report(&["asset://spark.png", "asset://other.png"]));
    assert_eq!(
        progress(&world),
        0.25 + 0.75 * 0.5,
        "one of its two loads done"
    );
    world.note_asset_stream(report(&["asset://other.png"]));
    assert!(
        progress(&world) > 0.9 && progress(&world) < 1.0,
        "one quiet frame is not settled"
    );
    world.note_asset_stream(report(&["asset://other.png"]));
    assert_eq!(
        progress(&world),
        1.0,
        "another scene's load does not hold it back"
    );
    assert!(world.loaded_scene(handle).unwrap().is_streamed());
}
