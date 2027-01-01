use super::*;
use std::path::PathBuf;

fn write(path: &Path, contents: &str) {
    std::fs::create_dir_all(path.parent().expect("a file has a parent")).unwrap();
    std::fs::write(path, contents).unwrap();
}

fn scripts(world: &World) -> Vec<(String, ClassId, String)> {
    world
        .instances()
        .iter()
        .filter_map(|node| match &node.component {
            InstanceComponent::Script(script) => Some((
                world.instances().full_name(node.id).unwrap_or_default(),
                node.class,
                script.source.clone(),
            )),
            _ => None,
        })
        .collect()
}

fn scratch(name: &str) -> PathBuf {
    asterune_testkit::scratch(&format!("game-{name}"))
}

const PROJECT: &str = "900-sample";

const FOLDER: &str = "{ \"class\": \"Folder\" }";

fn sample_game(root: &Path) {
    write(
        &root.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby" }}"#
        ),
    );
    write(&root.join("Shared/Config.astra"), "return { rounds = 3 }");
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    write(
        &root.join("scenes/lobby/Lobby.server.astra"),
        "print('lobby')",
    );
    write(
        &root.join("scenes/arena/scene.json"),
        r#"{ "class": "Folder", "about": { "title": "The Arena", "summary": "Where it happens.",
                 "tags": ["map"], "meta": { "chapter": 1 } } }"#,
    );
    write(
        &root.join("scenes/arena/Arena.server.astra"),
        "print('arena')",
    );
    write(&root.join("scenes/arena/Hud.client.astra"), "print('hud')");
}

