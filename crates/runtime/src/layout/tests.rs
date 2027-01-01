use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::*;
use crate::instance::{ClassId, InstanceArena, InstanceComponent, InstanceId, ScriptComponent};
use crate::world::World;

static PROJECT_DIR: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn project_dir_lock() -> std::sync::MutexGuard<'static, ()> {
    PROJECT_DIR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(crate) fn new_project(name: &str) -> PathBuf {
    let root = asterune_testkit::scratch_path(name);
    std::fs::create_dir_all(root.join("scenes/main")).unwrap();
    std::fs::write(
        root.join("scenes/main/scene.json"),
        "{ \"class\": \"Folder\" }\n",
    )
    .unwrap();
    std::fs::write(
        root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "test-project", "name": "Test", "start": "main" }"#,
    )
    .unwrap();
    root
}

fn script(
    arena: &mut InstanceArena,
    class: ClassId,
    name: &str,
    parent: InstanceId,
    source: &str,
    runs_on: u8,
) -> InstanceId {
    let id = arena.allocate(
        class,
        name,
        InstanceComponent::Script(ScriptComponent {
            source: source.into(),
            disabled: false,
            runs_on,
            starts_early: false,
            cooked: None,
        }),
    );
    arena.set_parent(id, Some(parent)).unwrap();
    id
}

fn service(world: &World, class: ClassId) -> InstanceId {
    world.data_model.get_service(class).unwrap()
}

pub(crate) fn scene_root(world: &World) -> InstanceId {
    world.world_root_id()
}

fn part(world: &mut World, name: &str, parent: InstanceId, x: f32) -> InstanceId {
    world.spawn_under(
        crate::world_api::Object::block()
            .named(name)
            .anchored()
            .at(glam::Vec3::new(x, 1.0, 0.0)),
        parent,
    )
}

fn sample(root: &Path) -> (World, SceneFiles) {
    let (mut world, files) = read_scene_world(root, "main").unwrap();
    let world_root = scene_root(&world);
    let base = part(&mut world, "Baseplate", world_root, 0.0);
    part(&mut world, "Part", world_root, 1.0);
    part(&mut world, "Part", world_root, 2.0);
    part(&mut world, "a/b: c?", world_root, 3.0);
    let arena = world.instances_mut();
    let town = arena.allocate(ClassId::Folder, "Town", InstanceComponent::None);
    arena.set_parent(town, Some(world_root)).unwrap();
    let empty = arena.allocate(ClassId::Folder, "Empty", InstanceComponent::None);
    arena.set_parent(empty, Some(world_root)).unwrap();
    let model = arena.allocate(
        ClassId::Object,
        "Fountain",
        InstanceComponent::Object(Default::default()),
    );
    arena.set_parent(model, Some(town)).unwrap();
    let pointer = arena.allocate(
        ClassId::Weld,
        "Target",
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: Some(base),
            object1: None,
            enabled: true,
            captured: None,
        }),
    );
    arena.set_parent(pointer, Some(model)).unwrap();
    let _ = arena.add_tag(model, "Water");
    let server = service(&world, ClassId::Server);
    let shared = service(&world, ClassId::Shared);
    let arena = world.instances_mut();
    script(
        arena,
        ClassId::Script,
        "Main",
        server,
        "print('hi')\n",
        crate::side::RUNS_ON_SERVER,
    );
    let mode = script(
        arena,
        ClassId::ModuleScript,
        "Mode",
        shared,
        "return {}\n",
        crate::side::RUNS_ON_AUTO,
    );
    script(
        arena,
        ClassId::ModuleScript,
        "Rules",
        mode,
        "return 2\n",
        crate::side::RUNS_ON_AUTO,
    );
    script(
        arena,
        ClassId::ModuleScript,
        "Config.server",
        shared,
        "return 'not a server script'\n",
        crate::side::RUNS_ON_AUTO,
    );
    (world, files)
}

fn read_back(root: &Path) -> (World, SceneFiles) {
    read_scene_world_with(
        root,
        "main",
        &ReadOptions {
            cache: false,
            ..ReadOptions::default()
        },
    )
    .map(|(world, files, _)| (world, files))
    .unwrap()
}

