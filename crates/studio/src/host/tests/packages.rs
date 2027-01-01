use std::time::Duration;

use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

fn open_packages(probe: &mut ShellProbe, tree: &Value) -> bool {
    probe.press(&format!("Twisty_{}", tree["root"]), 6)
}

#[test]
fn packages_root_reads_opens_and_chooses_rows() {
    super::tasks::run_feature_spec(include_str!("packages_feature.astra"), "packages_feature");
}

fn marked(probe: &ShellProbe, row: &str, mark: &str) -> bool {
    let (Some(row), Some(mark)) = (probe.rect(row), probe.rect(mark)) else {
        return false;
    };
    let middle = mark[1] + mark[3] / 2.0;
    middle >= row[1] && middle <= row[1] + row[3]
}

fn character_project(tag: &str) -> StudioProject {
    let project = scratch_project(tag);
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    let text = std::fs::read_to_string(root.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    let version = manifest["packages"]["@asterune/character"].clone();
    manifest["packages"]["@asterune/character"] =
        json!({ "version": version, "off": ["Client/CharacterSounds"] });
    std::fs::write(
        root.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    crate::host::packages::package_action(
        &root,
        "eject",
        "",
        "@asterune/character/Client/Animate.client.astra",
    )
    .unwrap();
    drop(project);
    StudioProject::open(root).unwrap()
}

fn spawn_points(host: &StudioHost) -> Vec<u64> {
    let project = host.project.borrow();
    let arena = project.document().arena();
    let Some(key) = arena.component_key("SpawnPoint") else {
        return Vec::new();
    };
    arena
        .iter()
        .filter(|node| arena.has_component(node.id, key))
        .map(|node| node.id)
        .collect()
}

#[test]
fn package_components_list_by_name() {
    let mut project = character_project("package-components");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .unwrap();
    project.document_mut().set_selection([part]);
    let host = StudioHost::new(project);
    let offered = host.invoke("document.insertable", &json!({})).unwrap();
    let from_package: Vec<&str> = offered["components"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["folder"] == "@asterune/character")
        .filter_map(|row| row["name"].as_str())
        .collect();
    assert_eq!(
        from_package,
        ["FirstPersonBody", "KillVolume", "SpawnPoint"]
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "addComponent", "name": "SpawnPoint" } }),
    )
    .unwrap();
    assert_eq!(spawn_points(&host), [part]);
    let saved = host.project.borrow().document().to_astx().unwrap();
    let saved = asterune_game_core::serialize::load_astx(&saved).unwrap();
    assert!(
        saved.definition_of("SpawnPoint").is_none(),
        "the scene does not hold the package's definition"
    );
}

#[test]
fn ribbon_spawn_point_needs_character_package() {
    let _process = asterune_engine::GpuLease::acquire();
    for (project, made) in [
        (scratch_project("spawn-without"), 0),
        (character_project("spawn-with"), 1),
    ] {
        let host = StudioHost::new(project);
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
        assert!(probe.press("Tab_Model", 20));
        let before = host.project.borrow().document().arena().len();
        probe.press("Ribbon_spawn", 6);
        assert_eq!(
            host.project.borrow().document().arena().len(),
            before + made
        );
        let points = spawn_points(&host);
        assert_eq!(points.len(), made);
        for id in points {
            let project = host.project.borrow();
            let arena = project.document().arena();
            assert_eq!(arena.get(id).unwrap().name, "SpawnPoint");
            let object = arena.object(id).unwrap();
            assert_eq!(object.size().to_array(), [4.0, 0.2, 4.0]);
            assert!(object.body.is_none(), "it stays put");
        }
    }
}