#[test]
fn scenes_are_files_and_directories() {
    let root = scratch("discovery");
    sample_game(&root);
    write(
        &root.join("scenes/props/Crate.json"),
        r#"{ "class": "Object" }"#,
    );
    std::fs::create_dir_all(root.join("scenes/notes")).unwrap();

    let manifest = read_manifest(&root).unwrap();
    assert_eq!(
        manifest
            .scenes
            .iter()
            .map(|scene| scene.key.as_str())
            .collect::<Vec<_>>(),
        ["arena", "lobby", "props/Crate"],
        "a file or a directory with a scene.json is a scene (a directory without one groups them), sorted so a pack is reproducible"
    );
    assert_eq!(manifest.start().key, "lobby");

    let arena = manifest.scene("arena").unwrap();
    assert_eq!(arena.title, "The Arena");
    assert_eq!(arena.summary, "Where it happens.");
    assert!(arena.has_tag("map"));
    assert_eq!(arena.meta["chapter"], serde_json::json!(1));

    let lobby = manifest.scene("lobby").unwrap();
    assert_eq!(lobby.title, "Lobby");
    assert!(lobby.tags.is_empty());
    assert_eq!(manifest.scene("props/Crate").unwrap().title, "Crate");

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn place_ids_depend_on_game_and_key() {
    assert_ne!(
        derive_place_id("900", "lobby"),
        derive_place_id(PROJECT, "arena")
    );
    assert_ne!(
        derive_place_id("900", "lobby"),
        derive_place_id("901", "lobby")
    );
    assert!(derive_place_id("900", "lobby") > 0);

    let root = scratch("ids");
    sample_game(&root);
    let manifest = read_manifest(&root).unwrap();
    assert_eq!(
        manifest.scene("arena").unwrap().id,
        derive_place_id(PROJECT, "arena")
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn manifest_project_id() {
    let root = scratch("project-id");
    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "4a55fc4d-fdd4-4ce4-8e29-7a6b4ee56f65",
                 "name": "Example Game", "start": "lobby" }"#,
    );
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    write(&root.join("scenes/arena/scene.json"), FOLDER);

    let manifest = read_manifest(&root).unwrap();
    assert_eq!(manifest.project_id, "4a55fc4d-fdd4-4ce4-8e29-7a6b4ee56f65");
    assert_eq!(
        manifest.scene("arena").unwrap().id,
        derive_place_id("4a55fc4d-fdd4-4ce4-8e29-7a6b4ee56f65", "arena"),
        "a scene is keyed within its game, by what the game is"
    );

    let first = new_project_id();
    assert_ne!(first, new_project_id());
    assert_eq!(first.len(), 36, "{first}");
    assert!(is_project_id(&first));
    for refused in ["", "a/b", &"x".repeat(200)] {
        assert!(!is_project_id(refused), "{refused:?}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn newer_manifest_version_rejected() {
    let root = scratch("newer");
    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 99, "projectId": "p", "name": "Later", "start": "lobby" }"#,
    );
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    let error = read_manifest(&root).unwrap_err().to_string();
    assert!(error.contains("format 99"), "{error}");

    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 1, "name": "Nameless", "start": "lobby" }"#,
    );
    let error = read_manifest(&root).unwrap_err().to_string();
    assert!(error.contains("projectId"), "{error}");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn game_code_loads_in_every_scene() {
    let root = scratch("shared");
    sample_game(&root);

    for key in ["lobby", "arena"] {
        let world = build_scene_world(&root, key).unwrap();
        let names: Vec<String> = scripts(&world)
            .into_iter()
            .map(|(full_name, _, _)| full_name)
            .collect();
        assert!(
            names.iter().any(|name| name.ends_with("Shared.Config")),
            "{key} is missing the game's module: {names:?}"
        );
    }
    let lobby = build_scene_world(&root, "lobby").unwrap();
    assert!(
        !scripts(&lobby)
            .iter()
            .any(|(name, _, _)| name.contains("Arena")),
        "the lobby's world does not carry the arena's scripts"
    );
    let world_root = lobby.world_root_id();
    let scene = lobby
        .instances()
        .find_first_child(world_root, "lobby", false)
        .expect("the scene's root is in World, named by its key");
    assert!(
        lobby
            .instances()
            .find_first_child(scene, "Lobby", false)
            .is_some(),
        "its scripts are in it"
    );

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bundle_round_trips_scenes_and_metadata() {
    let root = scratch("bundle");
    sample_game(&root);

    let bytes = pack_game(&root).unwrap();
    let bundle = load_bundle(&bytes).unwrap();

    assert_eq!(bundle.manifest.name, "Sample");
    assert_eq!(bundle.manifest.project_id, PROJECT);
    assert_eq!(bundle.start().entry.key, "lobby");
    assert_eq!(bundle.scenes.len(), 2);
    for scene in &bundle.scenes {
        let arena = load_astx(&scene.astx).unwrap();
        assert!(arena.len() > 1, "{} is empty", scene.entry.key);
    }
    let arena = bundle.by_key("arena").unwrap();
    assert!(arena.entry.has_tag("map"));
    assert_eq!(arena.entry.meta["chapter"], serde_json::json!(1));
    assert_eq!(arena.entry.summary, "Where it happens.");
    assert!(bundle.scene(derive_place_id(PROJECT, "arena")).is_some());
    assert!(bundle.scene(1).is_none());

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bundle_header_rejects_duplicates_and_bad_fields() {
    let root = scratch("bundleheader");
    sample_game(&root);
    let bytes = pack_game(&root).unwrap();
    let header_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let header: serde_json::Value = serde_json::from_slice(&bytes[16..16 + header_len]).unwrap();
    let body = &bytes[16 + header_len..];
    let repack = |header: &serde_json::Value| {
        let header = serde_json::to_vec(header).unwrap();
        let mut out = BUNDLE_MAGIC.to_vec();
        out.extend_from_slice(&BUNDLE_VERSION.to_le_bytes());
        out.extend_from_slice(&(header.len() as u32).to_le_bytes());
        out.extend_from_slice(&header);
        out.extend_from_slice(body);
        out
    };
    assert!(
        load_bundle(&repack(&header)).is_ok(),
        "the header as written loads"
    );

    let mut doubled = header.clone();
    doubled["scenes"][1]["offset"] = header["scenes"][0]["offset"].clone();
    doubled["scenes"][1]["length"] = header["scenes"][0]["length"].clone();
    let error = load_bundle(&repack(&doubled)).expect_err("overlapping ranges");
    assert!(error.to_string().contains("layout"), "{error}");

    let mut same_key = header.clone();
    same_key["scenes"][1]["key"] = header["scenes"][0]["key"].clone();
    assert!(
        load_bundle(&repack(&same_key)).is_err(),
        "two scenes, one key"
    );

    let mut coerced = header.clone();
    coerced["scenes"][0]["offset"] = serde_json::json!("0");
    assert!(
        load_bundle(&repack(&coerced)).is_err(),
        "an offset is a number"
    );

    let mut unknown = header.clone();
    unknown["scenes"][0]["tag"] = serde_json::json!(["map"]);
    assert!(
        load_bundle(&repack(&unknown)).is_err(),
        "a typo is not silently dropped"
    );

    let mut elsewhere = header.clone();
    elsewhere["start"] = serde_json::json!("nowhere");
    assert!(load_bundle(&repack(&elsewhere)).is_err());

    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn source_tree_symlink_rejected() {
    let root = scratch("symlink");
    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "links", "name": "Links", "start": "lobby" }"#,
    );
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    write(&root.join("Server/Lobby.server.astra"), "print('lobby')");
    let outside = scratch("symlink-outside");
    write(&outside.join("Secret.server.astra"), "print('secret')");
    std::os::unix::fs::symlink(&outside, root.join("Server/Elsewhere")).unwrap();
    let error = match build_scene_world(&root, "lobby") {
        Ok(_) => panic!("a link is refused"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("symbolic link"), "{error}");
    std::fs::remove_dir_all(root).unwrap();
    std::fs::remove_dir_all(outside).unwrap();
}

#[test]
fn unplayable_manifest_rejected_at_pack() {
    let root = scratch("manifest");
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    write(&root.join("scenes/arena.json"), r#"{ "class": "Folder" }"#);

    let cases = [
        r#"{ "format": 1, "projectId": "x", "name": "X", "start": "nowhere" }"#,
        r#"{ "format": 1, "name": "X", "start": "lobby" }"#,
        r#"{ "format": 1, "projectId": "x", "name": "X", "start": "lobby",
                 "scenes": [ { "key": "lobby", "id": 2 } ] }"#,
        r#"{ "format": 1, "projectId": "x", "name": "X", "start": "lobby", "id": 1 }"#,
        r#"{ "projectId": "x", "name": "X", "start": "lobby" }"#,
    ];
    for case in cases {
        write(&root.join(MANIFEST_FILE), case);
        assert!(
            read_manifest(&root).is_err(),
            "this should not have been accepted: {case}"
        );
    }

    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "x", "name": "X", "start": "lobby" }"#,
    );
    assert!(read_manifest(&root).is_ok());
    write(
        &root.join("scenes/arena.json"),
        r#"{ "class": "Folder", "about": { "tag": ["map"] } }"#,
    );
    assert!(matches!(read_manifest(&root), Err(GameError::Manifest(_))));

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn start_scene_default() {
    let root = scratch("start");
    write(
        &root.join(MANIFEST_FILE),
        r#"{ "format": 1, "projectId": "x", "name": "X" }"#,
    );
    write(&root.join("scenes/lobby/scene.json"), FOLDER);
    write(&root.join("scenes/arena/scene.json"), FOLDER);
    assert!(
        matches!(read_manifest(&root), Err(GameError::Manifest(_))),
        "two scenes, and none named the start"
    );

    std::fs::remove_dir_all(root.join("scenes/arena")).unwrap();
    assert_eq!(read_manifest(&root).unwrap().start, "lobby", "the only one");

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn client_bundle_excludes_server_content() {
    let root = scratch("client");
    sample_game(&root);
    write(&root.join("Server/Secret.astra"), "return { answer = 42 }");
    write(&root.join("Shared/Net.astra"), "return {}");
    write(&root.join("Client/Menu.script.astra"), "print('menu')");

    let bundle = load_bundle(&pack_game(&root).unwrap()).unwrap();
    let arena =
        load_astx(&client_place_astx(&bundle.by_key("arena").unwrap().astx).unwrap()).unwrap();
    let named = |name: &str| {
        arena
            .iter()
            .any(|node| node.name == name && !node.destroyed)
    };

    assert!(named("Menu"), "the client keeps the game's client code");
    assert!(
        !named("Hud"),
        "a scene's own scripts come with the scene's content (replicated), not with this half"
    );
    assert!(named("Net"), "the client keeps Shared");
    assert!(named("Config"), "the client keeps the shared modules");
    assert!(!named("Arena"), "a Script never leaves the server");
    assert!(!named("Secret"), "Server never leaves the server");

    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bundled_packages_mount_at_session_start() {
    let root = scratch("packages");
    let game = root.join("game");
    sample_game(&game);
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@me/grapple": {{ "path": "../grapple" }} }} }}"#
        ),
    );
    write(
        &game.join("scenes/lobby/Pit.json"),
        r#"{ "class": "Folder", "id": "aaaaaaaaaaaaa", "scene": { "source": "@me/grapple:Pit" } }"#,
    );
    let package = root.join("grapple");
    write(
        &package.join("package.json"),
        r#"{ "name": "@me/grapple", "version": "1.0.0", "asterune": "*", "permissions": ["http"] }"#,
    );
    write(&package.join("Shared/Hook.astra"), "return 'hook'");
    write(&package.join("Shared/Rope.astra"), "return 'rope'");
    write(&package.join("Server/Reel.server.astra"), "print('reel')");
    write(
        &package.join("settings.json"),
        r#"{ "Physics": { "Gravity": 5 } }"#,
    );
    write(&package.join("scenes/Pit/scene.json"), FOLDER);
    write(
        &package.join("scenes/Pit/Spike.json"),
        r#"{ "class": "Folder" }"#,
    );
    write(
        &game.join("Shared/Packages/@me/grapple/Hook.astra"),
        "return 'mine'",
    );
    crate::packages::update_project(&game, None).unwrap();

    let world = build_scene_world(&game, "lobby").unwrap();
    let names: Vec<String> = world
        .instances()
        .iter()
        .filter_map(|node| world.instances().full_name(node.id))
        .collect();
    assert!(
        names.iter().any(|name| name.ends_with("lobby.Pit.Spike")),
        "{names:?}"
    );

    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    assert_eq!(bundle.packages.len(), 1);
    assert_eq!(bundle.packages[0].permissions, ["http"]);
    assert!(
        bundle.by_key("@me/grapple:Pit").is_some(),
        "its scenes are the game's"
    );
    assert_eq!(bundle.settings.packages.len(), 1);
    let resolved = bundle
        .settings
        .resolve(crate::project_settings::Platform::Server);
    assert_eq!(resolved.get(crate::project_settings::PHYSICS_GRAVITY), 5.0);

    let mut session = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut session, &bundle, "lobby");
    begin_session(&mut session, &bundle, "lobby");
    let names: Vec<String> = session
        .instances()
        .iter()
        .filter_map(|node| session.instances().full_name(node.id))
        .collect();
    let mut mounted: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| name.contains("Packages"))
        .collect();
    mounted.sort_unstable();
    assert_eq!(
        mounted,
        [
            "Server.Packages",
            "Server.Packages.@me",
            "Server.Packages.@me.grapple",
            "Server.Packages.@me.grapple.Reel",
            "Shared.Packages",
            "Shared.Packages.@me",
            "Shared.Packages.@me.grapple",
            "Shared.Packages.@me.grapple.Hook",
            "Shared.Packages.@me.grapple.Rope",
        ],
        "mounted once"
    );
    let hooks: Vec<String> = scripts(&session)
        .into_iter()
        .filter(|(name, ..)| name.ends_with("Hook"))
        .map(|(_, _, source)| source)
        .collect();
    assert_eq!(hooks, ["return 'mine'"], "the project's copy, once");
    assert!(session.package_may("@me/grapple", "http").is_ok());
    assert!(
        session
            .package_may("@me/grapple", "storage")
            .unwrap_err()
            .contains("\"storage\"")
    );

    let mut joined = build_scene_world(&game, "lobby").unwrap();
    joined.set_networked(true);
    joined.instances_mut().use_client_ids();
    join_session(&mut joined, &bundle, "lobby");
    assert!(joined.package_may("@me/grapple", "http").is_ok());
    let mut publisher = crate::world::instance_replica::InstancePublisher::new();
    for (_, batches) in publisher.pass(&session, &[1]) {
        for batch in batches {
            let _ = joined.apply_instance_updates(batch.updates, &batch.records, &batch.bytes);
        }
    }
    joined.settle_instance_parents();
    let ropes = scripts(&joined)
        .into_iter()
        .filter(|(name, ..)| name.ends_with("grapple.Rope"))
        .count();
    assert_eq!(ropes, 1, "a client has the server's, and no other");

    let template = BundleScenes::new(&bundle);
    let pit = crate::scene::live::SceneSource::read(&template, "@me/grapple:Pit").unwrap();
    assert_eq!(pit.key, "@me/grapple:Pit");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn scenes_enable_requested_features() {
    use crate::scene::live::LoadOptions;
    let root = scratch("features");
    let game = root.join("game");
    sample_game(&game);
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@me/kit": {{ "path": "../kit" }} }},
                 "features": ["@me/kit:hud"] }}"#
        ),
    );
    write(
        &game.join("scenes/arena/scene.json"),
        r#"{ "class": "Folder", "about": { "features": ["@me/kit:spawn", "@me/kit:other-spawn"] } }"#,
    );
    write(
        &game.join("scenes/pit.json"),
        r#"{ "class": "Folder", "about": { "features": ["@me/kit:hud"] } }"#,
    );
    let kit = root.join("kit");
    write(
        &kit.join("package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*", "features": {
             "hud": { "ui": ["Hud"] },
             "spawn": { "slots": ["player-control"] },
             "other-spawn": { "slots": ["player-control"] } } }"#,
    );
    write(&kit.join("scenes/Hud.json"), r#"{ "class": "ScreenGui" }"#);
    write(
        &kit.join("scenes/Loading.json"),
        r#"{ "class": "ScreenGui" }"#,
    );
    write(
        &kit.join("features/hud/Client/Bar.client.astra"),
        "print('bar')",
    );
    write(
        &kit.join("features/spawn/Server/Spawner.server.astra"),
        "print('spawn')",
    );
    write(
        &kit.join("features/other-spawn/Server/Other.server.astra"),
        "print('other')",
    );
    crate::packages::update_project(&game, None).unwrap();

    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    assert_eq!(bundle.manifest.features, ["@me/kit:hud"]);
    assert_eq!(bundle.packages[0].features.len(), 3);
    let mut world = build_scene_world(&game, "lobby").unwrap();
    world.add_player_standing(7, "Ada", glam::Vec3::ZERO);
    begin_session(&mut world, &bundle, "lobby");
    let has = |world: &World, name: &str| {
        world.instances().iter().any(|node| {
            world
                .instances()
                .full_name(node.id)
                .is_some_and(|full| full.ends_with(name))
        })
    };
    assert_eq!(world.active_features(), ["@me/kit:hud"]);
    assert!(has(&world, "Client.Features.@me.kit.hud.Bar"));
    assert!(has(&world, "Ada.UI.Hud"), "the player has its UI");

    world.set_loading_screen(Some("@me/kit:Loading".into()));
    world.change_scene("arena", LoadOptions::default()).unwrap();
    assert!(has(&world, "Ada.UI.Loading"), "the loading screen shows");
    for _ in 0..400 {
        world.step_scenes();
        if world.main_scene().is_some_and(|scene| scene.key == "arena") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    world.step_scenes();
    assert_eq!(
        world.active_features(),
        ["@me/kit:other-spawn"],
        "{:?}",
        world.feature_problems()
    );
    assert!(world.feature_problems()[0].contains("both claim \"player-control\""));
    assert!(
        !has(&world, "Features.@me.kit.hud.Bar"),
        "switched off, its content goes"
    );
    assert!(!has(&world, "Ada.UI.Hud"), "and its UI");
    assert!(has(&world, "Server.Features.@me.kit.other-spawn.Other"));
    assert!(
        !has(&world, "Ada.UI.Loading"),
        "and goes once the scene is in"
    );

    let pit = world.load_scene("pit", LoadOptions::default()).unwrap();
    for _ in 0..400 {
        world.step_scenes();
        if world
            .loaded_scene(pit)
            .is_some_and(|scene| scene.is_loaded())
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    world.step_scenes();
    assert_eq!(
        world.active_features(),
        ["@me/kit:hud", "@me/kit:other-spawn"]
    );
    assert!(has(&world, "Ada.UI.Hud"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bundle_includes_input_actions() {
    let root = scratch("input");
    let game = root.join("game");
    sample_game(&game);
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@me/kit": {{ "path": "../kit" }} }} }}"#
        ),
    );
    write(
        &game.join("input.json"),
        r#"{ "actions": { "Jump": { "type": "Button" } },
             "contexts": { "Gameplay": { "default": true, "mappings": [{ "action": "Jump", "input": "Key.Space" }] } } }"#,
    );
    write(
        &root.join("kit/package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*" }"#,
    );
    write(
        &root.join("kit/input.json"),
        r#"{ "actions": { "Honk": { "type": "Button" } },
             "contexts": { "Car": { "mappings": [{ "action": "Honk", "input": "Key.H" }] } } }"#,
    );
    crate::packages::update_project(&game, None).unwrap();
    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    assert_eq!(bundle.input.len(), 2);
    let mut session = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut session, &bundle, "lobby");
    let assets = session.input_bindings().assets();
    assert!(assets.actions.contains_key("Jump") && assets.actions.contains_key("@me/kit:Honk"));
    assert_eq!(
        session.input_bindings().active_contexts(),
        ["UI", "Gameplay"],
        "the engine's UI context, and the game's"
    );
    assert!(session.add_input_context("@me/kit:Car"));

    let written = layout::write_actions_module(&game, false)
        .unwrap()
        .expect("written");
    let module = std::fs::read_to_string(written).unwrap();
    assert!(
        module.contains("Jump = action(\"Jump\") :: InputAction<boolean>"),
        "{module}"
    );
    assert!(module.contains("MeKit = {"), "{module}");
    assert_eq!(
        layout::write_actions_module(&game, false).unwrap(),
        None,
        "unchanged: not written"
    );
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn project_script_overrides_native_implementation() {
    let root = scratch("engine-copy");
    let game = root.join("game");
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@asterune/character": {{ "version": "^0.1", "off": ["Client/CharacterSounds"] }} }} }}"#
        ),
    );
    write(&game.join("scenes/lobby/scene.json"), FOLDER);
    write(
        &game.join("Client/Packages/@asterune/character/Animate.client.astra"),
        "print('my animate')",
    );
    write(
        &game.join("Client/Packages/@asterune/character/CharacterSounds.client.astra"),
        "print('mine, off')",
    );
    crate::packages::update_project(&game, None).unwrap();

    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    let character = &bundle.packages[0];
    assert!(
        character
            .native
            .iter()
            .any(|(path, id)| path == "Client/Animate" && id == "character/Animate")
    );
    assert_eq!(character.off, ["Client/CharacterSounds"]);

    let mut session = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut session, &bundle, "lobby");
    let copy =
        project_copy(&session, "@asterune", "character", "Client/Animate").expect("the copy stays");
    let source = match &session.instances().get(copy).unwrap().component {
        crate::instance::InstanceComponent::Script(script) => script.source.clone(),
        _ => panic!("not a script"),
    };
    assert_eq!(
        source, "print('my animate')",
        "the project's copy, not the package's"
    );
    assert!(
        project_copy(&session, "@asterune", "character", "Client/Camera").is_none(),
        "untouched: native"
    );
    assert!(
        project_copy(&session, "@asterune", "character", "Client/CharacterSounds").is_none(),
        "off: gone"
    );
    assert_eq!(
        session.natives_left_out(),
        ["character/Animate", "character/CharacterSounds"]
    );
    assert!(session.native_left_out("character/Animate", "character/Animate"));
    assert!(!session.native_left_out("character/Camera", "character/Camera"));
}