fn files_on_disk(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for entry in asterune_fs::tree::Walk::new(root) {
        if let Ok(entry) = entry
            && entry.kind() == asterune_fs::tree::Kind::File
            && !entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .starts_with(".asterune")
            && !entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .starts_with("blobs")
            && entry.path().strip_prefix(root).unwrap() != Path::new(MANIFEST_FILE)
        {
            out.push(
                entry
                    .path()
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
    out.sort();
    out
}

#[test]
fn unchanged_place_round_trip_skips_writes() {
    let root = new_project("layout-round-trip");
    let (mut world, files) = sample(&root);
    let files = write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let on_disk = files_on_disk(&root);
    for expected in [
        "scenes/main/Baseplate.json",
        "scenes/main/Town/Fountain.json",
        "Server/Main.server.astra",
        "Shared/Mode/init.astra",
        "Shared/Mode/Rules.astra",
        "Shared/Config%2Eserver.astra",
        "scenes/main/a%2Fb%3A c%3F.json",
    ] {
        assert!(
            on_disk.iter().any(|path| path == expected),
            "{expected} missing from {on_disk:#?}"
        );
    }
    assert_eq!(
        on_disk
            .iter()
            .filter(|p| p.starts_with("scenes/main/Part"))
            .count(),
        2,
        "{on_disk:#?}"
    );
    assert!(
        !on_disk.iter().any(|p| p.ends_with(".meta.json")),
        "no script needs a sidecar: {on_disk:#?}"
    );
    assert!(
        !on_disk.iter().any(|p| p.contains("Town/init.json")),
        "a plain folder has no init.json"
    );

    let (mut loaded, loaded_files) = read_back(&root);
    let root_a = world.data_model.root;
    let root_b = loaded.data_model.root;
    crate::serialize::json::tests::assert_same_subtree(
        world.instances(),
        root_a,
        loaded.instances(),
        root_b,
    );
    assert_eq!(loaded_files.files.len(), files.files.len());

    let none = HashSet::new();
    let plan = plan_save(
        &root,
        &loaded_files,
        loaded.instances(),
        Changes::Some {
            changed: &none,
            touched: &HashSet::new(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    assert!(plan.is_empty(), "{plan:#?}");
    let again = write_scene(&root, &loaded_files, loaded.instances_mut(), true).unwrap();
    assert_eq!(files_on_disk(&root), on_disk);
    assert_eq!(
        again.files,
        files
            .files
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect::<std::collections::BTreeMap<_, _>>()
            .into_iter()
            .map(|(k, mut v)| {
                v.modified_ns = again.files[&k].modified_ns;
                (k, v)
            })
            .collect()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn edit_writes_single_file_and_rename_moves_it() {
    let root = new_project("layout-one-edit");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let (mut world, files) = read_back(&root);
    let base = world
        .instances()
        .iter()
        .find(|n| n.name == "Baseplate")
        .unwrap()
        .id;
    {
        let mut at = world.world_pose(base).unwrap();
        at.position.x = 9.0;
        world.set_object_world_frame(base, "Transform", at).unwrap();
    }
    let changed: HashSet<InstanceId> = [base].into();
    let plan = plan_save(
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
    assert_eq!(plan.writes[0].0, "scenes/main/Baseplate.json");
    assert!(plan.moves.is_empty() && plan.deletes.is_empty());
    let files = apply_plan(&root, plan, &mut |_| {}).unwrap();

    let town = world
        .instances()
        .iter()
        .find(|n| n.name == "Town")
        .unwrap()
        .id;
    world.instances_mut().set_name(town, "City".into()).unwrap();
    let changed: HashSet<InstanceId> = [town].into();
    let plan = plan_save(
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
        plan.moves,
        vec![(
            "scenes/main/Town/Fountain.json".to_owned(),
            "scenes/main/City/Fountain.json".to_owned()
        )]
    );
    let files = apply_plan(&root, plan, &mut |_| {}).unwrap();
    assert!(
        !root.join("scenes/main/Town").exists(),
        "the emptied directory goes"
    );
    let (loaded, _) = read_back(&root);
    crate::serialize::json::tests::assert_same_subtree(
        world.instances(),
        world.data_model.root,
        loaded.instances(),
        loaded.data_model.root,
    );
    let _ = files;
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unchanged_instances_keep_text() {
    let root = new_project("layout-verbatim");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let path = root.join("scenes/main/Town/Fountain.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replacen(
        "\t\"tags\": [",
        "\t\"attributes\": {\n\t\t\"Speed\": 1.50\n\t},\n\t\"tags\": [",
        1,
    );
    assert_ne!(edited, text);
    std::fs::write(&path, &edited).unwrap();
    let (mut world, files) = read_back(&root);
    let model = world
        .instances()
        .iter()
        .find(|n| n.name == "Fountain")
        .unwrap()
        .id;
    let pointer = world
        .instances()
        .iter()
        .find(|n| n.name == "Target")
        .unwrap()
        .id;
    world
        .instances_mut()
        .set_name(pointer, "Aim".into())
        .unwrap();
    let changed: HashSet<InstanceId> = [pointer].into();
    let plan = plan_save(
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
    assert_eq!(plan.writes.len(), 1);
    let written = String::from_utf8(plan.writes[0].1.clone()).unwrap();
    assert!(written.contains("\"name\": \"Aim\""));
    assert!(
        written.contains("\"Speed\": 1.50"),
        "the model did not change: its text stays\n{written}"
    );
    let plan = plan_save(
        &root,
        &files,
        world.instances(),
        Changes::All,
        &SaveOptions {
            verbatim: false,
            ..SaveOptions::default()
        },
    )
    .unwrap();
    let canonical = plan
        .writes
        .iter()
        .find(|(p, _)| p.ends_with("Fountain.json"))
        .unwrap();
    assert!(String::from_utf8_lossy(&canonical.1).contains("\"Speed\": 1.5\n"));
    let _ = model;
    std::fs::remove_dir_all(root).unwrap();
}

fn read_back_err(root: &Path) -> String {
    match read_scene_world_with(
        root,
        "main",
        &ReadOptions {
            cache: false,
            ..ReadOptions::default()
        },
    ) {
        Ok(_) => panic!("expected an error"),
        Err(error) => error.to_string(),
    }
}

#[test]
fn cached_reopen_skips_parsing() {
    let root = new_project("layout-cache");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let (_, _, first) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    assert!(first.parsed > 0);
    crate::blobs::flush_background();
    let (_, _, second) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    assert_eq!(second.parsed, 0, "{second:?}");
    assert_eq!(second.cached, first.parsed);
    for entry in std::fs::read_dir(root.join(".asterune/cache/shards"))
        .unwrap()
        .flatten()
    {
        std::fs::write(entry.path(), b"junk").unwrap();
    }
    let (_, _, third) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    assert_eq!(third.parsed, first.parsed);
    crate::blobs::flush_background();
    let (_, _, fourth) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    assert_eq!(fourth.parsed, 0, "the corrupt shards were replaced");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cache_preserves_empty_scene_instance_holder() {
    let root = new_project("layout-cache-link-holder");
    let scenes = root.join("scenes");
    std::fs::create_dir_all(scenes.join("props")).unwrap();
    std::fs::create_dir_all(scenes.join("main")).unwrap();
    std::fs::write(
        scenes.join("props/Crate.json"),
        r#"{ "class": "Object", "id": "0000000000001" }"#,
    )
    .unwrap();
    std::fs::write(
        scenes.join("main/Yard.json"),
        r#"{ "class": "Object", "id": "0000000000002", "children": [ {
            "class": "Object", "id": "0000000000003", "name": "Crate",
            "scene": { "source": "props/Crate" }
        } ] }"#,
    )
    .unwrap();
    for cached in [0, 1] {
        let (world, files, stats) =
            read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
        crate::blobs::flush_background();
        assert_eq!(stats.cached, cached);
        assert_eq!(files.warnings, Vec::<String>::new());
        let linked: Vec<_> = world
            .instances()
            .iter()
            .filter(|node| node.scene.is_some())
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(linked, ["Crate"]);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cache_distinguishes_files_with_identical_content() {
    let root = new_project("layout-cache-same-text");
    let world = root.join("scenes/main");
    std::fs::create_dir_all(&world).unwrap();
    std::fs::write(world.join("Alpha.json"), "{\"class\":\"Object\"}\n").unwrap();
    std::fs::write(world.join("Beta.json"), "{\"class\":\"Object\"}\n").unwrap();
    for _ in 0..2 {
        let (world, files, _) =
            read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
        crate::blobs::flush_background();
        let names: Vec<String> = world
            .instances()
            .iter()
            .filter(|node| node.class == ClassId::Object)
            .map(|node| node.name.clone())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"Alpha".to_owned()) && names.contains(&"Beta".to_owned()));
        assert_eq!(files.pending.len(), 2, "{:?}", files.pending);
    }
    let (mut world, files, _) =
        read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    write_scene(&root, &files, world.instances_mut(), false).unwrap();
    let alpha = std::fs::read_to_string(world_file(&root, "Alpha")).unwrap();
    std::fs::write(world_file(&root, "Beta"), alpha).unwrap();
    let (_, _, _) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    crate::blobs::flush_background();
    let (world, _, stats) = read_scene_world_with(&root, "main", &ReadOptions::default()).unwrap();
    assert_eq!(stats.parsed, 0);
    let mut names: Vec<String> = world
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::Object)
        .map(|node| node.name.clone())
        .collect();
    names.sort();
    assert_eq!(names, ["Alpha", "Beta"]);
    std::fs::remove_dir_all(root).unwrap();
}

fn world_file(root: &Path, stem: &str) -> PathBuf {
    root.join("scenes/main").join(format!("{stem}.json"))
}

#[test]
fn gui_keeps_order_of_objects() {
    let root = new_project("layout-gui-order");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let ui = scene_root(&world);
    let arena = world.instances_mut();
    let screen = arena.allocate(
        ClassId::ScreenGui,
        "Hud",
        InstanceComponent::GuiLayer(Default::default()),
    );
    arena.set_parent(screen, Some(ui)).unwrap();
    let list = arena.allocate(
        ClassId::Frame,
        "List",
        InstanceComponent::GuiObject(crate::gui::GuiObjectComponent::new(
            crate::gui::GuiObjectKind::Frame,
        )),
    );
    arena.set_parent(list, Some(screen)).unwrap();
    for name in ["Zeta", "Alpha", "Mid"] {
        let item = arena.allocate(
            ClassId::TextLabel,
            name,
            InstanceComponent::GuiObject(crate::gui::GuiObjectComponent::new(
                crate::gui::GuiObjectKind::TextLabel,
            )),
        );
        arena.set_parent(item, Some(list)).unwrap();
    }
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let (loaded, _) = read_back(&root);
    let list = loaded
        .instances()
        .iter()
        .find(|n| n.name == "List")
        .unwrap();
    let names: Vec<String> = list
        .children
        .iter()
        .map(|c| loaded.instances().get(*c).unwrap().name.clone())
        .collect();
    assert_eq!(
        names,
        ["Zeta", "Alpha", "Mid"],
        "a list lays out in this order"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlay_reads_over_files() {
    let root = new_project("layout-overlay");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let mut overlay = Overlay::new();
    overlay.insert(
        "Server/Main.server.astra".into(),
        Some(b"print('recovered')".to_vec()),
    );
    overlay.insert("Server/Extra/New.astra".into(), Some(b"return 7".to_vec()));
    overlay.insert("scenes/main/Baseplate.json".into(), None);
    let (world, _, _) = read_scene_world_with(
        &root,
        "main",
        &ReadOptions {
            overlay: Some(&overlay),
            ..ReadOptions::default()
        },
    )
    .unwrap();
    let source = |name: &str| {
        world
            .instances()
            .iter()
            .find(|n| n.name == name)
            .and_then(|n| match &n.component {
                InstanceComponent::Script(script) => Some(script.source.clone()),
                _ => None,
            })
    };
    assert_eq!(source("Main").as_deref(), Some("print('recovered')"));
    assert_eq!(source("New").as_deref(), Some("return 7"));
    assert!(
        world
            .instances()
            .iter()
            .any(|n| n.name == "Extra" && n.class == ClassId::Folder)
    );
    assert!(
        !world.instances().iter().any(|n| n.name == "Baseplate"),
        "removed by the overlay"
    );
    assert!(
        root.join("scenes/main/Baseplate.json").is_file(),
        "and still on disk"
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_snapshot_resolves_meshes_from_project() {
    let _project = project_dir_lock();
    let root = new_project("layout-local-snapshot");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let world_root = scene_root(&world);
    let id = world.spawn(crate::world_api::Object::block());
    world.set_instance_parent(id, Some(world_root));
    let mesh = asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, glam::Vec3::splat(3.0));
    let encoded = asterune_geometry::encode_mesh(&mesh);
    if let Some(part) = world
        .object_mut(id)
        .and_then(|object| object.geometry.as_mut())
    {
        part.source = crate::instance::object::GeometrySource::Mesh(Box::new(
            crate::instance::GeometryComponent::from_mesh(mesh),
        ));
    }
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    crate::blobs::set_project_dir(Some(root.clone()));
    let local = crate::serialize::save_astx_local(world.instances(), &[]).unwrap();
    let full = crate::serialize::save_astx(world.instances()).unwrap();
    assert!(crate::serialize::is_local_astx(&local));
    assert!(
        !local
            .windows(encoded.len().min(64))
            .any(|window| window == &encoded[..encoded.len().min(64)]),
        "no mesh bytes in a local snapshot"
    );
    assert!(
        local.len() < full.len() * 4,
        "{} vs {}",
        local.len(),
        full.len()
    );
    let back = crate::serialize::load_astx(&local).unwrap();
    let part = back
        .iter()
        .find(|n| n.class == crate::instance::ClassId::Object)
        .unwrap();
    let InstanceComponent::Object(part) = &part.component else {
        panic!()
    };
    assert!(
        part.geometry
            .as_ref()
            .unwrap()
            .source
            .mesh()
            .unwrap()
            .triangle_count()
            > 0
    );
    crate::blobs::set_project_dir(None);
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn static_part_stays_undeformed_beside_skinned_part() {
    let _project = project_dir_lock();
    let root = new_project("layout-local-deformation");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let world_root = scene_root(&world);
    let mut make = |name: &str, skinned: bool| {
        let id = world.spawn(crate::world_api::Object::block());
        world.set_instance_parent(id, Some(world_root));
        world.instances_mut().get_mut(id).unwrap().name = name.to_owned();
        let mesh =
            asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, glam::Vec3::splat(2.0));
        let mut geometry = crate::instance::GeometryComponent::from_mesh(mesh);
        if skinned {
            geometry.deformation_mut().morphs.push(
                crate::instance::geometry::deform::MorphTarget {
                    name: "Smile".into(),
                    deltas: vec![glam::Vec3::Y],
                    weight: 0.5,
                },
            );
        }
        if let Some(part) = world
            .object_mut(id)
            .and_then(|object| object.geometry.as_mut())
        {
            part.source = crate::instance::object::GeometrySource::Mesh(Box::new(geometry));
        }
    };
    make("Skinned", true);
    make("Plain", false);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    crate::blobs::set_project_dir(Some(root.clone()));
    let local = crate::serialize::save_astx_local(world.instances(), &[]).unwrap();
    let back = crate::serialize::load_astx(&local).expect("every blob it names exists");
    let deformed = |name: &str| {
        let node = back.iter().find(|n| n.name == name).unwrap();
        let InstanceComponent::Object(part) = &node.component else {
            panic!("{name} is an Object")
        };
        part.geometry
            .as_ref()
            .and_then(|geometry| geometry.source.mesh())
            .and_then(|geometry| geometry.deformation())
            .is_some_and(|deformation| !deformation.is_empty())
    };
    assert!(deformed("Skinned"));
    assert!(!deformed("Plain"));
    crate::blobs::set_project_dir(None);
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn play_builds_bundled_project_scene() {
    let root = new_project("layout-source-place");
    std::fs::create_dir_all(root.join("scenes/vault")).unwrap();
    std::fs::write(
        root.join("scenes/vault/scene.json"),
        "{ \"class\": \"Folder\" }\n",
    )
    .unwrap();
    std::fs::write(
        root.join("scenes/vault/Main.server.astra"),
        "print('vault')",
    )
    .unwrap();
    std::fs::write(
        root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "test-project", "name": "Test", "start": "main" }"#,
    )
    .unwrap();
    let manifest = crate::game::read_manifest(&root).unwrap();
    let scenes = manifest
        .scenes
        .iter()
        .map(|entry| crate::game::BundleScene::from_source(entry.clone(), root.clone()))
        .collect();
    let bytes = crate::game::save_bundle(&crate::game::GameBundle {
        manifest,
        scenes,
        additive: Vec::new(),
        settings: Default::default(),
        packages: Vec::new(),
        input: Vec::new(),
    });
    let bundle = crate::game::load_bundle(&bytes).unwrap();
    let vault = bundle.by_key("vault").unwrap();
    assert!(vault.astx.is_empty(), "nothing of it was packed");
    let arena = crate::serialize::load_astx(&vault.bytes().unwrap()).unwrap();
    assert!(arena.iter().any(|n| n.name == "Main"));
    std::fs::remove_dir_all(root).unwrap();
}

fn copy_tree(from: &Path, to: &Path) {
    for entry in asterune_fs::tree::Walk::new(from).flatten() {
        let rel = entry.path().strip_prefix(from).unwrap();
        let target = to.join(rel);
        if entry.kind() == asterune_fs::tree::Kind::File {
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

fn sculpt(root: &Path, at: glam::Vec3, material: crate::instance::terrain::TerrainMaterial) {
    let (mut world, files) = read_back(root);
    let terrain = world
        .instances()
        .iter()
        .find(|n| n.class == ClassId::Terrain)
        .unwrap()
        .id;
    if let Some(InstanceComponent::Terrain(component)) = world
        .instances_mut()
        .get_mut(terrain)
        .map(|n| &mut n.component)
    {
        let cube = crate::instance::terrain::shapes::Shape::Block {
            position: at + 2.0,
            rotation: glam::Quat::IDENTITY,
            size: glam::Vec3::splat(4.0),
        };
        crate::terrain::edit::fill(&mut component.field, &cube, Some(material));
    }
    let changed: HashSet<InstanceId> = [terrain].into_iter().collect();
    let plan = plan_save(
        root,
        &files,
        world.instances(),
        Changes::Some {
            changed: &changed,
            touched: &Default::default(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    apply_plan(root, plan, &mut |_| {}).unwrap();
}

fn tree_bytes(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    files_on_disk(root)
        .into_iter()
        .map(|rel| {
            let bytes = std::fs::read(root.join(&rel)).unwrap();
            (rel, bytes)
        })
        .collect()
}

#[test]
fn disjoint_terrain_sculpts_merge_cleanly() {
    use crate::instance::terrain::TerrainMaterial;
    let base = new_project("layout-terrain-merge-base");
    {
        let (mut world, files) = read_scene_world(&base, "main").unwrap();
        write_scene(&base, &files, world.instances_mut(), true).unwrap();
    }
    sculpt(&base, glam::Vec3::ZERO, TerrainMaterial::ROCK);
    let ours = asterune_testkit::scratch_path("layout-terrain-merge-ours");
    let theirs = asterune_testkit::scratch_path("layout-terrain-merge-theirs");
    copy_tree(&base, &ours);
    copy_tree(&base, &theirs);
    sculpt(
        &ours,
        glam::Vec3::new(2.0, 0.0, 2.0),
        TerrainMaterial::GRASS,
    );
    sculpt(
        &theirs,
        glam::Vec3::new(900.0, 0.0, 900.0),
        TerrainMaterial::SAND,
    );

    let (o, a, b) = (tree_bytes(&base), tree_bytes(&ours), tree_bytes(&theirs));
    let paths: std::collections::BTreeSet<&String> =
        o.keys().chain(a.keys()).chain(b.keys()).collect();
    let mut conflicts = Vec::new();
    for path in paths {
        let (was, mine, other) = (o.get(path), a.get(path), b.get(path));
        let merged = if mine == other || other == was {
            mine
        } else if mine == was {
            other
        } else {
            conflicts.push(path.clone());
            continue;
        };
        let target = base.join(path);
        match merged {
            Some(bytes) => {
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::write(&target, bytes).unwrap();
            }
            None => {
                let _ = std::fs::remove_file(&target);
            }
        }
    }
    assert!(
        conflicts.is_empty(),
        "the two sculpts touched the same files: {conflicts:?}"
    );
    let changed_ours: Vec<&String> = a
        .iter()
        .filter(|(path, bytes)| o.get(*path) != Some(*bytes))
        .map(|(path, _)| path)
        .collect();
    assert!(
        changed_ours.iter().all(|path| path.contains(".data/")),
        "a sculpt writes regions only: {changed_ours:?}"
    );

    let (world, _) = read_back(&base);
    let terrain = world
        .instances()
        .iter()
        .find(|n| n.class == ClassId::Terrain)
        .unwrap();
    let InstanceComponent::Terrain(component) = &terrain.component else {
        panic!()
    };
    let material = |x: f32, z: f32| {
        crate::terrain::query::sample(&component.field, glam::Vec3::new(x, 2.0, z)).material
    };
    assert_eq!(material(4.0, 4.0), TerrainMaterial::GRASS);
    assert_eq!(material(902.0, 902.0), TerrainMaterial::SAND);
    assert_eq!(material(1.0, 1.0), TerrainMaterial::ROCK);
    for root in [base, ours, theirs] {
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn project_load_defers_mesh_residency() {
    let _project = project_dir_lock();
    let root = new_project("layout-lazy-meshes");
    {
        let (mut world, files) = read_scene_world(&root, "main").unwrap();
        let world_root = scene_root(&world);
        for index in 0..3 {
            let id = world.spawn(crate::world_api::Object::block());
            world.set_instance_parent(id, Some(world_root));
            let mesh = asterune_geometry::part_mesh(
                asterune_geometry::Shape::Ball,
                glam::Vec3::splat(1.0 + index as f32),
            );
            if let Some(part) = world
                .object_mut(id)
                .and_then(|object| object.geometry.as_mut())
            {
                part.source = crate::instance::object::GeometrySource::Mesh(Box::new(
                    crate::instance::GeometryComponent::from_mesh(mesh),
                ));
            }
        }
        write_scene(&root, &files, world.instances_mut(), true).unwrap();
    }
    crate::blobs::set_project_dir(Some(root.clone()));
    let (world, files) = read_back(&root);
    let parts: Vec<&crate::instance::GeometryComponent> = world
        .instances()
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Object(part) => part
                .geometry
                .as_ref()
                .and_then(|geometry| geometry.source.mesh()),
            _ => None,
        })
        .collect();
    assert_eq!(parts.len(), 3);
    assert!(
        parts.iter().all(|geometry| !geometry.is_resident()),
        "nothing was decoded or baked to open the place"
    );
    assert!(parts[0].triangle_count() > 0, "used: made resident");
    assert!(parts[0].is_resident());
    assert!(!parts[1].is_resident(), "the others still are not");
    let mut world = world;
    let before = files_on_disk(&root);
    write_scene(&root, &files, world.instances_mut(), false).unwrap();
    assert_eq!(files_on_disk(&root), before);
    let full = crate::serialize::save_astx(world.instances()).unwrap();
    crate::blobs::set_project_dir(None);
    let back = crate::serialize::load_astx(&full).unwrap();
    let triangles: usize = back
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Object(part) => part
                .geometry
                .as_ref()
                .and_then(|geometry| geometry.source.mesh())
                .map(|geometry| geometry.triangle_count()),
            _ => None,
        })
        .sum();
    assert!(triangles > 0 && back.iter().filter(|n| n.class == ClassId::Object).count() == 3);
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn local_client_resolves_meshes_by_hash() {
    let _project = project_dir_lock();
    let root = new_project("layout-client-place-local");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let shared = service(&world, ClassId::Shared);
    let id = world.spawn(crate::world_api::Object::block());
    world.set_instance_parent(id, Some(shared));
    let mesh = asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, glam::Vec3::splat(2.0));
    if let Some(part) = world
        .object_mut(id)
        .and_then(|object| object.geometry.as_mut())
    {
        part.source = crate::instance::object::GeometrySource::Mesh(Box::new(
            crate::instance::GeometryComponent::from_mesh(mesh),
        ));
    }
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let full = crate::serialize::save_astx(world.instances()).unwrap();
    crate::blobs::set_project_dir(Some(root.clone()));
    let client = crate::game::client_place(&full).unwrap();
    let ids = client.ids().to_vec();
    let (local, named) = client.local().unwrap();
    assert!(
        !client.made_inline(),
        "a client by hash never makes the server write the meshes inline"
    );
    assert!(crate::serialize::is_local_astx(&local));
    assert_eq!(named.len(), 1);
    let encoded = asterune_geometry::encode_mesh(&asterune_geometry::part_mesh(
        asterune_geometry::Shape::Ball,
        glam::Vec3::splat(2.0),
    ));
    let probe = &encoded[..encoded.len().min(64)];
    assert!(
        !local.windows(probe.len()).any(|window| window == probe),
        "no mesh bytes go to it"
    );
    let refs = crate::serialize::blob_refs(&local);
    assert_eq!(refs.len(), 1, "the place names its one mesh");
    let wanted: HashSet<_> = refs.iter().copied().collect();
    let served = crate::serialize::blobs_in(world.instances(), &wanted);
    assert_eq!(served.len(), 1, "and the server's world holds its bytes");
    let back = crate::serialize::load_astx(&local).unwrap();
    assert_eq!(
        crate::serialize::instance_ids(&back).len(),
        ids.len(),
        "the same instances, numbered alike"
    );
    let geometry = back
        .iter()
        .filter(|node| node.class == ClassId::Object)
        .find_map(|node| match &node.component {
            InstanceComponent::Object(part) => part
                .geometry
                .as_ref()
                .and_then(|geometry| geometry.source.mesh()),
            _ => None,
        });
    assert!(geometry.unwrap().triangle_count() > 0);
    crate::blobs::set_project_dir(None);
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terrain_file_move_preserves_regions() {
    use crate::instance::terrain::TerrainMaterial;
    let root = new_project("layout-terrain-reparent");
    {
        let (mut world, files) = read_scene_world(&root, "main").unwrap();
        let world_root = scene_root(&world);
        let arena = world.instances_mut();
        for name in ["First", "Second"] {
            let model = arena.allocate(
                ClassId::Object,
                name,
                InstanceComponent::Object(Default::default()),
            );
            arena.set_parent(model, Some(world_root)).unwrap();
        }
        let terrain = arena
            .iter()
            .find(|n| n.class == ClassId::Terrain)
            .unwrap()
            .id;
        let first = arena.iter().find(|n| n.name == "First").unwrap().id;
        arena.set_parent(terrain, Some(first)).unwrap();
        write_scene(&root, &files, world.instances_mut(), true).unwrap();
    }
    sculpt(&root, glam::Vec3::ZERO, TerrainMaterial::ROCK);
    sculpt(&root, glam::Vec3::X * 300.0, TerrainMaterial::SAND);
    let (before, _) = read_back(&root);
    let field_of = |world: &World| {
        let node = world
            .instances()
            .iter()
            .find(|n| n.class == ClassId::Terrain)
            .unwrap();
        match &node.component {
            InstanceComponent::Terrain(terrain) => terrain.field.clone(),
            _ => unreachable!(),
        }
    };
    let field = field_of(&before);
    assert!(
        files_on_disk(&root)
            .iter()
            .any(|f| f.contains("First.data/")),
        "{:?}",
        files_on_disk(&root)
    );

    let (mut world, files) = read_back(&root);
    let arena = world.instances_mut();
    let terrain = arena
        .iter()
        .find(|n| n.class == ClassId::Terrain)
        .unwrap()
        .id;
    let first = arena.iter().find(|n| n.name == "First").unwrap().id;
    let second = arena.iter().find(|n| n.name == "Second").unwrap().id;
    arena.set_parent(terrain, Some(second)).unwrap();
    let changed: HashSet<InstanceId> = [terrain, first, second].into_iter().collect();
    let plan = plan_save(
        &root,
        &files,
        world.instances(),
        Changes::Some {
            changed: &changed,
            touched: &Default::default(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    apply_plan(&root, plan, &mut |_| {}).unwrap();
    let on_disk = files_on_disk(&root);
    assert!(
        !on_disk.iter().any(|f| f.contains("First.data/")),
        "nothing is left under the old file: {on_disk:?}"
    );
    let (after, files) = read_back(&root);
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    assert!(field_of(&after) == field, "every region came along");
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn place_loader_ignores_adjacent_merge_report() {
    let root = new_project("layout-conflict-report");
    let world = root.join("scenes/main");
    std::fs::create_dir_all(&world).unwrap();
    std::fs::write(
        world.join("Part.json"),
        "{\"class\":\"Object\",\"id\":\"aaaaaaaaaaaaa\"}\n",
    )
    .unwrap();
    std::fs::write(
        world.join("Part.json.conflicts.json"),
        merge::conflicts_json(&[merge::Conflict {
            instance: "aaaaaaaaaaaaa".into(),
            field: "properties.Size".into(),
            base: None,
            ours: Some("[1, 1, 1]".into()),
            theirs: Some("[2, 2, 2]".into()),
        }]),
    )
    .unwrap();
    let (world, files) = read_scene_world(&root, "main").unwrap();
    assert!(world.instances().iter().any(|n| n.name == "Part"));
    assert!(
        files.warnings.iter().any(|w| w.contains("conflicts")),
        "said, so `check` lists it: {:?}",
        files.warnings
    );
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn place_read_failure_prevents_pruning() {
    let _project = project_dir_lock();
    let root = new_project("layout-prune-partial");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let world_root = scene_root(&world);
    let id = world.spawn(crate::world_api::Object::block());
    world.set_instance_parent(id, Some(world_root));
    let mesh = asterune_geometry::part_mesh(asterune_geometry::Shape::Ball, glam::Vec3::splat(2.0));
    if let Some(part) = world
        .object_mut(id)
        .and_then(|object| object.geometry.as_mut())
    {
        part.source = crate::instance::object::GeometrySource::Mesh(Box::new(
            crate::instance::GeometryComponent::from_mesh(mesh),
        ));
    }
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    crate::blobs::flush_background();
    let blobs = || {
        asterune_fs::tree::Walk::new(root.join("blobs"))
            .flatten()
            .filter(|entry| entry.kind() == asterune_fs::tree::Kind::File)
            .count()
    };
    assert_eq!(blobs(), 1);
    let first = check::check_project(&root, false, &[]).unwrap();
    assert!(first.is_clean(), "{:?}", first.problems);
    std::fs::write(root.join("scenes/main/Broken.json"), "{ nope").unwrap();
    let report = check::check_project(&root, true, &[]).unwrap();
    assert!(!report.is_clean());
    assert!(report.unreferenced.is_empty(), "{:?}", report.unreferenced);
    assert_eq!(blobs(), 1, "the mesh a valid file uses is still there");
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn prune_preserves_blobs_referenced_by_other_files() {
    use crate::blobs::{BlobHash, BlobKind, BlobStore};
    let root = new_project("layout-prune-named");
    let store = BlobStore::of_project(&root);
    let [saved, unsaved, lost] =
        [b"saved", b"nosav", b"lost!"].map(|bytes| store.write(BlobKind::Mesh, bytes).unwrap());
    crate::blobs::flush_background();
    let history = root.join(".asterune/history/2026-01-01/scenes/main");
    std::fs::create_dir_all(&history).unwrap();
    std::fs::write(
        history.join("Rock.json"),
        format!("{{\"Mesh\":\"{saved}\"}}"),
    )
    .unwrap();
    let recovery = asterune_testkit::scratch_path("layout-prune-recovery");
    std::fs::create_dir_all(&recovery).unwrap();
    let overlay = Overlay::from([(
        "scenes/main/Tree.json".to_owned(),
        Some(format!("{{\"Mesh\":\"{unsaved}\"}}").into_bytes()),
    )]);
    std::fs::write(recovery.join("main.files"), encode_overlay(&overlay)).unwrap();
    let others = [
        root.join(".asterune/history"),
        recovery.clone(),
        root.join("nowhere"),
    ];
    let report = check::check_project(&root, true, &others).unwrap();
    assert_eq!(report.unreferenced, [store.path(BlobKind::Mesh, lost)]);
    let there = |hash: BlobHash| store.path(BlobKind::Mesh, hash).exists();
    assert_eq!([saved, unsaved, lost].map(there), [true, true, false]);
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(recovery).unwrap();
}

#[test]
fn prune_removes_unreferenced_import_images() {
    let root = new_project("layout-old-imports");
    let images = root.join("assets/Images/imported");
    std::fs::create_dir_all(&images).unwrap();
    let name = |digit: char| format!("{}.png", digit.to_string().repeat(56));
    let named = |digit| format!("{{\"Map\":\"asset://Images/imported/{}\"}}", name(digit));
    for digit in ['a', 'b', 'c', 'd', 'e'] {
        std::fs::write(images.join(name(digit)), [digit as u8]).unwrap();
    }
    std::fs::write(images.join("Poster.png"), b"mine").unwrap();
    std::fs::write(root.join("scenes/main/Rifle.json"), named('a')).unwrap();
    let history = root.join(".asterune/history");
    std::fs::create_dir_all(&history).unwrap();
    std::fs::write(history.join("Rifle.json"), named('b')).unwrap();
    let recovery = asterune_testkit::scratch_path("layout-old-imports-recovery");
    std::fs::create_dir_all(&recovery).unwrap();
    std::fs::write(recovery.join("main.files"), named('c')).unwrap();
    crate::blobs::BlobStore::of_project(&root)
        .write(crate::blobs::BlobKind::Mesh, named('d').as_bytes())
        .unwrap();
    crate::blobs::flush_background();

    let unused = check::unused_imported_pictures(&root, &[history, recovery.clone()]);
    let paths: Vec<_> = unused.iter().map(|asset| asset.path.as_str()).collect();
    assert_eq!(paths, [format!("assets/Images/imported/{}", name('e'))]);
    assert_eq!(check::delete_imported(&root, &unused).unwrap(), 1);
    let mut left: Vec<_> = std::fs::read_dir(&images)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "Poster.png".to_owned(),
            name('a'),
            name('b'),
            name('c'),
            name('d')
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(recovery).unwrap();
}

#[test]
fn file_duplication_remaps_internal_references() {
    let root = new_project("layout-dup-refs");
    let world = root.join("scenes/main");
    std::fs::create_dir_all(&world).unwrap();
    let model = "{\n\t\"class\": \"Object\",\n\t\"id\": \"aaaaaaaaaaaaa\",\n\t\"components\": {\n\t\t\"@Animator\": { \"SkeletonRoot\": \"bbbbbbbbbbbbb\" }\n\t},\n\t\"children\": [\n\t\t{\n\t\t\t\"class\": \"Object\",\n\t\t\t\"id\": \"bbbbbbbbbbbbb\",\n\t\t\t\"name\": \"Base\"\n\t\t}\n\t]\n}\n";
    std::fs::write(world.join("A.json"), model).unwrap();
    std::fs::write(world.join("B.json"), model).unwrap();
    let (world, files) = read_scene_world(&root, "main").unwrap();
    assert!(!files.warnings.is_empty(), "the copy was told about");
    let arena = world.instances();
    for name in ["A", "B"] {
        let model = arena.iter().find(|n| n.name == name).unwrap();
        let InstanceComponent::Object(component) = &model.component else {
            panic!("an Object")
        };
        let base = arena.children(model.id)[0];
        assert_eq!(
            component.animator().and_then(|rig| rig.skeleton_root),
            Some(base),
            "{name}'s own part"
        );
    }
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn referenced_script_preserves_sidecar_id() {
    let root = new_project("layout-script-ref-sidecar");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let server = service(&world, ClassId::Server);
    let world_root = scene_root(&world);
    let arena = world.instances_mut();
    let main = script(
        arena,
        ClassId::Script,
        "Main",
        server,
        "print(1)\n",
        crate::side::RUNS_ON_SERVER,
    );
    let other = script(
        arena,
        ClassId::Script,
        "Other",
        server,
        "print(2)\n",
        crate::side::RUNS_ON_SERVER,
    );
    let pointer = arena.allocate(
        ClassId::Weld,
        "Pointer",
        InstanceComponent::PartLink(crate::instance::PartLinkComponent {
            kind: crate::instance::PartLinkKind::Weld,
            object0: Some(main),
            object1: None,
            enabled: true,
            captured: None,
        }),
    );
    arena.set_parent(pointer, Some(world_root)).unwrap();
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let server_dir = root.join("Server");
    assert!(
        server_dir.join("Main.server.meta.json").is_file(),
        "{:?}",
        files_on_disk(&root)
    );
    assert!(
        !server_dir.join("Other.server.meta.json").exists(),
        "only where needed"
    );
    let _ = other;
    std::fs::rename(
        server_dir.join("Main.server.astra"),
        server_dir.join("Moved.server.astra"),
    )
    .unwrap();
    std::fs::rename(
        server_dir.join("Main.server.meta.json"),
        server_dir.join("Moved.server.meta.json"),
    )
    .unwrap();
    let (back, files) = read_back(&root);
    assert!(files.warnings.is_empty(), "{:?}", files.warnings);
    let arena = back.instances();
    let moved = arena.iter().find(|n| n.name == "Moved").unwrap().id;
    let pointer = arena.iter().find(|n| n.name == "Pointer").unwrap();
    assert!(matches!(
        pointer.component,
        InstanceComponent::PartLink(link) if link.object0 == Some(moved)
    ));
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn check_lists_shared_file_without_ids_once() {
    let root = new_project("layout-check-shared-ids");
    std::fs::create_dir_all(root.join("scenes/vault")).unwrap();
    std::fs::copy(
        root.join("scenes/main/scene.json"),
        root.join("scenes/vault/scene.json"),
    )
    .unwrap();
    std::fs::create_dir_all(root.join("Shared")).unwrap();
    std::fs::write(root.join("Shared/Rock.json"), "{\"class\":\"Object\"}\n").unwrap();
    let report = check::check_project(&root, false, &[]).unwrap();
    assert_eq!(report.places, 2);
    assert_eq!(report.missing_ids, ["Shared/Rock.json"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn check_warns_of_missing_material_variants() {
    let root = new_project("layout-check-variants");
    let scene = root.join("scenes/main");
    std::fs::create_dir_all(&scene).unwrap();
    let worn = |id: &str, variant: &str| {
        format!(
            "{{\"class\":\"Object\",\"id\":\"{id}\",\"components\":{{\"@Renderable\":{{\"Material\":\"Fabric\",\"MaterialVariant\":\"{variant}\"}}}}}}\n"
        )
    };
    std::fs::write(
        scene.join("Trousers.json"),
        worn("aaaaaaaaaaaaa", "Denim twill"),
    )
    .unwrap();
    std::fs::write(scene.join("Boots.json"), worn("bbbbbbbbbbbbb", "Suede")).unwrap();
    let surface =
        serde_json::to_string(&crate::instance::SurfaceAppearanceComponent::default()).unwrap();
    let own = worn("ddddddddddddd", "Bark").replace(
        "\"@Renderable\":{",
        &format!("\"@Renderable\":{{\"Surface\":{surface},"),
    );
    std::fs::write(scene.join("Trunk.json"), own).unwrap();
    let materials = root.join("Materials");
    std::fs::create_dir_all(&materials).unwrap();
    std::fs::write(
        materials.join("Suede.json"),
        "{\"class\":\"MaterialVariant\",\"id\":\"ccccccccccccc\"}\n",
    )
    .unwrap();
    let report = check::check_project(&root, false, &[]).unwrap();
    assert!(report.is_clean(), "{:?}", report.problems);
    let [bark, warning] = report.warnings.as_slice() else {
        panic!("two variants are missing: {:?}", report.warnings);
    };
    assert!(
        bark.message.contains("Bark") && !bark.message.contains("Fabric"),
        "it wears its own Surface: {}",
        bark.message
    );
    assert_eq!(warning.place.as_deref(), Some("main"));
    for said in ["Trousers", "Denim twill", "Fabric"] {
        assert!(warning.message.contains(said), "{}", warning.message);
    }
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn check_reports_unsupported_fields_and_fmt_preserves_data() {
    let root = new_project("layout-check-unkept");
    let world = root.join("scenes/main");
    std::fs::create_dir_all(&world).unwrap();
    std::fs::write(
        world.join("Wrong.json"),
        "{\"class\":\"Object\",\"id\":\"aaaaaaaaaaaaa\",\"components\":{\"@Renderable\":{\"CastShadow\":\"true\"}}}\n",
    )
    .unwrap();
    let error = read_back_err(&root);
    assert!(error.contains("CastShadow"), "{error}");
    std::fs::remove_file(world.join("Wrong.json")).unwrap();
    let folder =
        "{\"class\":\"Folder\",\"id\":\"bbbbbbbbbbbbb\",\"properties\":{\"CanCollide\":false}}\n";
    std::fs::write(world.join("Loose.json"), folder).unwrap();
    let report = check::check_project(&root, false, &[]).unwrap();
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.message.contains("CanCollide")),
        "{:?}",
        report.problems
    );
    assert!(check::format_project(&root, false).is_err());
    assert_eq!(
        std::fs::read_to_string(world.join("Loose.json")).unwrap(),
        folder
    );
    std::fs::remove_file(world.join("Loose.json")).unwrap();
    std::fs::write(
        world.join("Tinted.json"),
        "{\n\"class\":\"Object\",\n\"components\":{\"@Renderable\":{\"Color\":\"#aéabc\"}}}\n",
    )
    .unwrap();
    let error = read_back_err(&root);
    assert!(error.contains("line 3") || error.contains(":3"), "{error}");
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn incremental_read_isolates_changed_script_or_region() {
    use crate::instance::terrain::TerrainMaterial;
    let root = new_project("layout-partial-kinds");
    {
        let (mut world, files) = read_scene_world(&root, "main").unwrap();
        let server = service(&world, ClassId::Server);
        script(
            world.instances_mut(),
            ClassId::Script,
            "Main",
            server,
            "print(1)\n",
            crate::side::RUNS_ON_SERVER,
        );
        write_scene(&root, &files, world.instances_mut(), true).unwrap();
    }
    sculpt(&root, glam::Vec3::ZERO, TerrainMaterial::ROCK);
    let (_, files) = read_back(&root);
    std::fs::write(root.join("Server/Main.server.astra"), "print(2)\n").unwrap();
    let script_rel = "Server/Main.server.astra".to_owned();
    let read = read_changed_scenes(&root, &files, std::slice::from_ref(&script_rel))
        .unwrap()
        .expect("a script is read alone");
    let main = read.arena.iter().find(|n| n.name == "Main").unwrap();
    assert!(matches!(&main.component, InstanceComponent::Script(s) if s.source == "print(2)\n"));
    assert_eq!(
        Some(main.unique_id.unwrap()),
        files
            .stored
            .iter()
            .find(|(_, stored)| stored.path == script_rel)
            .map(|(uid, _)| *uid),
        "the same id it had"
    );

    sculpt(&root, glam::Vec3::ZERO, TerrainMaterial::SAND);
    let region = files_on_disk(&root)
        .into_iter()
        .find(|f| f.contains(".data/") && f.ends_with(".region"))
        .unwrap();
    let read = read_changed_scenes(&root, &files, &[region])
        .unwrap()
        .expect("a region is read with its scene");
    assert!(read.arena.iter().any(|n| n.class == ClassId::Terrain));
    assert_eq!(read.files.terrain.len(), files.terrain.len());
    crate::blobs::flush_background();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_instance_reads_consistently_across_files() {
    let root = new_project("layout-many-files");
    let (mut world, files) = read_scene_world(&root, "main").unwrap();
    let world_root = scene_root(&world);
    let anchor = part(&mut world, "Anchor", world_root, 0.0);
    for index in 0..24 {
        let model = part(
            &mut world,
            &format!("Model{index}"),
            world_root,
            index as f32 + 1.0,
        );
        let arena = world.instances_mut();
        let weld = arena.allocate(
            ClassId::Weld,
            format!("Weld{index}"),
            InstanceComponent::PartLink(crate::instance::PartLinkComponent {
                kind: crate::instance::PartLinkKind::Weld,
                object0: Some(anchor),
                object1: Some(model),
                enabled: true,
                captured: None,
            }),
        );
        arena.set_parent(weld, Some(model)).unwrap();
    }
    write_scene(&root, &files, world.instances_mut(), true).unwrap();

    let (loaded, _) = read_back(&root);
    crate::serialize::json::tests::assert_same_subtree(
        world.instances(),
        world.data_model.root,
        loaded.instances(),
        loaded.data_model.root,
    );
    let arena = loaded.instances();
    let anchor = arena.iter().find(|node| node.name == "Anchor").unwrap().id;
    for index in 0..24 {
        let weld = arena
            .iter()
            .find(|node| node.name == format!("Weld{index}"))
            .unwrap();
        let InstanceComponent::PartLink(link) = &weld.component else {
            panic!("a weld")
        };
        assert_eq!(link.object0, Some(anchor), "Weld{index}");
        assert_eq!(link.object1, weld.parent, "Weld{index}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_write_reports_completed_files() {
    let root = new_project("layout-failed-write");
    std::fs::create_dir_all(root.join("scenes/main/b.json")).unwrap();
    let plan = SavePlan {
        writes: ["a", "b", "c"]
            .iter()
            .map(|stem| (format!("scenes/main/{stem}.json"), b"{}\n".to_vec()))
            .collect(),
        ..SavePlan::default()
    };
    let mut written = Vec::new();
    let result = apply_plan(&root, plan, &mut |event| {
        if let FileEvent::Written(path) = event {
            written.push(path.to_owned());
        }
    });
    assert!(result.is_err(), "a directory stands where b.json goes");
    written.sort();
    assert_eq!(written, ["scenes/main/a.json", "scenes/main/c.json"]);
    assert!(root.join("scenes/main/c.json").is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_dependencies_read_escaped_source_key() {
    let root = new_project("layout-scene-uses-escaped");
    let scenes = root.join("scenes");
    std::fs::write(scenes.join("vault.json"), "{ \"class\": \"Object\" }\n").unwrap();
    std::fs::write(
        scenes.join("main/A.json"),
        "{ \"class\": \"Object\", \"scene\": { \"sour\\u0063e\": \"vault\" } }\n",
    )
    .unwrap();
    assert_eq!(
        super::scene_dependencies(&root).unwrap()["main"]
            .iter()
            .collect::<Vec<_>>(),
        ["vault"]
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_dependencies_follow_file_changes_between_reads() {
    let root = new_project("layout-scene-uses");
    let scenes = root.join("scenes");
    std::fs::write(scenes.join("lamp.json"), "{ \"class\": \"Object\" }\n").unwrap();
    std::fs::write(scenes.join("crate.json"), "{ \"class\": \"Object\" }\n").unwrap();
    let link = |source: &str| {
        format!("{{ \"class\": \"Object\", \"scene\": {{ \"source\": \"{source}\" }} }}\n")
    };
    std::fs::write(scenes.join("main/A.json"), link("lamp")).unwrap();
    let mut known = super::SceneDependencies::default();
    let uses = |known: &mut super::SceneDependencies| {
        known.read(&root).unwrap()["main"]
            .iter()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(uses(&mut known), ["lamp"]);

    std::fs::write(scenes.join("main/B.json"), link("crate")).unwrap();
    assert_eq!(uses(&mut known), ["crate", "lamp"]);

    std::fs::write(scenes.join("main/A.json"), link("crate") + "\n\n").unwrap();
    assert_eq!(uses(&mut known), ["crate"]);

    std::fs::remove_file(scenes.join("main/B.json")).unwrap();
    std::fs::remove_file(scenes.join("main/A.json")).unwrap();
    assert!(uses(&mut known).is_empty());
    assert_eq!(
        known.read(&root).unwrap(),
        super::scene_dependencies(&root).unwrap()
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_scene_preserves_file_layout() {
    let root = new_project("layout-flat-directory");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let before = tree_bytes(&root);

    let (mut flat, files) = read_back(&root);
    let world_root = flat.world_root_id();
    let arena = flat.instances();
    assert!(arena.find_first_child(world_root, "main", false).is_none());
    assert!(
        arena
            .find_first_child(world_root, "Baseplate", false)
            .is_some()
    );
    assert!(arena.find_first_child(world_root, "Town", false).is_some());
    assert_eq!(arena.unique_id(world_root), files.root_uid);

    let plan = plan_save(
        &root,
        &files,
        flat.instances(),
        Changes::Some {
            changed: &HashSet::new(),
            touched: &HashSet::new(),
        },
        &SaveOptions::default(),
    )
    .unwrap();
    assert!(plan.is_empty(), "{plan:#?}");
    let files = write_scene(&root, &files, flat.instances_mut(), false).unwrap();
    assert_eq!(tree_bytes(&root), before);

    part(&mut flat, "Added", world_root, 5.0);
    flat.instances_mut()
        .set_attribute(world_root, "Level", crate::reflection::Variant::Int(3))
        .unwrap();
    write_scene(&root, &files, flat.instances_mut(), false).unwrap();
    assert!(root.join("scenes/main/Added.json").is_file());
    let scene = std::fs::read_to_string(root.join("scenes/main/scene.json")).unwrap();
    assert!(
        scene.contains("\"Folder\"") && scene.contains("Level"),
        "{scene}"
    );

    let (again, _) = read_back(&root);
    let world_root = again.world_root_id();
    assert!(
        again
            .instances()
            .find_first_child(world_root, "Added", false)
            .is_some()
    );
    assert_eq!(
        again.instances().attributes(world_root).get("Level"),
        Some(&crate::reflection::Variant::Int(3))
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_file_scene_writes_world_content_as_root_children() {
    let root = new_project("layout-flat-file");
    std::fs::write(
        root.join("scenes/level.json"),
        r#"{ "class": "Folder", "children": [ { "class": "Folder", "name": "Floor" } ] }"#,
    )
    .unwrap();
    let (mut world, files) = read_scene_world(&root, "level").unwrap();
    let world_root = world.world_root_id();
    let floor = world
        .instances()
        .find_first_child(world_root, "Floor", false)
        .expect("the root's child is World's");
    let arena = world.instances_mut();
    let lamp = arena.allocate(ClassId::Folder, "Lamp", InstanceComponent::None);
    arena.set_parent(lamp, Some(world_root)).unwrap();
    arena.destroy(floor).unwrap();
    write_scene(&root, &files, world.instances_mut(), false).unwrap();

    let text = std::fs::read_to_string(root.join("scenes/level.json")).unwrap();
    assert!(
        !text.contains("\"World\"") && !text.contains("Camera"),
        "{text}"
    );
    let template = read_scene_template(&root, "level", &ReadOptions::default()).unwrap();
    let names: Vec<String> = template
        .arena
        .children(template.root)
        .into_iter()
        .filter_map(|id| template.arena.get(id).map(|node| node.name.clone()))
        .collect();
    assert_eq!(names, ["Lamp"]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn rooted_scene_restores_root() {
    let root = new_project("layout-flat-reroot");
    let (mut world, files) = sample(&root);
    write_scene(&root, &files, world.instances_mut(), true).unwrap();
    let (flat, files) = read_back(&root);
    let world_root = flat.world_root_id();

    let mut packed = flat.instances().share();
    rooted(&mut packed, &files.project_id, &files.key);
    let main = crate::game::scene_root_in(&packed, "main").expect("a root named by the key");
    assert_eq!(packed.unique_id(main), files.root_uid);
    assert_eq!(
        packed.unique_id(world_root),
        Some(world_uid(&files.project_id))
    );
    assert!(packed.find_first_child(main, "Baseplate", false).is_some());
    assert!(
        packed
            .find_first_child(world_root, "Baseplate", false)
            .is_none()
    );
    assert!(
        packed
            .find_first_child(world_root, "Camera", false)
            .is_some()
    );
    assert!(
        flat.instances()
            .find_first_child(world_root, "Baseplate", false)
            .is_some(),
        "the world read is left as it was"
    );

    let mut twice = packed.share();
    rooted(&mut twice, &files.project_id, &files.key);
    assert_eq!(
        twice.children(world_root),
        packed.children(world_root),
        "a rooted world stays"
    );
    std::fs::remove_dir_all(root).unwrap();
}