#[test]
fn package_page_lists_and_adds_dependencies() {
    let host = StudioHost::new(character_project("packages-window"));
    let game = host.project.borrow().root().to_path_buf();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    assert!(probe.press("Tab_Plugins", 6));
    assert!(probe.press("Ribbon_plugins-manager", 10));
    assert!(
        probe.holds("StudioSettings") && probe.holds("PluginsAdd"),
        "Settings opens on Plugins"
    );
    assert!(probe.press("Window_project", 6));
    assert!(probe.press("Rail_packages", 6));
    assert!(probe.holds("PackagesAdd") && probe.holds("PackagesCheck"));
    assert!(
        probe.holds("PackageRow_@asterune/saves"),
        "the engine's packages are offered"
    );
    assert!(probe.press("PackageRow_@asterune/character", 6));
    assert!(
        probe.holds("Setting_changed.Client/Animate"),
        "the copy is among what the project changed"
    );
    assert!(
        probe.holds("Setting_off.Client/CharacterSounds"),
        "and the piece turned off"
    );
    assert!(probe.holds("PackageUpdate") && probe.holds("PackageRemove"));
    assert!(probe.press("PageCrumb", 6), "back to the list");
    assert!(probe.press("PackageRow_@asterune/saves", 6));
    assert!(probe.press("PackageAdd", 10));
    assert!(
        probe.holds("SheetApply"),
        "read first: the sheet waits for a yes"
    );
    let unchanged: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert!(
        unchanged["packages"].get("@asterune/saves").is_none(),
        "nothing written yet"
    );
    assert!(probe.press("SheetApply", 10));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert!(
        manifest["packages"].get("@asterune/saves").is_some(),
        "added: {manifest}"
    );
    probe.step(4);
    assert!(probe.holds("PackagesAdd"), "the list, once added");
    assert!(
        probe.press("PackageRow_@asterune/saves", 6),
        "it is among the project's now"
    );
    assert!(probe.press("PackageRemove", 10));
    assert!(
        probe.holds("Section_unused"),
        "the Remove sheet says nothing uses it"
    );
    assert!(probe.press("SheetApply", 10));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert!(
        manifest["packages"].get("@asterune/saves").is_none(),
        "removed: {manifest}"
    );
    probe.key("Escape", false, false, 6);
    assert!(!probe.holds("StudioSettings"), "Escape closes it");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn package_changes_preview_before_write() {
    let project = scratch_project("packages-sheets");
    let game = project.root().to_path_buf();
    drop(project);
    let kit = game.parent().unwrap().join("packages-sheets-kit");
    let version = |version: &str, more: Value| {
        let mut manifest = json!({ "name": "@me/kit", "version": version, "asterune": "*" });
        manifest
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        std::fs::write(kit.join("package.json"), manifest.to_string()).unwrap();
    };
    std::fs::create_dir_all(kit.join("Shared")).unwrap();
    std::fs::write(kit.join("Shared/Thing.astra"), "return 1\n").unwrap();
    version("1.0.0", json!({}));
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({ "@me/kit": { "path": "../packages-sheets-kit" } });
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&game, None).unwrap();
    std::fs::create_dir_all(game.join("Shared")).unwrap();
    std::fs::write(
        game.join("Shared/Uses.astra"),
        "return require(\"@me/kit\")\n",
    )
    .unwrap();
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());
    let tree = || host.invoke("packages.tree", &Value::Null).unwrap();
    let locked = || {
        asterune_game_core::packages::Lock::read(&game)
            .unwrap()
            .unwrap()
            .packages[0]
            .version
            .to_string()
    };

    assert_eq!(tree()["checked"], json!(false), "never checked");
    host.invoke("packages.checkUpdates", &json!({})).unwrap();
    assert_eq!(
        (
            tree()["checked"].clone(),
            tree()["packages"][0]["update"].clone()
        ),
        (json!(true), Value::Null)
    );

    version("1.1.0", json!({ "permissions": ["http"] }));
    std::fs::write(
        kit.join("CHANGELOG.md"),
        "## 1.1.0\n\n- Faster.\n\n## 1.0.0\n\n- First.\n",
    )
    .unwrap();
    host.invoke("packages.checkUpdates", &json!({})).unwrap();
    assert_eq!(
        tree()["packages"][0]["update"],
        json!({ "version": "1.1.0", "inRange": true })
    );
    host.invoke(
        "packages.preview",
        &json!({ "action": "update", "name": "@me/kit" }),
    )
    .unwrap();
    let sheet = tree()["sheet"].clone();
    assert_eq!(sheet["kind"], "update", "{sheet}");
    let change = &sheet["changes"][0];
    assert_eq!(
        (change["from"].as_str(), change["to"].as_str()),
        (Some("1.0.0"), Some("1.1.0"))
    );
    assert!(
        change["changelog"].as_str().unwrap().contains("Faster")
            && !change["changelog"].as_str().unwrap().contains("First")
    );
    assert_eq!(change["newPermissions"], json!(["http"]));
    assert_eq!(locked(), "1.0.0", "nothing written while it is shown");
    let applied = host.invoke("packages.apply", &json!({})).unwrap();
    assert_eq!(
        applied["acted"]["message"], "Updated @me/kit to 1.1.0",
        "{applied}"
    );
    assert_eq!(locked(), "1.1.0");
    assert_eq!(
        (tree()["sheet"].clone(), tree()["checked"].clone()),
        (Value::Null, json!(false)),
        "the sheet goes; a new lock is unchecked"
    );

    host.invoke(
        "packages.preview",
        &json!({ "action": "remove", "name": "@me/kit" }),
    )
    .unwrap();
    let sheet = tree()["sheet"].clone();
    assert_eq!(
        sheet["uses"],
        json!([{ "file": "Shared/Uses.astra", "line": 1, "how": "require" }]),
        "{sheet}"
    );
    host.invoke("packages.dismiss", &Value::Null).unwrap();
    assert!(tree()["sheet"].is_null());
    assert!(
        host.invoke("packages.apply", &json!({})).is_err(),
        "nothing to apply"
    );

    host.invoke(
        "packages.offer",
        &json!({ "kind": "folder", "path": "../nowhere" }),
    )
    .unwrap();
    assert_eq!(tree()["sheet"]["kind"], "failed");
    let native = game.parent().unwrap().join("packages-sheets-native");
    std::fs::create_dir_all(&native).unwrap();
    std::fs::write(
        native.join("package.json"),
        json!({ "name": "@me/native", "version": "1.0.0", "asterune": "*", "languages": ["rust"] })
            .to_string(),
    )
    .unwrap();
    host.invoke(
        "packages.offer",
        &json!({ "kind": "folder", "path": "../packages-sheets-native" }),
    )
    .unwrap();
    let offered = tree()["sheet"]["offered"].clone();
    assert!(
        offered["refused"].as_str().unwrap().contains("only Rust"),
        "{offered}"
    );
    assert!(
        host.invoke("packages.apply", &json!({})).is_err(),
        "a refused package is not added"
    );
    host.invoke(
        "packages.offer",
        &json!({ "kind": "engine", "name": "@asterune/saves" }),
    )
    .unwrap();
    assert_eq!(tree()["sheet"]["offered"]["refused"], Value::Null);
    host.invoke("packages.apply", &json!({})).unwrap();
    assert!(
        tree()["packages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|package| package["name"] == "@asterune/saves")
    );

    let made = host
        .invoke("packages.create", &json!({ "name": "@me/tools", "description": "Tools", "roles": ["runtime", "editor"], "languages": ["astra"] }))
        .unwrap();
    assert_eq!(
        made["message"], "Created @me/tools in packages/me/tools",
        "{made}"
    );
    assert!(
        game.join("packages/me/tools/editor").is_dir(),
        "the plugin's scaffold"
    );
    assert!(game.join("packages/me/tools/Shared/init.astra").is_file());
    let tools = tree()["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "@me/tools")
        .cloned()
        .unwrap();
    assert_eq!(
        (tools["roles"].clone(), tools["editable"].clone()),
        (json!(["runtime", "editor"]), json!(true))
    );
}

#[test]
fn folder_package_supports_code_move_and_publish() {
    let project = scratch_project("packages-make");
    let game = project.root().to_path_buf();
    drop(project);
    for (path, text) in [
        (
            "Shared/Combat/init.astra",
            "local Util = require(\"./Util\")\nreturn {}\n",
        ),
        ("Shared/Util.astra", "return {}\n"),
        (
            "Server/Main.server.astra",
            "local Combat = require(\"@shared/Combat\")\nlocal Old = require(game.Shared.Combat)\n",
        ),
    ] {
        std::fs::create_dir_all(game.join(path).parent().unwrap()).unwrap();
        std::fs::write(game.join(path), text).unwrap();
    }
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());
    let named = |name: &str| {
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .find(|node| node.name == name)
            .map(|node| node.id)
            .unwrap()
    };
    host.invoke("document.select", &json!({ "ids": [named("Combat")] }))
        .unwrap();
    assert_eq!(
        host.invoke("document.subject", &Value::Null).unwrap()["code"],
        json!(["Shared/Combat"])
    );
    host.invoke(
        "document.select",
        &json!({ "ids": [named("Combat"), named("Main")] }),
    )
    .unwrap();
    assert_eq!(
        host.invoke("document.subject", &Value::Null).unwrap()["code"],
        json!(["Server/Main", "Shared/Combat"])
    );

    host.invoke(
        "packages.planMake",
        &json!({ "name": "@me/combat", "scenes": [], "code": ["Shared/Combat"] }),
    )
    .unwrap();
    let sheet = host.invoke("packages.tree", &Value::Null).unwrap()["sheet"].clone();
    assert_eq!(sheet["kind"], "make", "{sheet}");
    assert_eq!(
        sheet["moves"],
        json!([{ "from": "Shared/Combat", "to": "packages/me/combat/Shared/Combat" }])
    );
    let rewrites: Vec<(String, String)> = sheet["requires"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rewrite| {
            (
                rewrite["from"].as_str().unwrap().to_owned(),
                rewrite["to"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert!(
        rewrites.contains(&("@shared/Combat".into(), "@me/combat/Combat".into())),
        "{rewrites:?}"
    );
    assert!(
        rewrites.contains(&("./Util".into(), "@shared/Util".into())),
        "{rewrites:?}"
    );
    assert_eq!(sheet["byHand"][0]["file"], "Server/Main.server.astra");
    assert!(
        game.join("Shared/Combat/init.astra").is_file(),
        "nothing moved yet"
    );

    let main = named("Main");
    host.project
        .borrow_mut()
        .document_mut()
        .rename(main, "Main2")
        .unwrap();
    assert!(
        host.invoke("packages.apply", &json!({}))
            .unwrap_err()
            .to_string()
            .contains("Save before moving")
    );
    host.project
        .borrow_mut()
        .document_mut()
        .rename(main, "Main")
        .unwrap();
    host.project.borrow_mut().save().unwrap();
    let shown = host.invoke("packages.tree", &Value::Null).unwrap()["sheet"]["moves"].clone();
    let applied = match host.invoke("packages.apply", &json!({})) {
        Ok(applied) => applied,
        Err(error) => {
            assert!(
                error
                    .to_string()
                    .contains("Review the updated list before moving them"),
                "{error}"
            );
            assert_ne!(
                host.invoke("packages.tree", &Value::Null).unwrap()["sheet"]["moves"],
                shown
            );
            host.invoke("packages.apply", &json!({})).unwrap()
        }
    };
    assert_eq!(
        applied["acted"]["message"], "Created @me/combat in packages/me/combat and moved 2 items",
        "{applied}"
    );
    let left: Vec<_> = std::fs::read_dir(game.join("Shared"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("Combat"))
        .collect();
    assert!(
        left.is_empty(),
        "the script moves with its sidecar: {left:?}"
    );
    assert_eq!(
        applied["acted"]["report"].as_array().unwrap().len(),
        1,
        "the require by place is said"
    );
    assert!(
        game.join("packages/me/combat/Shared/Combat/init.astra")
            .is_file()
            || game
                .join("packages/me/combat/Shared/Combat.astra")
                .is_file()
    );
    assert!(
        std::fs::read_to_string(game.join("Server/Main.server.astra"))
            .unwrap()
            .contains("require(\"@me/combat/Combat\")")
    );
    let project = host.project.borrow();
    let arena = project.document().arena();
    assert!(
        !arena.iter().any(|node| node.name == "Combat"
            && node
                .parent
                .and_then(|parent| arena.get(parent))
                .is_some_and(|parent| parent.name == "Shared")),
        "the place no longer holds it"
    );
    drop(project);

    host.invoke(
        "packages.preview",
        &json!({ "action": "publish", "name": "@me/combat" }),
    )
    .unwrap();
    let sheet = host.invoke("packages.tree", &Value::Null).unwrap()["sheet"].clone();
    assert_eq!(
        (sheet["kind"].as_str(), sheet["tag"].as_str()),
        (Some("publish"), Some("v0.1.0")),
        "{sheet}"
    );
    assert!(
        sheet["refused"]
            .as_str()
            .unwrap()
            .contains("git repository"),
        "{sheet}"
    );
    assert!(
        host.invoke("packages.apply", &json!({})).is_err(),
        "nothing to apply while refused"
    );
    let kit = game.join("packages/me/combat");
    let git = |args: &[&str]| {
        let status = std::process::Command::new("git")
            .arg("-C")
            .arg(&kit)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    git(&["config", "user.name", "t"]);
    git(&["config", "user.email", "t@example.com"]);
    host.invoke(
        "packages.preview",
        &json!({ "action": "publish", "name": "@me/combat" }),
    )
    .unwrap();
    assert_eq!(
        host.invoke("packages.tree", &Value::Null).unwrap()["sheet"]["refused"],
        Value::Null
    );
    let published = host.invoke("packages.apply", &json!({})).unwrap();
    assert!(
        published["acted"]["message"]
            .as_str()
            .unwrap()
            .contains("v0.1.0"),
        "{published}"
    );
    let tags = std::process::Command::new("git")
        .arg("-C")
        .arg(&kit)
        .args(["tag", "--list"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&tags.stdout).trim(), "v0.1.0");
}

fn conflict_project(tag: &str) -> StudioProject {
    let project = scratch_project(tag);
    let game = project.root().to_path_buf();
    drop(project);
    let folder = |name: &str, feature: &str, description: &str| {
        let kit = game.parent().unwrap().join(format!("{tag}-{name}"));
        std::fs::create_dir_all(kit.join("Client")).unwrap();
        std::fs::write(
            kit.join("package.json"),
            json!({ "name": format!("@me/{name}"), "version": "1.0.0", "asterune": "*",
                    "features": { feature: { "description": description, "slots": ["controls"] } } })
            .to_string(),
        )
        .unwrap();
        std::fs::write(kit.join("Client/Input.client.astra"), "-- input\n").unwrap();
        format!("../{tag}-{name}")
    };
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({
        "@me/kit": { "path": folder("kit", "walk", "Walks the player with WASD"), "off": ["Client/Gone"] },
        "@me/other": { "path": folder("other", "drive", "Drives a vehicle") },
    });
    manifest["features"] = json!(["@me/kit:walk", "@me/other:drive"]);
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&game, None).unwrap();
    StudioProject::open(game).unwrap()
}

#[test]
fn feature_toggle_resolves_root_conflict() {
    let host = StudioHost::new(conflict_project("packages-notes-ui"));
    let game = host.project.borrow().root().to_path_buf();
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    assert!(open_packages(&mut probe, &tree));
    assert!(
        probe.holds("PackagesNote_feature"),
        "the conflict is a note under the root"
    );
    assert!(
        probe.holds("PackagesNote_stale-off"),
        "so is the piece gone"
    );
    let kit = tree["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "@me/kit")
        .unwrap();
    assert!(probe.press(&format!("Twisty_{}", kit["id"]), 6));
    assert!(probe.press(&format!("Twisty_{}", kit["groups"]["features"]), 6));
    std::thread::sleep(Duration::from_millis(450));
    assert!(probe.press("PackageFeature_@me/kit:walk", 6));
    let state = probe.text_under("PackageFeature_@me/kit:walk").join(" | ");
    assert!(
        state.contains("off"),
        "a feature that lost its slot is off: {state}"
    );
    assert!(
        probe.holds("Property_On for the project"),
        "the card has its switch"
    );
    assert!(probe.press_within("Property_On for the project", "Value", 8));
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["features"], json!(["@me/other:drive"]));
    probe.step(4);
    assert!(!probe.holds("PackagesNote_feature"), "the conflict is gone");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn explorer_lists_package_overrides() {
    let host = StudioHost::new(character_project("packages-root"));
    let client_node = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "Client")
        .expect("Client holds the copy");
    assert_eq!(
        client_node["children"], 0,
        "Client shows nothing of the copies"
    );
    let client = client_node["id"].as_u64().unwrap();
    assert!(
        children(&host, Some(client))
            .iter()
            .all(|node| node["name"] != "Packages"),
        "the copies are not the project's own code"
    );
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let character = &tree["packages"][0];
    assert_eq!(character["name"], "@asterune/character");
    let animate = character["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "Client/Animate")
        .expect("Animate is the package's");
    let copy = animate["copy"]
        .as_u64()
        .expect("the project keeps a copy of Animate");

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    assert!(
        probe.rect("PackagesRoot").is_some(),
        "the Packages root is in the Explorer"
    );
    assert!(
        !probe.holds("Package_@asterune/character"),
        "closed until it is opened"
    );
    assert!(open_packages(&mut probe, &tree));
    let package = character["id"].as_u64().unwrap();
    assert!(
        probe.press(&format!("Twisty_{package}"), 6),
        "the package opens"
    );
    let row = |path: &str| {
        character["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|file| file["path"] == path)
            .and_then(|file| file["id"].as_u64())
            .unwrap()
    };
    let client_row = row("Client");
    assert!(
        probe.press(&format!("Twisty_{client_row}"), 6),
        "its Client opens"
    );
    assert!(
        probe
            .rect("PackageFile_@asterune/character/Client/Animate")
            .is_some()
    );
    assert!(
        marked(
            &probe,
            "PackageFile_@asterune/character/Client/Animate",
            "RowChanged"
        ),
        "the copy is marked changed"
    );
    assert!(
        marked(
            &probe,
            "PackageFile_@asterune/character/Client/CharacterSounds",
            "RowOff"
        ),
        "a script turned off is marked off"
    );
    assert!(probe.press("PackageFile_@asterune/character/Client/Animate", 6));
    let project = host.project.borrow();
    assert_eq!(
        project.document().selection().collect::<Vec<_>>(),
        vec![copy],
        "the copy is chosen"
    );
    drop(project);
    std::thread::sleep(Duration::from_millis(450));
    assert!(probe.press("Package_@asterune/character", 6));
    let card = probe.text_under("PropertiesPanel").join(" | ");
    assert!(
        card.contains("This project") && card.contains("Client/Animate"),
        "{card}"
    );
    assert!(
        host.project
            .borrow()
            .document()
            .selection()
            .next()
            .is_none(),
        "a package row is chosen alone"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn file_of<'a>(tree: &'a Value, name: &str, path: &str) -> &'a Value {
    tree["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == name)
        .and_then(|package| {
            package["files"]
                .as_array()
                .unwrap()
                .iter()
                .find(|file| file["path"] == path)
        })
        .unwrap_or_else(|| panic!("{name} has {path}"))
}

#[test]
fn package_script_supports_copy_compare_revert_and_disable() {
    let project = scratch_project("packages-scripts");
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    drop(project);
    let host = StudioHost::new(StudioProject::open(root.clone()).unwrap());
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let init = file_of(&tree, "@asterune/character", "Shared/init");
    assert_eq!(
        init["file"], "Shared/init.astra",
        "a root's init is a module under it"
    );
    assert_eq!(
        file_of(&tree, "@asterune/character", "Shared")["file"],
        Value::Null,
        "the root is no script"
    );

    let animate = file_of(&tree, "@asterune/character", "Client/Animate")["id"]
        .as_u64()
        .unwrap();
    let source = host
        .invoke("document.source", &json!({ "id": animate }))
        .unwrap();
    assert_eq!(source["readOnly"], true, "{source}");
    assert_eq!(
        source["path"],
        "@asterune/character/Client/Animate.client.astra"
    );
    let text = source["source"].as_str().unwrap().to_owned();
    assert!(!text.is_empty());
    let refused = host
        .invoke("code.save", &json!({ "id": animate, "text": "--" }))
        .unwrap_err();
    assert!(
        refused.message.contains("edit a local copy"),
        "{}",
        refused.message
    );

    let copy = host
        .invoke("packages.copy", &json!({ "id": animate }))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert_eq!(
        file_of(&tree, "@asterune/character", "Client/Animate")["copy"],
        copy
    );
    let copied = host
        .invoke("document.source", &json!({ "id": copy }))
        .unwrap();
    assert_eq!(
        copied["source"].as_str(),
        Some(text.as_str()),
        "the copy starts as the package's"
    );
    assert!(
        host.invoke("packages.compare", &json!({ "id": copy }))
            .unwrap()["diff"]
            == "",
        "the same at first"
    );
    host.invoke("document.command", &json!({ "command": { "command": "setProperty", "id": copy, "name": "Source", "value": format!("{text}-- mine\n") } }))
        .unwrap();
    let compared = host
        .invoke("packages.compare", &json!({ "id": animate }))
        .unwrap();
    assert!(
        compared["diff"].as_str().unwrap().contains("+-- mine"),
        "the unsaved copy is compared: {compared}"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .unwrap();
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert_eq!(
        file_of(&tree, "@asterune/character", "Client/Animate")["copy"],
        Value::Null,
        "undo takes the copy away"
    );
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "redo" } }),
    )
    .unwrap();
    host.invoke("project.save", &Value::Null).unwrap();
    let on_disk = root.join("Client/Packages/@asterune/character/Animate.client.astra");
    assert_eq!(
        std::fs::read_to_string(&on_disk).unwrap(),
        text,
        "Save writes the copy where eject would"
    );

    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let copy = file_of(&tree, "@asterune/character", "Client/Animate")["copy"]
        .as_u64()
        .unwrap();
    assert_eq!(
        host.invoke("packages.revert", &json!({ "id": copy }))
            .unwrap()["id"],
        animate
    );
    let client = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "Client")
        .unwrap();
    assert!(
        children(&host, client["id"].as_u64())
            .iter()
            .all(|node| node["name"] != "Packages"),
        "the copies' folder goes with its last copy"
    );
    assert!(
        host.invoke("packages.compare", &json!({ "id": animate }))
            .unwrap_err()
            .message
            .contains("No project copy of")
    );

    let sounds = file_of(&tree, "@asterune/character", "Client/CharacterSounds")["id"]
        .as_u64()
        .unwrap();
    host.invoke("packages.setOff", &json!({ "id": sounds, "off": true }))
        .unwrap();
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("asterune.json")).unwrap())
            .unwrap();
    assert_eq!(
        manifest["packages"]["@asterune/character"]["off"],
        json!(["Client/CharacterSounds"])
    );
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert_eq!(
        file_of(&tree, "@asterune/character", "Client/CharacterSounds")["off"],
        true
    );
    host.invoke("packages.setOff", &json!({ "id": sounds, "off": false }))
        .unwrap();
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("asterune.json")).unwrap())
            .unwrap();
    assert!(
        manifest["packages"]["@asterune/character"].is_string(),
        "nothing off is a version again: {manifest}"
    );
}