#[test]
fn init_override_preserves_package_children() {
    let root = scratch("init-copy");
    let game = root.join("game");
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@asterune/character": {{ "version": "^0.1" }} }} }}"#
        ),
    );
    write(&game.join("scenes/lobby/scene.json"), FOLDER);
    write(
        &game.join("Client/Packages/@asterune/character/PlayerModule/init.client.astra"),
        "print('my player module')",
    );
    crate::packages::update_project(&game, None).unwrap();
    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    let mut session = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut session, &bundle, "lobby");
    let copy = project_copy(&session, "@asterune", "character", "Client/PlayerModule")
        .expect("the copy stays");
    let source = match &session.instances().get(copy).unwrap().component {
        crate::instance::InstanceComponent::Script(script) => script.source.clone(),
        _ => panic!("not a script"),
    };
    assert_eq!(source, "print('my player module')");
    assert!(
        session
            .instances()
            .find_first_child(copy, "ControlModule", false)
            .is_some(),
        "the package's ControlModule is inside the project's copy"
    );
    assert!(session.native_left_out("player/ControlModule", "player/ControlModule"));
}

#[test]
fn disabling_piece_excludes_associated_native_script() {
    let root = scratch("clips-off");
    let game = root.join("game");
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@asterune/character": {{ "version": "^0.1",
                   "off": ["Shared/Clips", "Client/PlayerModule/ControlModule/VRControls"] }} }} }}"#
        ),
    );
    write(&game.join("scenes/lobby/scene.json"), FOLDER);
    crate::packages::update_project(&game, None).unwrap();
    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    let mut session = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut session, &bundle, "lobby");
    for path in ["Shared/Clips", "Server/Clips", "Client/Clips"] {
        assert!(
            project_copy(&session, "@asterune", "character", path).is_none(),
            "{path} is off"
        );
    }
    assert!(session.native_left_out("character/Clips", "character/Clips"));
    assert!(
        session.native_left_out("player/VRControls", "player/ControlModule"),
        "VR controls are off"
    );
    assert!(
        !session.native_left_out("player/ControlModule", "player/ControlModule"),
        "the rest of the controls run"
    );
}

