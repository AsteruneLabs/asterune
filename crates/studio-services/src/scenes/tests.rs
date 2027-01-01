use std::fs;

use asterune_game_core::instance::{ClassId, InstanceId};
use asterune_game_core::serialize;

use super::*;

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("studio-{name}"))
}

fn game_project(name: &str) -> PathBuf {
    let root = scratch(name);
    fs::write(
            root.join("asterune.json"),
            "{\n\t\"format\": 1,\n\t\"projectId\": \"scratch-4200\",\n\t\"name\": \"Scratch Game\",\n\t\"description\": \"Two rooms.\",\n\t\"start\": \"lobby\"\n}\n",
        )
        .unwrap();
    crate::project::application::write(
        &root,
        &crate::project::application::AppManifest::new(
            crate::project::application::new_project_runtime(),
        ),
    )
    .unwrap();
    for (key, tags) in [("lobby", "[\"lobby\"]"), ("vault", "[\"map\"]")] {
        let source = root.join("scenes").join(key);
        fs::create_dir_all(&source).unwrap();
        fs::write(
            source.join(format!("{}.server.astra", capitalise(key))),
            format!("print('{key}')"),
        )
        .unwrap();
        fs::write(
            root.join("scenes").join(key).join("scene.json"),
            format!("{{\n\t\"class\": \"Folder\",\n\t\"about\": {{ \"tags\": {tags} }}\n}}\n"),
        )
        .unwrap();
    }
    root
}

fn capitalise(word: &str) -> String {
    let mut characters = word.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + characters.as_str(),
        None => String::new(),
    }
}

fn has_script(project: &StudioProject, name: &str) -> bool {
    project
        .document()
        .arena()
        .iter()
        .any(|node| node.name == name && node.class == ClassId::Script)
}

fn world_root(project: &StudioProject) -> InstanceId {
    project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::World)
        .unwrap()
        .id
}