#[test]
fn folder_package_script_edits_in_place() {
    let project = scratch_project("packages-folder");
    let game = project.root().to_path_buf();
    drop(project);
    let kit = game.parent().unwrap().join("packages-folder-kit");
    std::fs::create_dir_all(kit.join("Shared")).unwrap();
    std::fs::write(
        kit.join("package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*" }"#,
    )
    .unwrap();
    std::fs::write(kit.join("Shared/Thing.astra"), "return 1\n").unwrap();
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({ "@me/kit": { "path": "../packages-folder-kit" } });
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&game, None).unwrap();
    let host = StudioHost::new(StudioProject::open(game).unwrap());
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let thing = file_of(&tree, "@me/kit", "Shared/Thing")["id"]
        .as_u64()
        .unwrap();
    let source = host
        .invoke("document.source", &json!({ "id": thing }))
        .unwrap();
    assert_eq!(source["readOnly"], false, "{source}");
    host.invoke("code.save", &json!({ "id": thing, "text": "return 2\n" }))
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(kit.join("Shared/Thing.astra")).unwrap(),
        "return 2\n"
    );
}

#[test]
fn package_script_copy_opens_for_editing() {
    let project = scratch_project("packages-editor");
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    drop(project);
    let host = StudioHost::new(StudioProject::open(root).unwrap());
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    let package = tree["packages"][0]["id"].as_u64().unwrap();
    let client = file_of(&tree, "@asterune/character", "Client")["id"]
        .as_u64()
        .unwrap();
    assert!(open_packages(&mut probe, &tree));
    assert!(probe.press(&format!("Twisty_{package}"), 6));
    assert!(probe.press(&format!("Twisty_{client}"), 6));
    let row = "PackageFile_@asterune/character/Client/Animate";
    assert!(probe.press(row, 2));
    assert!(probe.press(row, 8), "a double-click opens it");
    assert!(
        probe.holds("CodeSurface"),
        "the script is open in the editor"
    );
    let bar = probe.content("EditorPackageLabel").unwrap_or_default();
    assert!(
        bar.contains("@asterune/character"),
        "the bar says whose it is: {bar}"
    );
    let crumbs = probe.text_under("EditorBreadcrumbs").join(" › ");
    assert!(
        crumbs.contains("@asterune/character") && crumbs.contains("Animate"),
        "{crumbs}"
    );
    assert!(
        probe.press("EditorPackage_packages.editCopy", 8),
        "Edit a copy is on the bar"
    );
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let copy = file_of(&tree, "@asterune/character", "Client/Animate")["copy"]
        .as_u64()
        .expect("the copy is made");
    probe.step(6);
    assert!(
        probe.holds("EditorPackage_packages.revert"),
        "the copy's bar offers Revert"
    );
    let source = host
        .invoke("document.source", &json!({ "id": copy }))
        .unwrap();
    assert_ne!(
        source["readOnly"], true,
        "the copy is the project's to edit"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn open_scene(host: &StudioHost, key: &str) {
    host.invoke("project.openScene", &json!({ "key": key }))
        .unwrap();
    let started = std::time::Instant::now();
    while host.loading.borrow().is_some() {
        assert!(started.elapsed() < Duration::from_secs(30), "{key} loads");
        host.pump_load();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        host.project.borrow().scene_key(),
        Some(key),
        "{key} is open"
    );
}

#[test]
fn read_only_package_scene_copies_into_project() {
    let project = scratch_project("packages-scenes");
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    drop(project);
    let host = StudioHost::new(StudioProject::open(root.clone()).unwrap());

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insertScene", "key": "@asterune/character:Body" } }),
    )
    .unwrap();
    host.invoke("project.save", &Value::Null).unwrap();
    let start = host.project.borrow().scene_key().unwrap().to_owned();

    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert_eq!(tree["open"], Value::Null);
    let body = tree["packages"][0]["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|scene| scene["key"] == "Body")
        .and_then(|scene| scene["id"].as_u64())
        .unwrap();
    open_scene(&host, "@asterune/character:Body");
    let place = host
        .project
        .borrow()
        .package_scene()
        .cloned()
        .expect("a package's scene");
    assert!(!place.editable && place.scene == "Body" && place.name == "@asterune/character");
    assert_eq!(
        host.invoke("packages.tree", &Value::Null).unwrap()["open"],
        body,
        "the tree says which is open"
    );
    let world = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .unwrap();
    let first = children(&host, world["id"].as_u64())[0]["id"]
        .as_u64()
        .unwrap();
    let refused = host
        .invoke("document.command", &json!({ "command": { "command": "setProperty", "id": first, "name": "Name", "value": "Mine" } }))
        .unwrap_err();
    assert!(refused.message.contains("read-only"), "{}", refused.message);
    host.invoke("project.save", &Value::Null).unwrap();
    assert!(
        !root.join("scenes/Body.json").exists(),
        "a save writes nothing of it"
    );

    let copied = host
        .invoke("packages.copyScene", &json!({ "id": body }))
        .unwrap();
    assert_eq!(copied["key"], "Body");
    assert!(
        root.join("scenes/Body.json").is_file() || root.join("scenes/Body/scene.json").is_file()
    );
    let scene_file = std::fs::read_dir(root.join("scenes"))
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .find(|path| path.file_stem().is_some_and(|stem| stem == start.as_str()))
        .unwrap();
    let text = if scene_file.is_dir() {
        std::fs::read_to_string(scene_file.join("scene.json")).unwrap()
    } else {
        std::fs::read_to_string(&scene_file).unwrap()
    };
    assert!(
        !text.contains("@asterune/character:Body"),
        "the place's instance names the copy: {text}"
    );
    open_scene(&host, "Body");
    assert!(host.project.borrow().package_scene().is_none());
    host.invoke("document.command", &json!({ "command": { "command": "setProperty", "id": first, "name": "Name", "value": "Mine" } }))
        .expect("the project's copy is the project's to edit");
}

#[test]
fn folder_package_scene_saves_in_place() {
    let project = scratch_project("packages-folder-scene");
    let game = project.root().to_path_buf();
    drop(project);
    let kit = game.parent().unwrap().join("packages-folder-scene-kit");
    std::fs::create_dir_all(kit.join("scenes")).unwrap();
    std::fs::write(
        kit.join("package.json"),
        r#"{ "name": "@me/kit", "version": "1.0.0", "asterune": "*" }"#,
    )
    .unwrap();
    std::fs::write(
        kit.join("scenes/Pit.json"),
        r#"{ "class": "Object", "name": "Pit", "properties": { "Position": [0, 0, 0] } }"#,
    )
    .unwrap();
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({ "@me/kit": { "path": "../packages-folder-scene-kit" } });
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&game, None).unwrap();
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());
    open_scene(&host, "@me/kit:Pit");
    assert!(
        host.project
            .borrow()
            .package_scene()
            .is_some_and(|place| place.editable)
    );
    let world = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .unwrap();
    let pit = children(&host, world["id"].as_u64())
        .into_iter()
        .find(|node| node["name"] == "Pit")
        .expect("the scene's root is in World");
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "setProperty", "id": pit["id"], "name": "Name", "value": "DeepPit" } }),
    )
    .unwrap();
    host.invoke("project.save", &Value::Null).unwrap();
    let saved = std::fs::read_to_string(kit.join("scenes/Pit.json")).unwrap();
    assert!(saved.contains("DeepPit"), "{saved}");
    assert!(
        !game.join("scenes/Pit.json").exists(),
        "nothing of it is written into the project"
    );
}