#[test]
fn package_mount_preserves_internal_references() {
    use crate::instance::{MaterialVariantComponent, ShaderSourceComponent};
    let mut package = World::new();
    let shared = package.data_model.get_service(ClassId::Shared).unwrap();
    let arena = package.instances_mut();
    let shaders = arena.allocate(ClassId::Folder, "Shaders", InstanceComponent::None);
    arena.set_parent(shaders, Some(shared)).unwrap();
    let glow = arena.allocate(
        ClassId::SurfaceShader,
        "Glow",
        InstanceComponent::ShaderSource(ShaderSourceComponent::for_class(ClassId::SurfaceShader)),
    );
    arena.set_parent(glow, Some(shaders)).unwrap();
    let materials = arena.allocate(ClassId::Folder, "Materials", InstanceComponent::None);
    arena.set_parent(materials, Some(shared)).unwrap();
    let stone = arena.allocate(
        ClassId::MaterialVariant,
        "GlowStone",
        InstanceComponent::MaterialVariant(MaterialVariantComponent {
            shader: Some(glow),
            ..MaterialVariantComponent::default()
        }),
    );
    arena.set_parent(stone, Some(materials)).unwrap();

    let mut world = World::new();
    let home = world.data_model.get_service(ClassId::Shared).unwrap();
    merge_into(
        &mut world,
        package.instances(),
        shared,
        home,
        "@me/glow",
        "Shared",
        &|_| false,
    );
    let arena = world.instances();
    let child = |parent, name| arena.find_first_child(parent, name, false).unwrap();
    let glow = child(child(home, "Shaders"), "Glow");
    let stone = child(child(home, "Materials"), "GlowStone");
    match &arena.get(stone).unwrap().component {
        InstanceComponent::MaterialVariant(variant) => {
            assert_eq!(
                variant.shader,
                Some(glow),
                "the material's shader is the mounted one"
            )
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn project_feature_override_requires_enabled_feature() {
    use crate::scene::live::LoadOptions;
    let root = scratch("feature-copies");
    let game = root.join("game");
    sample_game(&game);
    write(
        &game.join(MANIFEST_FILE),
        &format!(
            r#"{{ "format": 1, "projectId": "{PROJECT}", "name": "Sample", "start": "lobby",
                 "packages": {{ "@me/kit": {{ "path": "../kit" }} }},
                 "features": ["@me/kit:hud"] }}"#
        ),
    );
    write(
        &game.join("scenes/quiet.json"),
        r#"{ "class": "Folder", "about": { "features": [] } }"#,
    );
    let kit = root.join("kit");
    write(
        &kit.join("package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*", "features": { "hud": {} } }"#,
    );
    write(
        &kit.join("features/hud/Client/Bar.client.astra"),
        "print('theirs')",
    );
    write(
        &game.join("Client/Features/@me/kit/hud/Bar.client.astra"),
        "print('mine')",
    );
    crate::packages::update_project(&game, None).unwrap();
    let bundle = load_bundle(&pack_game(&game).unwrap()).unwrap();
    let bars = |world: &World| -> Vec<String> {
        let client = world.data_model.get_service(ClassId::Client).unwrap();
        let arena = world.instances();
        arena
            .iter()
            .filter(|node| node.name == "Bar" && arena.is_descendant_of(node.id, client))
            .filter_map(|node| match &node.component {
                InstanceComponent::Script(script) => {
                    Some(format!("{}: {}", arena.full_name(node.id)?, script.source))
                }
                _ => None,
            })
            .collect()
    };
    let change = |world: &mut World, key: &str| {
        world.change_scene(key, LoadOptions::default()).unwrap();
        for _ in 0..400 {
            world.step_scenes();
            if world.main_scene().is_some_and(|scene| scene.key == key) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        world.step_scenes();
    };

    let mut quiet = build_scene_world(&game, "quiet").unwrap();
    begin_session(&mut quiet, &bundle, "quiet");
    assert!(quiet.active_features().is_empty());
    assert!(
        bars(&quiet).is_empty(),
        "off, the copy is not in the game: {:?}",
        bars(&quiet)
    );

    let mut world = build_scene_world(&game, "lobby").unwrap();
    begin_session(&mut world, &bundle, "lobby");
    let on = ["Client.Features.@me.kit.hud.Bar: print('mine')"];
    assert_eq!(bars(&world), on, "on, the copy runs in the package's place");
    change(&mut world, "quiet");
    assert!(world.active_features().is_empty());
    assert!(bars(&world).is_empty(), "{:?}", bars(&world));
    change(&mut world, "lobby");
    assert_eq!(world.active_features(), ["@me/kit:hud"]);
    assert_eq!(bars(&world), on, "on again, the copy is back");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn named_scene_root_reads_from_bundle() {
    use crate::scene::live::SceneSource;
    let root = scratch("named-root");
    sample_game(&root);
    write(
        &root.join("scenes/props/Crate.json"),
        r#"{ "class": "Object", "name": "WoodenCrate", "children": [ { "class": "Object", "name": "Lid" } ] }"#,
    );
    write(
        &root.join("scenes/hall/scene.json"),
        r#"{ "class": "Folder", "name": "GreatHall" }"#,
    );
    write(&root.join("scenes/hall/Tables.json"), FOLDER);
    let bundle = load_bundle(&pack_game(&root).unwrap()).unwrap();
    let scenes = BundleScenes::new(&bundle);
    for (key, child) in [("props/Crate", "Lid"), ("hall", "Tables")] {
        let template = scenes
            .read(key)
            .unwrap_or_else(|error| panic!("{key}: {error}"));
        assert!(
            template
                .arena
                .children(template.root)
                .into_iter()
                .any(|id| {
                    template
                        .arena
                        .get(id)
                        .is_some_and(|node| node.name == child)
                }),
            "{key} keeps {child}"
        );
    }
    std::fs::remove_dir_all(root).unwrap();
}