#[test]
fn scene_switch_preserves_unsaved_work() {
    let root = game_project("switch");
    let mut current = StudioProject::open(&root).expect("a game opens on its start place");
    assert_eq!(current.scene_key(), Some("lobby"));
    assert!(has_script(&current, "Lobby"));
    let mut parked = OpenScenes::default();

    let ws = world_root(&current);
    let model = current
        .document_mut()
        .insert_instance(ClassId::Object, Some(ws))
        .unwrap();
    current.document_mut().rename(model, "Counter").unwrap();
    assert!(current.is_dirty());

    assert!(
        parked
            .switch_blocking(&mut current, "vault")
            .expect("the map opens")
    );
    assert_eq!(current.scene_key(), Some("vault"));
    assert!(has_script(&current, "Vault"), "the document is the map's");
    assert!(!has_script(&current, "Lobby"));
    assert!(!current.is_dirty(), "the map is clean");
    assert!(
        parked.is_dirty("lobby"),
        "and the lobby's work is parked, unsaved"
    );

    assert_eq!(parked.switch(&mut current, "vault").unwrap(), Switch::Same);

    assert_eq!(
        parked.switch(&mut current, "lobby").unwrap(),
        Switch::Swapped
    );
    assert!(current.is_dirty());
    assert!(
        current
            .document()
            .arena()
            .iter()
            .any(|node| node.name == "Counter"),
        "the unsaved model survived the round trip"
    );
    assert!(parked.holds("vault"));

    let refused = parked
        .switch(&mut current, "armoury")
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Scene \"armoury\" not found"), "{refused}");
    assert!(refused.contains("lobby, vault"), "{refused}");
    assert_eq!(current.scene_key(), Some("lobby"));

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn save_writes_all_dirty_scenes() {
    let root = game_project("save-all");
    let mut current = StudioProject::open(&root).unwrap();
    let mut parked = OpenScenes::default();

    let ws = world_root(&current);
    let lobby_map = current
        .document_mut()
        .insert_instance(ClassId::Object, Some(ws))
        .unwrap();
    current.document_mut().rename(lobby_map, "Map").unwrap();
    parked.switch_blocking(&mut current, "vault").unwrap();
    let ws = world_root(&current);
    let vault_map = current
        .document_mut()
        .insert_instance(ClassId::Object, Some(ws))
        .unwrap();
    current.document_mut().rename(vault_map, "Map").unwrap();

    current.save().unwrap();
    let written = parked.save_dirty().unwrap();
    assert!(
        written.contains(&root.join("scenes/lobby/Map.json")),
        "the parked lobby's map went to the lobby's own files: {written:?}"
    );
    assert!(root.join("scenes/vault/Map.json").is_file());
    assert!(!parked.is_dirty("lobby"));
    assert!(
        parked.save_dirty().unwrap().is_empty(),
        "nothing left to write"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn new_scene_creates_directory() {
    let root = game_project("new-place");
    let mut current = StudioProject::open(&root).unwrap();
    let mut parked = OpenScenes::default();

    let directory = create_game_scene(
        &root,
        &SceneSpec {
            key: "cold-storage".into(),
            name: "Cold Storage".into(),
            summary: "Where the meat hangs.".into(),
            tags: vec!["map".into(), "".into()],
        },
    )
    .unwrap();
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("scene.json")).unwrap()).unwrap();
    assert!(
        directory.join("Environment.json").is_file(),
        "the new scene has its Environment"
    );
    let descriptor = &record["about"];
    assert_eq!(descriptor["title"], "Cold Storage");
    assert_eq!(descriptor["summary"], "Where the meat hangs.");
    assert_eq!(
        descriptor["tags"],
        serde_json::json!(["map"]),
        "blank tags are dropped"
    );

    assert!(
        create_game_scene(
            &root,
            &SceneSpec {
                key: "cold-storage".into(),
                ..Default::default()
            }
        )
        .is_err()
    );
    let bad = create_game_scene(
        &root,
        &SceneSpec {
            key: "Cold Storage".into(),
            ..Default::default()
        },
    )
    .unwrap_err()
    .to_string();
    assert!(
        bad.contains("lowercase letters (a–z), digits, and hyphens"),
        "{bad}"
    );

    parked
        .switch_blocking(&mut current, "cold-storage")
        .unwrap();
    assert_eq!(current.scene_key(), Some("cold-storage"));
    assert_eq!(
        current.scene().map(|place| place.title.as_str()),
        Some("Cold Storage")
    );
    assert_eq!(current.manifest().name, "Scratch Game — Cold Storage");
    assert!(current.scene().is_some_and(|place| place.has_tag("map")));
    let arena = current.document().arena();
    let lighting = arena
        .iter()
        .find(|node| node.class == ClassId::Environment)
        .expect("Lighting")
        .id;
    let in_lighting: Vec<ClassId> = arena
        .iter()
        .filter(|node| node.parent == Some(lighting))
        .map(|node| node.class)
        .collect();
    let kinds = arena.builtin_kinds(lighting);
    assert!(
        kinds.contains(&asterune_game_core::instance::object::ComponentKind::Atmosphere)
            && kinds.contains(&asterune_game_core::instance::object::ComponentKind::Clouds),
        "{kinds:?} ({in_lighting:?} under it)"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn set_start_scene_edits_one_field() {
    let root = game_project("start");
    set_start_scene(&root, "vault").unwrap();
    let text = fs::read_to_string(root.join("asterune.json")).unwrap();
    let value = serde_json::from_str::<serde_json::Value>(&text).unwrap();
    assert_eq!(value["start"], "vault");
    assert_eq!(value["description"], "Two rooms.");
    assert!(
        value["runtime"].is_object(),
        "the rest of the manifest stays"
    );
    assert_eq!(game::read_manifest(&root).unwrap().start, "vault");
    assert!(set_start_scene(&root, "armoury").is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_bundle_uses_open_documents() {
    let root = game_project("bundle");
    let mut current = StudioProject::open(&root).unwrap();
    let parked = OpenScenes::default();
    let ws = world_root(&current);
    let model = current
        .document_mut()
        .insert_instance(ClassId::Object, Some(ws))
        .unwrap();
    current.document_mut().rename(model, "Unsaved").unwrap();

    let bytes = pack_open_game(&current, &parked).unwrap();
    let bundle = game::load_bundle(&bytes).unwrap();
    assert_eq!(bundle.manifest.start, "lobby");
    assert_eq!(bundle.scenes.len(), 2);
    let lobby = serialize::load_astx(&bundle.by_key("lobby").unwrap().astx).unwrap();
    assert!(
        lobby.iter().any(|node| node.name == "Unsaved"),
        "the lobby is the document"
    );
    let vault = serialize::load_astx(&bundle.by_key("vault").unwrap().astx).unwrap();
    assert!(
        vault.iter().any(|node| node.name == "Vault"),
        "the map was built from its sources"
    );

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_scene_key_defaults_to_start_scene() {
    let root = game_project("load-start");
    set_start_scene(&root, "vault").unwrap();
    let pending = StudioProject::pending(&root, None).unwrap();
    assert_eq!(pending.scene_key(), Some("vault"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn background_place_load_replaces_stand_in() {
    let root = game_project("load");
    let mut current = StudioProject::pending(&root, Some("lobby")).expect("a stand-in opens");
    assert!(current.is_pending());
    assert_eq!(current.scene_key(), Some("lobby"));
    assert_eq!(current.manifest().name, "Scratch Game — Lobby");
    assert!(current.game().is_some(), "the stand-in knows its game");
    assert!(current.save().is_err(), "and refuses to save nothing");
    let mut parked = OpenScenes::default();

    let mut load = SceneLoad::start(&root, "lobby", None);
    assert_eq!(load.key(), "lobby");
    let loaded = loop {
        match load.poll() {
            LoadPoll::Busy(progress) => {
                assert!(matches!(
                    progress.stage,
                    "measuring" | "reading" | "building"
                ));
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            LoadPoll::Done(result) => break result.expect("the lobby loads"),
        }
    };
    assert!(!loaded.is_pending());
    assert!(has_script(&loaded, "Lobby"));

    parked.adopt(&mut current, loaded);
    assert!(!current.is_pending(), "the stand-in was replaced");
    assert!(has_script(&current, "Lobby"));
    assert!(
        !parked.holds("lobby"),
        "and not parked under the real place's key"
    );

    let mut missing = SceneLoad::start(&root, "armoury", None);
    let outcome = loop {
        match missing.poll() {
            LoadPoll::Busy(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
            LoadPoll::Done(result) => break result,
        }
    };
    let Err(error) = outcome else {
        panic!("a missing place must not load");
    };
    assert!(error.to_string().contains("armoury"));

    let mut finished = SceneLoad::start(&root, "vault", None);
    while !finished.finished() {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(finished.finished(), "still finished when asked again");
    let _ = finished.progress();
    assert!(finished.finished());
    let vault_again = finished.take().expect("the answer is still here");
    assert!(has_script(&vault_again, "Vault"));

    let vault = StudioProject::open_scene(&root, "vault").unwrap();
    parked.adopt(&mut current, vault);
    assert_eq!(current.scene_key(), Some("vault"));
    assert!(parked.holds("lobby"));

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn key_from_name_slugifies() {
    assert_eq!(key_from_name("Cold Storage"), "cold-storage");
    assert_eq!(key_from_name("  Der Riese!! "), "der-riese");
    assert_eq!(key_from_name("lobby"), "lobby");
    assert_eq!(key_from_name("Map_02 (draft)"), "map-02-draft");
    assert_eq!(key_from_name("***"), "");
}

#[test]
fn local_playtest_bundle_includes_unsaved_edits() {
    let root = game_project("local-bundle");
    let mut current = StudioProject::open(&root).unwrap();
    let parked = OpenScenes::default();
    let ws = world_root(&current);
    let model = current
        .document_mut()
        .insert_instance(ClassId::Object, Some(ws))
        .unwrap();
    current.document_mut().rename(model, "Unsaved").unwrap();

    let bytes = pack_open_game_local(&current, &parked).unwrap();
    let bundle = game::load_bundle(&bytes).unwrap();
    for place in &bundle.scenes {
        assert!(
            place.astx.is_empty(),
            "nothing serialized for '{}'",
            place.entry.key
        );
        assert_eq!(place.source.as_deref(), Some(root.as_path()));
    }
    let overlay = bundle
        .by_key("lobby")
        .unwrap()
        .overlay
        .as_deref()
        .expect("what is unsaved");
    assert!(
        overlay
            .keys()
            .any(|path| path.ends_with("scenes/lobby/Unsaved.json")),
        "{:?}",
        overlay.keys().collect::<Vec<_>>()
    );
    let lobby = serialize::load_astx(&bundle.by_key("lobby").unwrap().bytes().unwrap()).unwrap();
    assert!(
        lobby.iter().any(|node| node.name == "Unsaved"),
        "the playtest plays what is on screen"
    );
    let vault = serialize::load_astx(&bundle.by_key("vault").unwrap().bytes().unwrap()).unwrap();
    assert!(
        vault.iter().any(|node| node.name == "Vault"),
        "a transition builds it from its files"
    );
    assert!(!vault.iter().any(|node| node.name == "Unsaved"));
    asterune_game_core::blobs::flush_background();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn clean_scene_save_includes_dirty_shared_code() {
    let root = game_project("switch-shared-unsaved");
    fs::create_dir_all(root.join("Shared")).unwrap();
    fs::write(root.join("Shared/Config.astra"), "return 1\n").unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    let mut vault = StudioProject::open_scene(&root, "vault").unwrap();
    let config = lobby
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Config")
        .unwrap()
        .id;
    lobby
        .document_mut()
        .set_script_property(config, crate::ScriptProperty::Source("return 2\n".into()))
        .unwrap();
    assert!(vault.adopt_shared_from(&mut lobby).unwrap());
    assert!(
        vault.is_dirty(),
        "what the lobby has unsaved is unsaved here too"
    );
    vault.save().unwrap();
    assert_eq!(
        fs::read_to_string(root.join("Shared/Config.astra")).unwrap(),
        "return 2\n",
        "and the save writes it"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_switch_preserves_nested_shared_edits() {
    let root = game_project("switch-shared-deep");
    fs::create_dir_all(root.join("Shared/Lib")).unwrap();
    fs::write(root.join("Shared/Lib/Deep.astra"), "return 1\n").unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    let mut vault = StudioProject::open_scene(&root, "vault").unwrap();
    let deep = |project: &StudioProject| {
        project
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Deep")
            .unwrap()
            .id
    };
    let source = |project: &StudioProject| match &project
        .document()
        .arena()
        .get(deep(project))
        .unwrap()
        .component
    {
        asterune_game_core::instance::InstanceComponent::Script(script) => script.source.clone(),
        other => panic!("{other:?}"),
    };
    let edit = |project: &mut StudioProject, text: &str| {
        let id = deep(project);
        project
            .document_mut()
            .set_script_property(id, crate::ScriptProperty::Source(text.into()))
            .unwrap();
    };
    assert!(
        !vault.adopt_shared_from(&mut lobby).unwrap(),
        "nothing to take"
    );
    edit(&mut lobby, "return 2\n");
    assert!(vault.adopt_shared_from(&mut lobby).unwrap());
    assert_eq!(source(&vault), "return 2\n");
    assert!(
        !vault.adopt_shared_from(&mut lobby).unwrap(),
        "taken already"
    );
    edit(&mut vault, "return 3\n");
    assert!(lobby.adopt_shared_from(&mut vault).unwrap());
    assert_eq!(source(&lobby), "return 3\n");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn game_code_add_and_delete_update_open_scenes() {
    use asterune_game_core::instance::ClassId;
    let root = game_project("switch-shared-added");
    fs::create_dir_all(root.join("Server")).unwrap();
    fs::write(root.join("Server/Old.server.astra"), "return 1\n").unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    let mut vault = StudioProject::open_scene(&root, "vault").unwrap();
    let find = |project: &StudioProject, name: &str| project.instance_at(&format!("Server/{name}"));
    let server = lobby.instance_at("Server").unwrap();
    let added = lobby
        .document_mut()
        .insert_instance(ClassId::Script, Some(server))
        .unwrap();
    lobby.document_mut().rename(added, "Doors").unwrap();
    let old = find(&lobby, "Old").unwrap();
    lobby.document_mut().delete([old]).unwrap();

    assert!(vault.adopt_shared_from(&mut lobby).unwrap());
    assert!(find(&vault, "Doors").is_some(), "the new script is carried");
    assert!(find(&vault, "Old").is_none(), "the deleted one goes");
    assert!(vault.is_dirty());
    vault.save().unwrap();
    assert!(root.join("Server/Doors.script.astra").is_file());
    assert!(!root.join("Server/Old.server.astra").exists());

    let gate = lobby
        .document_mut()
        .insert_instance(ClassId::Script, Some(server))
        .unwrap();
    lobby.document_mut().rename(gate, "Gate").unwrap();
    lobby.save().unwrap();
    assert!(!vault.is_dirty());
    assert!(vault.adopt_shared_from(&mut lobby).unwrap());
    assert!(find(&vault, "Gate").is_some());
    assert!(!vault.is_dirty(), "what it took is in the files already");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn scene_load_preserves_concurrent_shared_edits() {
    let root = game_project("switch-shared-loading");
    fs::create_dir_all(root.join("Shared/Lib")).unwrap();
    fs::write(root.join("Shared/Lib/Deep.astra"), "return 1\n").unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    let mut load = SceneLoad::start(&root, "vault", Some(Box::new(lobby.shared_bytes_warmer())));
    let deep = |project: &StudioProject| {
        project
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Deep")
            .unwrap()
            .id
    };
    let id = deep(&lobby);
    lobby
        .document_mut()
        .set_script_property(id, crate::ScriptProperty::Source("return 2\n".into()))
        .unwrap();
    let mut vault = loop {
        match load.poll() {
            LoadPoll::Busy(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
            LoadPoll::Done(result) => break result.expect("the vault loads"),
        }
    };
    assert!(
        vault.adopt_shared_from(&mut lobby).unwrap(),
        "the edit is taken"
    );
    match &vault
        .document()
        .arena()
        .get(deep(&vault))
        .unwrap()
        .component
    {
        asterune_game_core::instance::InstanceComponent::Script(script) => {
            assert_eq!(script.source, "return 2\n");
        }
        other => panic!("{other:?}"),
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn adjacent_scene_plays_and_saves_independently() {
    let root = game_project("beside");
    let mut current = StudioProject::open(&root).unwrap();
    let parked = OpenScenes::default();
    let template = asterune_game_core::layout::read_scene_template(
        &root,
        "vault",
        &asterune_game_core::layout::ReadOptions::default(),
    )
    .unwrap();
    let beside = current
        .document_mut()
        .open_beside(template, "Vault")
        .unwrap();
    let name = current.document().arena().get(beside).unwrap().name.clone();
    assert_eq!(
        current.document().beside(),
        vec![(beside, "vault".to_owned())]
    );

    let bundle = game::load_bundle(&pack_open_game_local(&current, &parked).unwrap()).unwrap();
    assert_eq!(bundle.additive, vec!["vault".to_owned()]);
    let played = game::load_bundle(&pack_open_game(&current, &parked).unwrap()).unwrap();
    assert_eq!(
        played.additive,
        vec!["vault".to_owned()],
        "a device playtest plays it beside too"
    );
    let lobby = played
        .scenes
        .iter()
        .find(|scene| scene.entry.key == "lobby")
        .unwrap();
    let lobby = serialize::load_astx(&lobby.astx).unwrap();
    assert!(
        !lobby.iter().any(|node| node.name == name),
        "the lobby is played without the scene beside it in it"
    );
    let exported = game::load_bundle(&pack_open_game_authored(&current, &parked).unwrap()).unwrap();
    assert!(
        exported.additive.is_empty(),
        "an export plays what the game starts with"
    );

    current.save().unwrap();
    let mut written: Vec<String> = fs::read_dir(root.join("scenes/lobby"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    written.sort();
    assert_eq!(
        written,
        ["Lobby.server.astra", "scene.json"],
        "saving the lobby writes nothing of the vault into it"
    );

    current.document_mut().close_beside(beside).unwrap();
    assert!(current.document().beside().is_empty());
    assert!(current.document().arena().get(beside).is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_plays_unsaved_beside_edits() {
    let root = game_project("beside-unsaved-play");
    let mut current = StudioProject::open(&root).unwrap();
    let parked = OpenScenes::default();
    let template = asterune_game_core::layout::read_scene_template(
        &root,
        "vault",
        &asterune_game_core::layout::ReadOptions::default(),
    )
    .unwrap();
    let beside = current
        .document_mut()
        .open_beside(template, "Vault")
        .unwrap();
    let script = current
        .document()
        .arena()
        .children(beside)
        .into_iter()
        .find(|id| current.document().arena().get(*id).unwrap().name == "Vault")
        .unwrap();
    current.document_mut().rename(script, "Guard").unwrap();
    let names = |astx: &[u8]| -> Vec<String> {
        serialize::load_astx(astx)
            .unwrap()
            .iter()
            .map(|node| node.name.clone())
            .collect()
    };

    let played = game::load_bundle(&pack_open_game(&current, &parked).unwrap()).unwrap();
    let vault = names(&played.by_key("vault").unwrap().astx);
    assert!(
        vault.contains(&"Guard".to_owned()) && !vault.contains(&"Vault".to_owned()),
        "{vault:?}"
    );

    let local = game::load_bundle(&pack_open_game_local(&current, &parked).unwrap()).unwrap();
    let vault = names(&local.by_key("vault").unwrap().bytes().unwrap());
    assert!(
        vault.contains(&"Guard".to_owned()) && !vault.contains(&"Vault".to_owned()),
        "{vault:?}"
    );
    assert!(
        root.join("scenes/vault/Vault.server.astra").is_file(),
        "nothing is written"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_adoption_preserves_scene_specific_code() {
    let root = game_project("switch-shared-unknown");
    fs::create_dir_all(root.join("Server")).unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    fs::write(root.join("Server/Extra.server.astra"), "return 1\n").unwrap();
    let mut vault = StudioProject::open_scene(&root, "vault").unwrap();
    assert!(vault.instance_at("Server/Extra").is_some());
    vault.adopt_shared_from(&mut lobby).unwrap();
    assert!(vault.instance_at("Server/Extra").is_some());
    assert!(!vault.is_dirty());
    fs::remove_dir_all(root).unwrap();
}

fn folder_package_beside(root: &Path, tag: &str) -> PathBuf {
    let kit = root.parent().unwrap().join(format!("{tag}-kit"));
    fs::create_dir_all(kit.join("Shared")).unwrap();
    fs::create_dir_all(kit.join("scenes")).unwrap();
    fs::write(
        kit.join("package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*" }"#,
    )
    .unwrap();
    fs::write(kit.join("Shared/Config.astra"), "return 'kit'\n").unwrap();
    fs::write(
        kit.join("scenes/Pit.json"),
        r#"{ "class": "Object", "name": "Pit" }"#,
    )
    .unwrap();
    let text = fs::read_to_string(root.join("asterune.json")).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = serde_json::json!({ "@me/kit": { "path": format!("../{tag}-kit") } });
    fs::write(
        root.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(root, None).unwrap();
    kit
}

#[test]
fn package_and_game_code_paths_remain_distinct() {
    let root = game_project("switch-shared-package");
    fs::create_dir_all(root.join("Shared")).unwrap();
    fs::write(root.join("Shared/Config.astra"), "return 'game'\n").unwrap();
    let kit = folder_package_beside(&root, "switch-shared-package");
    let mut lobby = StudioProject::open(&root).unwrap();
    let config = lobby.instance_at("Shared/Config").unwrap();
    lobby
        .document_mut()
        .set_script_property(
            config,
            crate::ScriptProperty::Source("return 'edited'\n".into()),
        )
        .unwrap();
    let mut pit = StudioProject::open_scene(&root, "@me/kit:Pit").unwrap();
    assert!(pit.package_scene().is_some_and(|place| place.editable));
    assert!(
        !pit.adopt_shared_from(&mut lobby).unwrap(),
        "the game's code stays the game's"
    );
    assert!(
        !lobby.adopt_shared_from(&mut pit).unwrap(),
        "and the package's the package's"
    );
    pit.save().unwrap();
    assert_eq!(
        fs::read_to_string(kit.join("Shared/Config.astra")).unwrap(),
        "return 'kit'\n"
    );
    let packed = SceneSnapshot::of(&lobby)
        .astx_with_shared(&SceneSnapshot::of(&pit), false)
        .unwrap();
    let arena = serialize::load_astx(&packed).unwrap();
    let sources: Vec<String> = arena
        .iter()
        .filter(|node| node.name == "Config")
        .filter_map(|node| match &node.component {
            asterune_game_core::instance::InstanceComponent::Script(script) => {
                Some(script.source.clone())
            }
            _ => None,
        })
        .collect();
    assert_eq!(sources, ["return 'edited'\n"]);
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(kit).unwrap();
}

fn git(dir: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[test]
fn git_package_scenes_are_read_only() {
    let root = game_project("git-scene-save");
    let cache = root.join(".cache");
    // SAFETY: each test runs in its own process.
    unsafe { std::env::set_var(asterune_env::PACKAGE_CACHE.name(), &cache) };
    let repo = root.parent().unwrap().join("git-scene-save-repo");
    fs::create_dir_all(repo.join("scenes/Hut")).unwrap();
    fs::write(
        repo.join("package.json"),
        r#"{ "name": "@me/hut", "version": "1.0.0", "asterune": "*" }"#,
    )
    .unwrap();
    fs::write(
        repo.join("scenes/Hut/scene.json"),
        r#"{ "class": "Object", "name": "Hut" }"#,
    )
    .unwrap();
    fs::write(
        repo.join("scenes/Hut/Door.json"),
        r#"{ "class": "Object", "name": "Door" }"#,
    )
    .unwrap();
    git(&repo, &["init", "--quiet", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "--quiet", "-m", "1.0.0"]);
    git(&repo, &["tag", "v1.0.0"]);
    let text = fs::read_to_string(root.join("asterune.json")).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] =
        serde_json::json!({ "@me/hut": { "git": repo.to_string_lossy(), "version": "^1.0.0" } });
    fs::write(
        root.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&root, None).unwrap();

    let mut hut = StudioProject::open_scene(&root, "@me/hut:Hut").unwrap();
    let place = hut.package_scene().cloned().unwrap();
    assert!(!place.editable);
    let files = |dir: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let mut out: Vec<_> = walk(dir)
            .into_iter()
            .map(|path| {
                let bytes = fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        out.sort();
        out
    };
    let before = files(&place.root);
    let door = hut
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Door")
        .unwrap()
        .id;
    if hut.stored_as_folder(door).is_some() {
        assert!(
            hut.store_as_folder(door, true).is_err(),
            "the lock refuses a storage change"
        );
    }
    hut.save().unwrap();
    assert_eq!(
        files(&place.root),
        before,
        "nothing in the package's folder changed"
    );
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(repo).unwrap();
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}

#[test]
fn playtest_recovers_unsaved_folder_package_scene() {
    let root = game_project("package-recovery");
    fs::create_dir_all(root.join("scenes")).unwrap();
    let kit = folder_package_beside(&root, "package-recovery");
    let mut pit = StudioProject::open_scene(&root, "@me/kit:Pit").unwrap();
    let id = pit
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Pit")
        .unwrap()
        .id;
    let added = pit
        .document_mut()
        .insert_instance(ClassId::Object, Some(id))
        .unwrap();
    pit.document_mut().rename(added, "DeepPit").unwrap();
    let overlay = pit.recovery_overlay().unwrap();
    assert!(
        !overlay.is_empty() && overlay.keys().all(|path| path.starts_with("@me/kit/")),
        "{:?}",
        overlay.keys().collect::<Vec<_>>()
    );

    let bytes = pack_open_game_local(&pit, &OpenScenes::default()).unwrap();
    let bundle = game::load_bundle(&bytes).unwrap();
    let played =
        serialize::load_astx(&bundle.by_key("@me/kit:Pit").unwrap().bytes().unwrap()).unwrap();
    assert!(
        played.iter().any(|node| node.name == "DeepPit"),
        "the playtest plays the unsaved edit"
    );

    let mut reopened = StudioProject::open_scene(&root, "@me/kit:Pit").unwrap();
    reopened.restore_document(&overlay).unwrap();
    assert!(
        reopened
            .document()
            .arena()
            .iter()
            .any(|node| node.name == "DeepPit")
    );
    reopened.save().unwrap();
    assert!(
        fs::read_to_string(kit.join("scenes/Pit.json"))
            .unwrap()
            .contains("DeepPit")
    );
    assert!(
        !root.join("scenes/Pit.json").exists(),
        "nothing of it lands in the project"
    );
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(kit).unwrap();
}

#[test]
fn scene_switch_retains_only_live_root_bytes() {
    let root = game_project("switch-shared-forget");
    fs::create_dir_all(root.join("Shared/Lib")).unwrap();
    fs::write(root.join("Shared/Lib/Deep.astra"), "return 1\n").unwrap();
    let mut lobby = StudioProject::open(&root).unwrap();
    let mut vault = StudioProject::open_scene(&root, "vault").unwrap();
    let roots = lobby.shared_root_paths().len();
    for round in 0..6 {
        let id = lobby
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Deep")
            .unwrap()
            .id;
        lobby
            .document_mut()
            .set_script_property(
                id,
                crate::ScriptProperty::Source(format!("return {round}\n")),
            )
            .unwrap();
        lobby.shared_bytes_warmer()();
        assert!(vault.adopt_shared_from(&mut lobby).unwrap());
        vault.shared_bytes_warmer()();
        std::mem::swap(&mut lobby, &mut vault);
    }
    assert!(
        lobby.subtree_bytes_kept() <= 2 * roots,
        "{} kept",
        lobby.subtree_bytes_kept()
    );
    assert!(
        vault.subtree_bytes_kept() <= 2 * roots,
        "{} kept",
        vault.subtree_bytes_kept()
    );
    fs::remove_dir_all(root).unwrap();
}