#[test]
fn package_scene_opens_under_viewport_bar() {
    let project = scratch_project("packages-scene-ui");
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    drop(project);
    let host = StudioHost::new(StudioProject::open(root).unwrap());
    let insertable = host.invoke("document.insertable", &json!({})).unwrap();
    assert!(
        insertable["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|scene| scene["key"] == "@asterune/character:Body"
                && scene["package"] == "@asterune/character"),
        "Insert offers the package's scenes: {}",
        insertable["scenes"]
    );
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    let character = &tree["packages"][0];
    assert!(open_packages(&mut probe, &tree));
    assert!(probe.press(&format!("Twisty_{}", character["id"]), 6));
    assert!(probe.press(&format!("Twisty_{}", character["groups"]["scenes"]), 6));
    let row = "PackageScene_@asterune/character:Body";
    assert!(probe.rect(row).is_some(), "the scene's row");
    std::thread::sleep(Duration::from_millis(450));
    assert!(probe.press(row, 2));
    assert!(probe.press(row, 2), "a double-click opens it");
    let started = std::time::Instant::now();
    while host.project.borrow().scene_key() != Some("@asterune/character:Body") {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the scene loads"
        );
        probe.step(2);
    }
    probe.step(8);
    assert!(probe.holds("PackageBanner"), "the viewport's bar is up");
    let bar = probe.text_under("PackageBanner").join(" | ");
    assert!(
        bar.contains("Body") && bar.contains("@asterune/character"),
        "the bar names it: {bar}"
    );
    assert!(
        probe.press("PackageBanner_packages.copyScene", 4),
        "Make a project copy is on the bar"
    );
    let started = std::time::Instant::now();
    while host.project.borrow().scene_key() != Some("Body") {
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the copy opens"
        );
        probe.step(2);
    }
    probe.step(8);
    assert!(
        !probe.holds("PackageBanner"),
        "the project's copy has no package bar"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn project_and_scene_feature_conflicts_report_diagnostics() {
    let project = scratch_project("packages-features");
    let game = project.root().to_path_buf();
    let place = project.scene_key().unwrap().to_owned();
    drop(project);
    let folder = |name: &str, feature: &str| {
        let kit = game
            .parent()
            .unwrap()
            .join(format!("packages-features-{name}"));
        std::fs::create_dir_all(&kit).unwrap();
        std::fs::write(
            kit.join("package.json"),
            json!({ "name": format!("@me/{name}"), "version": "1.0.0", "asterune": "*",
                    "features": { feature: { "description": "Drives", "slots": ["controls"] } } })
            .to_string(),
        )
        .unwrap();
        format!("../packages-features-{name}")
    };
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({
        "@me/kit": { "path": folder("kit", "walk") },
        "@me/other": { "path": folder("other", "drive") },
    });
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    asterune_game_core::packages::update_project(&game, None).unwrap();
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());
    let feature = |key: &str| -> Value {
        let tree = host.invoke("packages.tree", &Value::Null).unwrap();
        tree["packages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|package| package["features"].as_array().unwrap().clone())
            .find(|feature| feature["key"] == key)
            .unwrap()
    };
    let walk = feature("@me/kit:walk");
    assert_eq!(
        (
            walk["project"].clone(),
            walk["scene"].clone(),
            walk["on"].clone()
        ),
        (json!(false), json!(false), json!(false))
    );
    assert!(walk["reason"].as_str().is_some(), "an off feature says why");

    let switch = |key: &str, scope: &str, on: bool| {
        host.invoke(
            "packages.setFeature",
            &json!({ "key": key, "scope": scope, "on": on }),
        )
        .unwrap();
    };
    switch("@me/kit:walk", "project", true);
    switch("@me/other:drive", "project", true);
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    assert_eq!(
        manifest["features"],
        json!(["@me/kit:walk", "@me/other:drive"])
    );
    let walk = feature("@me/kit:walk");
    assert_eq!(walk["on"], false, "the later claim of the slot wins");
    assert!(
        walk["reason"].as_str().unwrap().contains("@me/other:drive"),
        "{walk}"
    );
    assert_eq!(feature("@me/other:drive")["on"], true);
    let problems = host.invoke("lang.problems", &json!({})).unwrap();
    let group = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["kind"] == "package")
        .expect("a package group in Problems");
    assert_eq!(group["script"], "@me/other");
    let text = group["problems"][0]["text"].as_str().unwrap();
    assert!(
        text.contains("@me/kit:walk")
            && text.contains("@me/other:drive")
            && text.contains("controls"),
        "{text}"
    );

    switch("@me/kit:walk", "scene", true);
    let walk = feature("@me/kit:walk");
    assert_eq!(
        (walk["scene"].clone(), walk["on"].clone()),
        (json!(true), json!(true))
    );
    let drive = feature("@me/other:drive");
    assert_eq!(drive["on"], false, "the scene's list leaves it out");
    let file = asterune_game_core::layout::scene_root_file(&game, &place);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        saved["about"]["features"],
        json!(["@me/kit:walk"]),
        "written at once"
    );
    let world = children(&host, None)
        .into_iter()
        .find(|node| node["name"] == "World")
        .unwrap();
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insert", "class": "Folder", "parent": world["id"] } }),
    )
    .unwrap();
    host.invoke("project.save", &Value::Null).unwrap();
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        saved["about"]["features"],
        json!(["@me/kit:walk"]),
        "a save keeps the scene's features"
    );
    switch("@me/kit:walk", "scene", false);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(
        saved
            .get("about")
            .is_none_or(|about| about.get("features").is_none()),
        "{saved}"
    );
    assert!(
        host.invoke(
            "packages.setFeature",
            &json!({ "key": "@me/none:x", "scope": "project", "on": true })
        )
        .is_err(),
        "a feature no package has is refused"
    );
}

#[test]
fn package_root_reports_stale_lock_fix_and_missing_piece() {
    let project = scratch_project("packages-status");
    let game = project.root().to_path_buf();
    drop(project);
    let kit = game.parent().unwrap().join("packages-status-kit");
    std::fs::create_dir_all(kit.join("Server")).unwrap();
    std::fs::write(
        kit.join("package.json"),
        json!({ "name": "@me/kit", "version": "1.0.0", "asterune": "*" }).to_string(),
    )
    .unwrap();
    std::fs::write(kit.join("Server/Here.server.astra"), "print('here')\n").unwrap();
    let text = std::fs::read_to_string(game.join("asterune.json")).unwrap();
    let mut manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["packages"] = json!({ "@me/kit": { "path": "../packages-status-kit" } });
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());

    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert_eq!(tree["status"]["kind"], "stale", "{tree}");
    assert_eq!(tree["status"]["fix"], "update");
    let problems = host.invoke("lang.problems", &json!({})).unwrap();
    let group = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["kind"] == "package")
        .unwrap();
    assert_eq!(group["errors"], 1);
    assert_eq!(group["problems"][0]["fixes"][0]["id"], "packages-update");

    let fixing = host
        .invoke("packages.fix", &json!({ "fix": "update" }))
        .unwrap();
    assert!(
        fixing.get("task").is_none_or(Value::is_null),
        "done at once without background"
    );
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert!(tree.get("status").is_none_or(Value::is_null), "{tree}");
    assert_eq!(tree["packages"][0]["name"], "@me/kit");

    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(game.join("asterune.json")).unwrap())
            .unwrap();
    manifest["packages"]["@me/kit"]["off"] = json!(["Server/Gone"]);
    std::fs::write(
        game.join("asterune.json"),
        serde_json::to_string_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    assert!(tree.get("status").is_none_or(Value::is_null), "{tree}");
    let notes = tree["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{tree}");
    assert_eq!(notes[0]["kind"], "stale-off");
    assert_eq!(notes[0]["package"], tree["packages"][0]["id"]);
    assert!(notes[0]["text"].as_str().unwrap().contains("Server/Gone"));
    let problems = host.invoke("lang.problems", &json!({})).unwrap();
    let group = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["kind"] == "package")
        .unwrap();
    assert_eq!(
        (group["script"].clone(), group["warnings"].clone()),
        (json!("@me/kit"), json!(1))
    );
}

#[test]
#[ignore]
fn packages_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the packages captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(character_project("packages-capture"));
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(
        &crate::shell_config("Studio test"),
        bridge,
        (1600, 900),
        120,
        true,
    )
    .expect("mount the Studio interface");
    let shoot = |probe: &mut ShellProbe, name: &str| {
        std::thread::sleep(Duration::from_millis(400));
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    let character = &tree["packages"][0];
    let package = character["id"].as_u64().unwrap();
    shoot(&mut probe, "packages-closed.png");
    show_panel(&host, &mut probe, "Assets");
    probe.step(20);
    shoot(&mut probe, "packages-assets-root.png");
    probe.press("LibraryFolder_Packages", 30);
    shoot(&mut probe, "packages-assets-folder.png");
    open_packages(&mut probe, &tree);
    probe.press(&format!("Twisty_{package}"), 6);
    let client = character["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "Client")
        .and_then(|file| file["id"].as_u64())
        .unwrap();
    probe.press(&format!("Twisty_{client}"), 6);
    let scenes = character["groups"]["scenes"].as_u64().unwrap();
    probe.press(&format!("Twisty_{scenes}"), 6);
    std::thread::sleep(Duration::from_millis(450));
    probe.press("Package_@asterune/character", 6);
    shoot(&mut probe, "packages-00-root.png");
    let row = "PackageFile_@asterune/character/Client/Camera";
    probe.press(row, 2);
    probe.press(row, 8);
    shoot(&mut probe, "packages-01-script.png");
    probe.press("PackageFile_@asterune/character/Client/Animate", 2);
    probe.press("PackageFile_@asterune/character/Client/Animate", 8);
    shoot(&mut probe, "packages-02-copy.png");
    let body = "PackageScene_@asterune/character:Body";
    std::thread::sleep(Duration::from_millis(450));
    probe.press(body, 2);
    probe.press(body, 2);
    let started = std::time::Instant::now();
    while host.project.borrow().scene_key() != Some("@asterune/character:Body")
        && started.elapsed() < Duration::from_secs(30)
    {
        probe.step(2);
    }
    probe.press("Tab_world", 8);
    shoot(&mut probe, "packages-03-scene.png");
}

#[test]
#[ignore]
fn packages_features_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the packages captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(conflict_project("packages-features-capture"));
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(
        &crate::shell_config("Studio test"),
        bridge,
        (1600, 900),
        120,
        true,
    )
    .expect("mount the Studio interface");
    let kit = tree["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "@me/kit")
        .unwrap();
    open_packages(&mut probe, &tree);
    probe.press(&format!("Twisty_{}", kit["id"]), 6);
    probe.press(&format!("Twisty_{}", kit["groups"]["features"]), 6);
    std::thread::sleep(Duration::from_millis(450));
    probe.press("PackageFeature_@me/kit:walk", 8);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        std::thread::sleep(Duration::from_millis(400));
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(Duration::from_millis(30));
        }
        probe.capture();
        let rgba = probe.rgba.take().expect("a capture");
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    shoot(&mut probe, "packages-04-features.png");
    probe.press("Tab_Plugins", 6);
    probe.press("Ribbon_plugins-manager", 10);
    shoot(&mut probe, "packages-05-plugins.png");
    probe.press("PluginsAdd", 6);
    shoot(&mut probe, "packages-05-plugins-add-menu.png");
    probe.press_key("Escape", false, false, false, None, 8);
    assert!(!probe.holds("MenuEntry_new"), "Escape closes the menu");
    assert!(probe.holds("StudioSettings"), "and leaves Settings open");
    probe.press("Window_project", 6);
    probe.press("Rail_packages", 6);
    shoot(&mut probe, "packages-06-list.png");
    probe.press("PackageRow_@me/kit", 6);
    shoot(&mut probe, "packages-06-package.png");
    probe.press("PageCrumb", 6);
    probe.press("PackagesAdd", 6);
    shoot(&mut probe, "packages-07-add.png");
    probe.press("Tab_addTab:git", 6);
    shoot(&mut probe, "packages-07-add-git.png");
    probe.press("Tab_addTab:new", 6);
    shoot(&mut probe, "packages-07-add-new.png");
    probe.press("AddClose", 6);
    let game = host.project.borrow().root().to_path_buf();
    let folder = game.parent().unwrap().join("packages-features-capture-kit");
    std::fs::write(
        folder.join("package.json"),
        json!({ "name": "@me/kit", "version": "1.1.0", "asterune": "*", "permissions": ["http"],
                "features": { "walk": { "description": "Walks the player with WASD", "slots": ["controls"] } } })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        folder.join("CHANGELOG.md"),
        "# Changelog\n\n## [1.1.0] - 2026-12-03\n\n- Walking eases in and out.\n- Sprint with Shift.\n\n## [1.0.0]\n\n- First.\n",
    )
    .unwrap();
    probe.press("PackagesCheck", 10);
    shoot(&mut probe, "packages-08-list-update-found.png");
    probe.press("PackageRow_@me/kit", 6);
    shoot(&mut probe, "packages-08-update-found.png");
    probe.press("PackageUpdate", 10);
    shoot(&mut probe, "packages-09-update-sheet.png");
    probe.press("SheetCancel", 6);
    probe.press("PageCrumb", 6);
    std::fs::create_dir_all(game.join("Shared")).unwrap();
    std::fs::write(
        game.join("Shared/Drive.astra"),
        "local Other = require(\"@me/other\")\nreturn Other\n",
    )
    .unwrap();
    probe.press("PackageRow_@me/other", 6);
    probe.press("PackageRemove", 10);
    shoot(&mut probe, "packages-10-remove-sheet.png");
    probe.press("SheetCancel", 6);
    for (path, text) in [
        (
            "Shared/Combat/init.astra",
            "local Util = require(\"./Util\")\nreturn {}\n",
        ),
        ("Shared/Combat/Weapons.astra", "return {}\n"),
        ("Shared/Util.astra", "return {}\n"),
        (
            "Server/Main.server.astra",
            "local Combat = require(\"@shared/Combat\")\nlocal Weapons = require(\"@shared/Combat/Weapons\")\nlocal Old = require(game.Shared.Combat)\n",
        ),
    ] {
        std::fs::create_dir_all(game.join(path).parent().unwrap()).unwrap();
        std::fs::write(game.join(path), text).unwrap();
    }
    host.invoke(
        "packages.planMake",
        &json!({ "name": "@me/combat", "scenes": [], "code": ["Shared/Combat"] }),
    )
    .unwrap();
    shoot(&mut probe, "packages-11-move-sheet.png");
    probe.press("SheetCancel", 6);
    probe.press("PageCrumb", 6);
    probe.press("PackageRow_@me/kit", 6);
    probe.press("PackagePublish", 10);
    shoot(&mut probe, "packages-12-publish-sheet.png");
}

#[test]
#[ignore = "a benchmark: prints the packages' timings"]
fn packages_perf_bench() {
    use std::time::Instant;
    let median = |mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        samples[samples.len() / 2]
    };
    let project = scratch_project("packages-bench");
    let game = project.root().to_path_buf();
    drop(project);
    let repo = game.parent().unwrap().join("packages-bench-big");
    let _ = std::fs::remove_dir_all(&repo);
    std::fs::create_dir_all(repo.join("Client")).unwrap();
    std::fs::write(
        repo.join("package.json"),
        json!({ "name": "@me/big", "version": "1.0.0", "asterune": "*" }).to_string(),
    )
    .unwrap();
    for index in 0..200 {
        std::fs::write(
            repo.join(format!("Client/Script{index:03}.client.astra")),
            format!("-- {index}\n"),
        )
        .unwrap();
    }
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(args)
                .env("GIT_AUTHOR_NAME", "t")
                .env("GIT_AUTHOR_EMAIL", "t@example.com")
                .env("GIT_COMMITTER_NAME", "t")
                .env("GIT_COMMITTER_EMAIL", "t@example.com")
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "first"]);
    git(&["tag", "v1.0.0"]);
    for name in [
        "@asterune/character",
        "@asterune/hud",
        "@asterune/saves",
        "@asterune/vr",
    ] {
        crate::host::packages::package_action(&game, "add", name, "").unwrap();
    }
    crate::host::packages::add_from(
        &game,
        Some(&format!("file://{}", repo.display())),
        None,
        None,
    )
    .unwrap();

    let opened = Instant::now();
    let host = StudioHost::new(StudioProject::open(game.clone()).unwrap());
    let open_ms = opened.elapsed().as_secs_f64() * 1000.0;
    let mut cold = Vec::new();
    let mut warm = Vec::new();
    for _ in 0..30 {
        host.packages_tree.borrow_mut().invalidate();
        let at = Instant::now();
        host.invoke("packages.tree", &Value::Null).unwrap();
        cold.push(at.elapsed().as_secs_f64() * 1000.0);
        let at = Instant::now();
        host.invoke("packages.tree", &Value::Null).unwrap();
        warm.push(at.elapsed().as_secs_f64() * 1000.0);
    }
    let tree = host.invoke("packages.tree", &Value::Null).unwrap();
    let big = tree["packages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|package| package["name"] == "@me/big")
        .unwrap()
        .clone();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    probe.step(30);
    let timed = |probe: &mut ShellProbe, act: &mut dyn FnMut(&mut ShellProbe)| {
        let at = Instant::now();
        act(probe);
        at.elapsed().as_secs_f64() * 1000.0
    };
    let mut frame = Vec::new();
    for _ in 0..30 {
        frame.push(timed(&mut probe, &mut |probe| probe.step(1)));
    }
    open_packages(&mut probe, &tree);
    probe.press(&format!("Twisty_{}", big["id"]), 4);
    let client = big["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["depth"] == 0)
        .unwrap()["id"]
        .clone();
    let mut expand = Vec::new();
    for _ in 0..10 {
        expand.push(timed(&mut probe, &mut |probe| {
            probe.press(&format!("Twisty_{client}"), 1);
        }));
        probe.press(&format!("Twisty_{client}"), 2);
    }
    let mut window = Vec::new();
    for _ in 0..6 {
        probe.press("Tab_Plugins", 3);
        window.push(timed(&mut probe, &mut |probe| {
            assert!(probe.press("Ribbon_plugins-manager", 1));
        }));
        assert!(probe.holds("PackagesWindow"));
        probe.key("Escape", false, false, 3);
    }
    let first_window = window[0];
    drop(probe);
    let bare_host = StudioHost::new(scratch_project("packages-bench-bare"));
    let mount = |host: &Rc<StudioHost>| {
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(host) as _;
        let at = Instant::now();
        let probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
        let ms = at.elapsed().as_secs_f64() * 1000.0;
        drop(probe);
        ms
    };
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for _ in 0..3 {
        without.push(mount(&bare_host));
        with.push(mount(&host));
    }
    let (mount_ms, bare_mount_ms) = (median(with), median(without));
    println!("| measure | ms (dev build) |");
    println!("|---|---|");
    println!("| open the project (StudioProject + host) | {open_ms:.1} |");
    println!("| mount the interface (to first frame), median of 3 | {mount_ms:.1} |");
    println!("| the same, a project with no packages | {bare_mount_ms:.1} |");
    println!(
        "| packages.tree, rebuilt from cached manifests | {:.3} |",
        median(cold)
    );
    println!("| packages.tree, unchanged | {:.3} |", median(warm));
    println!("| one frame, idle | {:.2} |", median(frame.clone()));
    println!(
        "| expanding a 200-script folder, its frame | {:.2} |",
        median(expand)
    );
    println!("| opening the Packages window, its frame (first) | {first_window:.2} |");
    println!(
        "| opening the Packages window, its frame (again) | {:.2} |",
        median(window[1..].to_vec())
    );
}

#[test]
fn open_beside_rejects_read_only_package_scene() {
    let project = scratch_project("packages-beside");
    let root = project.root().to_path_buf();
    crate::host::packages::package_action(&root, "add", "@asterune/character", "").unwrap();
    drop(project);
    let host = StudioHost::new(StudioProject::open(root.clone()).unwrap());
    let refused = host
        .invoke(
            "project.openBeside",
            &json!({ "key": "@asterune/character:Body" }),
        )
        .unwrap_err();
    assert!(refused.message.contains("read-only"), "{}", refused.message);
    assert!(host.project.borrow().document().beside().is_empty());
}

#[test]
fn asset_browser_groups_package_scenes_as_read_only() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(character_project("packages-assets"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (2400, 900), 12, false).expect("mount the Studio");
    show_panel(&host, &mut probe, "Assets");
    probe.step(10);

    assert!(
        probe.holds("LibraryFolder_Packages")
            && !probe.holds("LibraryFolder_@asterune/character")
            && !probe.holds("AssetFolder_@asterune/character"),
        "the root has the one folder"
    );
    assert!(probe.holds("LibraryImport"));
    assert!(probe.press("LibraryFolder_Packages", 30));
    assert!(probe.press("LibraryFolder_@asterune/character", 30));
    assert!(probe.holds("Scene_@asterune/character:Body"));

    let crumbs: Vec<String> = probe
        .elements
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("LibraryCrumb_"))
        .map(str::to_owned)
        .collect();
    assert_eq!(crumbs, ["Assets", "Packages", "@asterune/character"]);
    assert!(!probe.holds("LibraryImport"), "a package takes no files");
    assert!(probe.press("LibraryCrumb_Packages", 30));
    assert!(probe.holds("LibraryFolder_@asterune/character"));
    assert!(!probe.holds("LibraryImport"), "nor does the folder");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
