use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str) -> (Rc<StudioHost>, ShellProbe, std::path::PathBuf) {
    let project = test_support::scratch_project(&format!("studio-code-{tag}"), "Orbit");
    let root = project.root().to_path_buf();
    crate::home::projects::make_rust(&root).expect("make it a Rust game");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    (host, probe, root)
}

#[test]
fn explorer_lists_rust_game_source() {
    let (host, mut probe, root) = mount("section");
    assert!(probe.holds("CodeRoot"), "the Code row");
    for row in [
        "Code_game/Cargo.toml",
        "Code_game/build.rs",
        "Code_game/src",
        "Code_game/src/lib.rs",
        "Code_game/src/server.rs",
        "Code_game/src/client.rs",
        "Code_game/src/shared.rs",
    ] {
        assert!(probe.holds(row), "{row} is listed");
    }
    assert!(!probe.holds("Code_game"), "no package row");
    let names = probe.text_under("CodeRoot").join(" | ");
    assert!(names.contains("Code"), "{names}");
    let names = probe.text_under("Code_game/src/server.rs").join(" | ");
    assert!(
        names.contains("server") && !names.contains("server.rs"),
        "{names}"
    );
    let server = host
        .invoke("document.findPath", &json!({ "path": "Server" }))
        .unwrap()["id"]
        .as_u64()
        .expect("the Server service");
    let service_row = probe
        .rect(&format!("Row_{server}"))
        .expect("Server is in the tree");
    let code_row = probe.rect("CodeRoot").unwrap();
    let src_row = probe.rect("Code_game/src").unwrap();
    let module_row = probe.rect("Code_game/src/server.rs").unwrap();
    assert!(
        code_row[1] > service_row[1] && code_row[0] == service_row[0],
        "Code is a top-level row after Server: {service_row:?} {code_row:?}"
    );
    assert!(
        src_row[1] > code_row[1] && module_row[1] > src_row[1],
        "src under Code, server under src: {code_row:?} {src_row:?} {module_row:?}"
    );
    assert!(probe.press("CodeRoot", 2));
    assert!(probe.press("CodeRoot", 6));
    assert!(!probe.holds("Code_game/src/server.rs"), "closed with Code");
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("CodeRoot", 2));
    assert!(probe.press("CodeRoot", 6));
    assert!(probe.holds("Code_game/src/server.rs"), "and back");
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("Code_game/src/server.rs", 4));
    assert_eq!(probe.content("SubjectName").as_deref(), Some("server"));
    assert!(probe.press("Group_Instance", 4), "Instance opens");
    let card = probe.text_under("PropertiesPanel").join(" | ");
    assert!(
        card.contains("Script")
            && !card.contains("Rust")
            && card.contains("src")
            && card.contains("game/src/server.rs"),
        "the file's card, as a script's: {card}"
    );
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("Code_game/src/server.rs", 2));
    assert!(probe.press("Code_game/src/server.rs", 6));
    assert!(probe.holds("CodeSurface"), "the file is open in the editor");
    probe.press_key("End", true, false, false, None, 2);
    probe.type_text("\n// edited in Studio\n", 4);
    probe.key("KeyS", true, false, 6);
    let saved = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    assert!(saved.contains("// edited in Studio"), "{saved}");
}

#[test]
fn package_files_are_in_explorer() {
    let project = test_support::scratch_project("studio-code-crate-files", "Orbit");
    let root = project.root().to_path_buf();
    crate::home::projects::make_rust(&root).unwrap();
    std::fs::write(
        root.join("game/src/config.rs"),
        "pub const SPEED: f32 = 4.0;\n",
    )
    .unwrap();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    let shared = probe
        .rect("Code_game/src/shared.rs")
        .expect("shared is listed");
    let config_row = probe
        .rect("Code_game/src/config.rs")
        .expect("config is listed");
    assert_eq!(config_row[0], shared[0], "config sits in src beside shared");
    assert!(probe.press("Code_game/src/config.rs", 4));
    let card = probe.text_under("PropertiesPanel").join(" | ");
    assert!(card.contains("ModuleScript"), "{card}");
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("CodeRoot", 4));
    assert_eq!(probe.content("SubjectName").as_deref(), Some("Code"));
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("Code_game/Cargo.toml", 2));
    assert!(probe.press("Code_game/Cargo.toml", 6));
    assert!(probe.holds("CodeSurface"), "Cargo.toml opens in the editor");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn rust_file_selection_matches_script_selection() {
    let (host, mut probe, _root) = mount("choose");
    let subject = |probe: &ShellProbe| probe.content("SubjectName");
    assert!(probe.press("Code_game/src/server.rs", 4));
    assert_eq!(subject(&probe).as_deref(), Some("server"));
    probe.click_scene(800.0, 160.0, 6);
    assert_ne!(
        subject(&probe).as_deref(),
        Some("server"),
        "a click in the view lets go of it"
    );
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("Code_game/src/server.rs", 4));
    assert_eq!(subject(&probe).as_deref(), Some("server"));
    let server = host
        .invoke("document.findPath", &json!({ "path": "Server" }))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press(&format!("Row_{server}"), 4));
    assert_eq!(subject(&probe).as_deref(), Some("Server"));
    probe.click_scene(800.0, 160.0, 6);
    assert_ne!(
        subject(&probe).as_deref(),
        Some("server"),
        "the Rust file does not come back"
    );
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("Code_game/src/server.rs", 2));
    assert!(probe.press("Code_game/src/server.rs", 6));
    let rows = host
        .invoke("code.tree", &json!({ "open": [], "closed": [] }))
        .unwrap();
    let id = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["path"] == "game/src/server.rs")
        .and_then(|row| row["id"].as_u64())
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("CodeRoot", 2));
    assert!(probe.press("CodeRoot", 6));
    assert!(!probe.holds("Code_game/src/server.rs"), "closed with Code");
    assert!(
        probe.right_click(&format!("Tab_script-{id}"), 6),
        "the tab's menu"
    );
    assert!(
        probe.press("MenuEntry_doc-tab-reveal", 8),
        "it offers Reveal in Explorer"
    );
    assert!(
        probe.holds("Code_game/src/server.rs"),
        "Code opened to show it"
    );
    assert_eq!(
        subject(&probe).as_deref(),
        Some("server"),
        "and it is chosen"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn keyboard_renames_and_deletes_selected_rust_file() {
    let (_host, mut probe, root) = mount("keys");
    assert!(probe.press("Code_game/src/shared.rs", 2));
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("ExplorerInsert", 4));
    assert!(probe.press("Class_Script", 8));
    assert!(probe.set_text("RenameBox", "Loot", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(root.join("game/src/shared/loot.rs").is_file());
    assert!(probe.press("Tab_workspace", 4));
    assert!(probe.press("Code_game/src/shared/loot.rs", 2));
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.key("F2", false, false, 6);
    assert!(probe.holds("RenameConfirm"), "F2 asks the new name");
    assert!(probe.set_text("RenameBox", "treasure", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(root.join("game/src/shared/treasure.rs").is_file());
    let shared = std::fs::read_to_string(root.join("game/src/shared.rs")).unwrap();
    assert!(shared.contains("mod treasure;"), "{shared}");
    assert!(probe.press("Code_game/src/shared/treasure.rs", 2));
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.key(DELETE_KEY, false, false, 6);
    assert!(
        !root.join("game/src/shared/treasure.rs").exists(),
        "Delete moved it aside"
    );
    assert!(!probe.holds("Code_game/src/shared/treasure.rs"));
}

#[test]
fn explorer_opens_new_rust_module() {
    let (_host, mut probe, root) = mount("new");
    assert!(
        probe.press("Code_game/src/client.rs", 2),
        "choose where it goes"
    );
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("ExplorerInsert", 4));
    assert!(probe.holds("InsertMenu"), "the insert menu opened");
    assert!(probe.press("Class_Script", 8), "it offers a script");
    assert!(probe.holds("RenameConfirm"), "it asks the module's name");
    assert!(probe.set_text("RenameBox", "CameraShake", 2));
    assert!(probe.press("RenameConfirm", 8));
    let made = root.join("game/src/client/camera_shake.rs");
    assert!(made.is_file(), "made in snake case under its parent");
    let client = std::fs::read_to_string(root.join("game/src/client.rs")).unwrap();
    assert!(
        client.contains("mod camera_shake;") && client.contains("camera_shake::install(app)?;"),
        "{client}"
    );
    assert!(
        probe.holds("Code_game/src/client/camera_shake.rs"),
        "listed under its parent"
    );
    assert!(probe.holds("CodeSurface"), "and open to be written");
}

#[test]
fn build_diagnostic_opens_source_file() {
    use asterune_build::native::{Diagnostic, Level};
    let (host, _probe, root) = mount("problems");
    let root = asterune_fs::canonicalize(&root).unwrap();
    {
        host.playtest
            .borrow_mut()
            .pretend_native_diagnostics(vec![Diagnostic {
                level: Level::Error,
                message: "cannot find value `speeed` in this scope".into(),
                code: Some("E0425".into()),
                location: Some((root.join("game/src/shared.rs"), 3, 5)),
                end: Some((3, 11)),
                rendered: String::new(),
            }]);
    }
    let problems = host.invoke("lang.problems", &Value::Null).unwrap();
    assert!(
        problems["checked"].as_u64().unwrap_or_default() >= 4,
        "the Rust files count as checked: {}",
        problems["checked"]
    );
    let file = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["path"] == "game/src/shared.rs")
        .expect("the file is listed");
    let id = file["id"].as_u64().unwrap();
    assert!(crate::code::is_code(id), "it has a file's id, so it opens");
    assert_eq!(file["path"], "game/src/shared.rs");
    assert_eq!(file["problems"][0]["endColumn"], 11);
    let source = host
        .invoke("document.source", &json!({ "id": id }))
        .unwrap();
    assert_eq!(source["language"], "rust");
    assert!(
        source["source"]
            .as_str()
            .unwrap()
            .contains("pub fn install")
    );
    let diagnostics = host
        .invoke("lang.diagnostics", &json!({ "id": id }))
        .unwrap();
    assert_eq!(diagnostics["diagnostics"][0]["code"], "E0425");
}

#[test]
fn diagnostics_identify_build_role() {
    use asterune_build::native::{Diagnostic, Level, Role};
    let (host, _probe, root) = mount("roles");
    let root = asterune_fs::canonicalize(&root).unwrap();
    assert_eq!(
        host.invoke("code.state", &json!({})).unwrap()["analysisRole"],
        "offline"
    );
    let state = host
        .invoke("code.role", &json!({ "role": "client" }))
        .unwrap();
    assert_eq!(state["analysisRole"], "client");
    assert!(
        host.invoke("code.role", &json!({ "role": "elsewhere" }))
            .is_err()
    );
    host.invoke("code.role", &json!({ "role": "offline" }))
        .unwrap();
    host.code().role_diagnostics = vec![(
        Role::Server,
        Diagnostic {
            level: Level::Error,
            message: "cannot find function `spawn_boss` in this scope".into(),
            code: Some("E0425".into()),
            location: Some((root.join("game/src/server.rs"), 4, 5)),
            end: Some((4, 15)),
            rendered: String::new(),
        },
    )];
    let problems = host.invoke("lang.problems", &Value::Null).unwrap();
    let server = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["path"] == "game/src/server.rs")
        .unwrap_or_else(|| panic!("{problems}"));
    assert_eq!(server["problems"][0]["code"], "E0425 · server");
    assert_eq!(server["problems"][0]["role"], "server");
}

#[test]
fn astra_script_fix_in_rust_game_is_single_undo_step() {
    let (host, _probe, root) = mount("astra-fix");
    let script = {
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        document
            .insert_instance(asterune_game_core::instance::ClassId::Script, None)
            .unwrap()
    };
    let problems = host.invoke("lang.problems", &Value::Null).unwrap();
    let group = problems["scripts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["id"] == script)
        .unwrap_or_else(|| panic!("{problems}"));
    let fixes: Vec<&str> = group["problems"][0]["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|fix| fix["id"].as_str())
        .collect();
    assert_eq!(fixes, ["add-astra-module", "remove-instance"]);
    host.invoke(
        "lang.fixProblem",
        &json!({ "id": script, "fix": "add-astra-module" }),
    )
    .unwrap();
    let manifest = crate::project::application::read(&root).unwrap();
    assert!(
        manifest
            .runtime
            .modules
            .add
            .contains(&asterune_build::Module::Astra)
    );
    host.invoke(
        "lang.fixProblem",
        &json!({ "id": script, "fix": "remove-instance" }),
    )
    .unwrap();
    assert!(
        host.project
            .borrow()
            .document()
            .arena()
            .get(script)
            .is_none()
    );
}

fn test_case(
    name: &str,
    role: asterune_build::native::Role,
    failure: Option<&str>,
) -> asterune_build::native::TestCase {
    use asterune_build::native::{Outcome, TestCase};
    TestCase {
        name: name.into(),
        role,
        outcome: if failure.is_some() {
            Outcome::Failed
        } else {
            Outcome::Passed
        },
        message: failure.map(str::to_owned),
        location: failure.map(|_| ("game/src/shared.rs".into(), 3, 1)),
        output: String::new(),
    }
}

#[test]
fn test_panel_lists_completed_cases() {
    use asterune_build::native::Role;
    let (host, mut probe, _root) = mount("tests-live");
    show_panel(&host, &mut probe, "Tests");
    assert!(probe.holds("TestsEmpty"));

    let passes = test_case("shared::tests::it_holds", Role::Offline, None);
    let cases = std::sync::Arc::clone(&host.code().test_cases);
    cases.edit(|list| list.push(passes));
    probe.step(4);
    assert!(probe.holds("TestCase_shared::tests::it_holds"));
    assert!(!probe.holds("TestsEmpty"));

    let mut fails = test_case("shared::tests::it_breaks", Role::Offline, Some("why"));
    let said = std::mem::take(&mut fails.message);
    cases.edit(|list| list.push(fails));
    probe.step(4);
    assert!(probe.holds("TestCase_shared::tests::it_breaks"));
    assert!(!probe.holds("TestMessage"));
    cases.edit(|list| list[1].message = said);
    probe.step(4);
    assert!(probe.holds("TestMessage"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn tests_panel_merges_roles_and_opens_failures() {
    use asterune_build::native::Role;
    let (host, mut probe, root) = mount("tests-panel");
    let shared = root.join("game/src/shared.rs");
    std::fs::write(
        &shared,
        std::fs::read_to_string(&shared).unwrap()
            + "\n#[cfg(test)]\nmod tests {\n    #[asterune::test]\n    fn it_holds(game: &mut asterune::testing::TestGame) {\n        game.step(1);\n    }\n}\n",
    )
    .unwrap();
    let failure = "assertion `left == right` failed\n  left: 1\n right: 2";
    let cases = std::sync::Arc::clone(&host.code().test_cases);
    cases.edit(|list| {
        list.extend([
            test_case("client::tests::it_draws", Role::Client, None),
            test_case("shared::tests::it_holds", Role::Offline, None),
            test_case("shared::tests::it_breaks", Role::Offline, Some(failure)),
            test_case("shared::tests::it_breaks", Role::Server, None),
        ]);
    });
    show_panel(&host, &mut probe, "Tests");

    let tab = probe.rect("Tab_Tests").expect("a Tests tab");
    let bar = probe.rect("TestsBar").expect("the panel's bar");
    assert!(
        bar[1] >= tab[1] + tab[3],
        "the bar {bar:?} is under the tab {tab:?}"
    );
    let summary = probe.text_under("TestsSummary").join(" ");
    assert_eq!(summary, "2 passed, 1 failed", "one test, two roles");
    assert_eq!(
        probe.names_with_prefix("TestCase_"),
        [
            "TestCase_shared::tests::it_breaks",
            "TestCase_shared::tests::it_holds",
            "TestCase_client::tests::it_draws",
        ],
        "failures first"
    );
    let broken = probe.text_under("TestCase_shared::tests::it_breaks");
    for text in ["it_breaks", "offline", "server", "shared.rs:3", "  left: 1"] {
        assert!(broken.iter().any(|said| said == text), "{text}: {broken:?}");
    }

    assert!(probe.press("TestsModule_client", 4));
    assert!(!probe.holds("TestCase_client::tests::it_draws"), "folded");
    assert!(probe.press("TestCase_shared::tests::it_breaks", 6));
    assert!(probe.holds("CodeSurface"), "it opens where it failed");
    assert!(
        probe.holds("RunTestMark"),
        "the editor offers to run the file's test"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn test_panel_distinguishes_duplicate_names() {
    use asterune_build::native::Role;
    let (host, mut probe, _root) = mount("tests-same-name");
    let cases = std::sync::Arc::clone(&host.code().test_cases);
    cases.edit(|list| {
        list.extend([
            test_case("tests::it_works", Role::Offline, None),
            test_case("tests::it_works", Role::Offline, Some("why")),
        ]);
    });
    show_panel(&host, &mut probe, "Tests");
    let summary = probe.text_under("TestsSummary").join(" ");
    assert_eq!(summary, "1 passed, 1 failed");
    assert_eq!(
        probe.names_with_prefix("TestCase_"),
        ["TestCase_tests::it_works", "TestCase_tests::it_works"]
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn narrow_tests_panel_keeps_names() {
    use asterune_build::native::Role;
    let (host, mut probe, _root) = mount("tests-narrow");
    let cases = std::sync::Arc::clone(&host.code().test_cases);
    cases.edit(|list| {
        list.extend([
            test_case("shared::tests::it_breaks", Role::Client, None),
            test_case("shared::tests::it_breaks", Role::Server, Some("why")),
        ]);
    });
    show_panel(&host, &mut probe, "Tests");
    assert!(probe.holds("TestWhere") && probe.holds("TestRole_client"));

    probe.resize(1100, 700, 20);
    let panel = probe.rect("TestsPanel").expect("the panel");
    assert!(panel[2] < 420.0, "narrow: {panel:?}");
    assert!(!probe.holds("TestWhere") && !probe.holds("TestRole_client"));
    assert!(probe.holds("TestRole_server"), "the role that failed");
    assert!(
        probe
            .text_under("TestCase_shared::tests::it_breaks")
            .contains(&"it_breaks".to_owned())
    );
}

#[test]
fn tests_panel_is_only_in_rust_projects() {
    let host = StudioHost::new(test_support::scratch_project("studio-tests-astra", "Orbit"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false).expect("mount Studio");
    assert!(probe.holds("Tab_Output") && !probe.holds("Tab_Tests"));
    drop(probe);

    let (_host, probe, _root) = mount("tests-rust");
    assert!(probe.holds("Tab_Tests"));
}

#[test]
fn script_insertion_creates_role_specific_rust_module() {
    let (host, mut probe, root) = mount("insert");
    let server = {
        let project = host.project.borrow();
        let arena = project.document().arena();
        arena
            .iter()
            .find(|node| node.name == "Server" && node.parent == Some(project.document().root()))
            .map(|node| node.id)
            .expect("the Server service")
    };
    let scripts = |host: &StudioHost| {
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .filter(|node| node.class.name() == "Script")
            .count()
    };
    let before = scripts(&host);
    host.invoke("document.select", &json!({ "ids": [server] }))
        .unwrap();
    probe.step(4);
    assert!(probe.press("ExplorerInsert", 4));
    assert!(probe.press("Class_Script", 6), "Script is offered");
    assert!(probe.holds("RenameConfirm"), "it asks the module's name");
    assert!(probe.set_text("RenameBox", "Doors", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(root.join("game/src/server/doors.rs").is_file());
    assert_eq!(
        scripts(&host),
        before,
        "no Astra script went into the place"
    );
}

#[test]
fn runtime_page_edits_composition() {
    let project = test_support::scratch_project("studio-runtime", "Composed");
    let root = project.root().to_path_buf();
    let host = StudioHost::new(project);
    let state = host
        .invoke("settings.state", &Value::Null)
        .expect("Studio reports the project's runtime settings");
    let runtime = &state["runtime"];
    assert_eq!(runtime["language"], "astra");
    assert_eq!(runtime["preset"], "full");
    let astra = runtime["modules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|module| module["id"] == "astra")
        .unwrap();
    assert_eq!(astra["language"], true, "an Astra game cannot drop Astra");

    let next = host
        .invoke("project.setRuntime", &json!({ "preset": "standard-3d" }))
        .unwrap();
    assert_eq!(next["runtime"]["preset"], "standard-3d");
    host.invoke(
        "project.setRuntime",
        &json!({ "module": "render-water", "on": true }),
    )
    .unwrap();
    host.invoke(
        "project.setRuntime",
        &json!({ "module": "particles", "on": false }),
    )
    .unwrap();
    let manifest = crate::project::application::checked(&root).unwrap();
    let ids = |list: &[asterune_build::Module]| list.iter().map(|m| m.id()).collect::<Vec<_>>();
    assert_eq!(ids(&manifest.runtime.modules.add), ["render-water"]);
    assert_eq!(ids(&manifest.runtime.modules.remove), ["particles"]);

    let refused = host
        .invoke(
            "project.setRuntime",
            &json!({ "module": "render", "on": false }),
        )
        .unwrap_err();
    assert!(refused.message.contains("render"), "{refused}");
    let refused = host
        .invoke(
            "project.setRuntime",
            &json!({ "module": "astra", "on": false }),
        )
        .unwrap_err();
    assert!(!refused.message.is_empty());
    assert_eq!(
        crate::project::application::checked(&root).unwrap().runtime,
        manifest.runtime,
        "a refused change writes nothing"
    );
}

#[test]
fn project_settings_shows_runtime_page() {
    let (_host, mut probe, root) = mount("runtime-page");
    assert!(probe.press("ProjectButton", 6));
    assert!(
        probe.press("MenuEntry_projectSettings", 20),
        "{:?}",
        probe.logs
    );
    assert!(probe.press("Rail_runtime", 20), "a Runtime page");
    assert!(probe.holds("Select_runtime.presetChoice"));
    assert!(probe.holds("RuntimeModule_render-water"));
    assert!(probe.press("RuntimeModule_render-water", 12));
    let manifest = crate::project::application::checked(&root).unwrap();
    assert_eq!(
        manifest
            .runtime
            .modules
            .remove
            .iter()
            .map(|module| module.id())
            .collect::<Vec<_>>(),
        ["render-water"]
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "needs rust-analyzer, and loads the whole engine"]
fn rust_analyzer_answers_in_editor() {
    if crate::code::toolchain::analyzer().is_none() {
        eprintln!("rust-analyzer is not installed; nothing to check");
        return;
    }
    let (host, _probe, root) = mount("analyzer");
    let shared = root.join("game/src/shared.rs");
    let id = {
        let mut code = host.code();
        code.files.as_mut().unwrap().id(&shared)
    };
    let source = "//! What every role runs.\n\nuse asterune::prelude::*;\n\npub fn install(app: &mut App) -> Result {\n    app.\n    Ok(())\n}\n";
    host.code().allow_analyzer();
    host.invoke("document.source", &json!({ "id": id }))
        .unwrap();
    assert!(
        host.code().analyzer_starting(),
        "starting, off the interface's thread"
    );
    let started = std::time::Instant::now();
    while host.code().analyzer.is_none() && started.elapsed() < std::time::Duration::from_secs(120)
    {
        host.pump_code();
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        host.code().analyzer.is_some(),
        "it started for a trusted Rust game"
    );
    let ask = |method: &str, payload: Value| -> Value {
        let started = std::time::Instant::now();
        loop {
            let answer = host.invoke(method, &payload).unwrap();
            if answer["kind"] != "pending"
                || started.elapsed() > std::time::Duration::from_secs(120)
            {
                return answer;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    host.invoke("lang.sync", &json!({ "id": id, "source": source }))
        .unwrap();
    let started = std::time::Instant::now();
    let mut completion = Value::Null;
    while started.elapsed() < std::time::Duration::from_secs(900) {
        completion = ask("lang.complete", json!({ "id": id, "line": 6, "column": 9 }));
        let labels: Vec<&str> = completion["value"]["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item["label"].as_str())
                    .collect()
            })
            .unwrap_or_default();
        if labels.iter().any(|label| label.starts_with("add_system")) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    let labels: Vec<&str> = completion["value"]["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item["label"].as_str())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        labels.iter().any(|label| label.starts_with("add_system")),
        "App's methods complete after `app.`: {labels:?}"
    );
    let hover = ask("lang.hover", json!({ "id": id, "line": 5, "column": 27 }));
    assert!(
        hover["value"]["code"]
            .as_str()
            .unwrap_or_default()
            .contains("App"),
        "{hover}"
    );
    let definition = ask(
        "lang.definition",
        json!({ "id": id, "line": 5, "column": 27 }),
    );
    let target = &definition["rows"][0];
    assert_eq!(
        target["readOnly"], true,
        "the engine's own source opens read-only"
    );
    let opened = host
        .invoke("document.source", &json!({ "id": target["id"] }))
        .unwrap();
    assert!(
        opened["source"]
            .as_str()
            .unwrap()
            .contains("pub struct App"),
        "{}",
        target
    );
    let started = std::time::Instant::now();
    let mut lines = Value::Null;
    while started.elapsed() < std::time::Duration::from_secs(120) {
        let answer = host
            .invoke("lang.highlights", &json!({ "id": id, "from": 5, "to": 5 }))
            .unwrap();
        if answer["kind"] != "pending" && answer["lines"]["5"].is_array() {
            lines = answer["lines"]["5"].clone();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let token = |column: u64| {
        lines
            .as_array()
            .and_then(|row| row.iter().find(|token| token["column"] == column))
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert_eq!(token(8)["kind"], "function", "{lines}");
    assert_eq!(
        token(8)["modifiers"].as_u64().unwrap_or(0) & 1,
        1,
        "declared here: {lines}"
    );
    assert_eq!(token(26)["kind"], "class", "{lines}");

    let shared_id = host
        .code()
        .files
        .as_mut()
        .unwrap()
        .id(&root.join("game/src/shared.rs"));
    host.invoke("lang.close", &json!({ "id": shared_id }))
        .unwrap();
    host.invoke(
        "code.create",
        &json!({ "parent": shared_id, "name": "doors" }),
    )
    .unwrap();
    let shared = root.join("game/src/shared.rs");
    std::fs::write(
        &shared,
        std::fs::read_to_string(&shared)
            .unwrap()
            .replace("mod doors;", "pub mod doors;"),
    )
    .unwrap();
    let lib = root.join("game/src/lib.rs");
    std::fs::write(
        &lib,
        std::fs::read_to_string(&lib).unwrap()
            + "\npub fn _uses() { let _ = crate::shared::doors::install; }\n",
    )
    .unwrap();
    let doors = host
        .code()
        .files
        .as_mut()
        .unwrap()
        .id(&root.join("game/src/shared/doors.rs"));
    let lib_id = host.code().files.as_mut().unwrap().id(&lib);
    let use_line = std::fs::read_to_string(&lib).unwrap().lines().count() as u64;
    let started = std::time::Instant::now();
    loop {
        host.pump_code();
        let found = ask(
            "lang.definition",
            json!({ "id": lib_id, "line": use_line, "column": 42 }),
        );
        if found["rows"]
            .as_array()
            .is_some_and(|targets| !targets.is_empty())
            || started.elapsed() > std::time::Duration::from_secs(60)
        {
            assert!(
                found["rows"]
                    .as_array()
                    .is_some_and(|targets| !targets.is_empty()),
                "rust-analyzer learnt of the edits from outside: {found}"
            );
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let preview = ask("code.rename", json!({ "id": doors, "name": "gates" }));
    let files: Vec<&str> = preview["preview"]["files"]
        .as_array()
        .map(|files| files.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(
        files.contains(&"game/src/lib.rs"),
        "the preview names what changes: {preview}"
    );
    let done = ask(
        "code.rename",
        json!({ "id": doors, "name": "gates", "confirm": true }),
    );
    assert!(done["id"].as_u64().is_some(), "{done}");
    assert!(
        root.join("game/src/shared/gates.rs").is_file(),
        "the file follows"
    );
    let lib_text = std::fs::read_to_string(&lib).unwrap();
    assert!(
        lib_text.contains("crate::shared::gates::install"),
        "{lib_text}"
    );
    let shared_text = std::fs::read_to_string(&shared).unwrap();
    assert!(
        shared_text.contains("mod gates;") && shared_text.contains("gates::install(app)?;"),
        "{shared_text}"
    );

    let lib_text = std::fs::read_to_string(&lib).unwrap()
        + "pub fn _more() { let speed = 4.0_f32; let _ = speed; let _m = HashMap::<u8, u8>::new(); }\n";
    host.invoke("lang.sync", &json!({ "id": lib_id, "source": lib_text }))
        .unwrap();
    let last = lib_text.lines().count() as u64;
    let mut hints = Value::Null;
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(60) {
        hints = ask(
            "lang.inlays",
            json!({ "id": lib_id, "from": last, "to": last }),
        );
        if hints["lines"][last.to_string()].is_string() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    assert!(
        hints["lines"][last.to_string()]
            .as_str()
            .unwrap_or_default()
            .contains("speed: f32"),
        "{hints}"
    );
    let column = lib_text.lines().last().unwrap().find("HashMap").unwrap() as u64 + 2;
    let mut actions = Value::Null;
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(60) {
        actions = ask(
            "lang.actions",
            json!({ "id": lib_id, "line": last, "column": column, "endLine": last, "endColumn": column }),
        );
        if actions["rows"].as_array().is_some_and(|list| {
            list.iter().any(|action| {
                action["title"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Import")
            })
        }) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    let import = actions["rows"]
        .as_array()
        .and_then(|list| {
            list.iter().find(|action| {
                action["title"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("Import")
            })
        })
        .unwrap_or_else(|| panic!("a quick fix imports HashMap: {actions}"))
        .clone();
    let applied = ask(
        "lang.applyAction",
        json!({ "id": lib_id, "index": import["index"] }),
    );
    let edits = applied["edits"].as_array().cloned().unwrap_or_default();
    assert!(
        edits.iter().any(|edit| edit["text"]
            .as_str()
            .unwrap_or_default()
            .contains("use std::collections::HashMap")),
        "{applied}"
    );
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn code_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let project = test_support::scratch_project("studio-code-capture", "Orbit");
    let root = project.root().to_path_buf();
    crate::home::projects::make_rust(&root).unwrap();
    std::fs::create_dir_all(root.join("game/src/server")).unwrap();
    std::fs::write(
        root.join("game/src/server/combat.rs"),
        "use asterune::prelude::*;\n\npub fn install(_app: &mut App) -> Result {\n    Ok(())\n}\n",
    )
    .unwrap();
    let server = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    std::fs::write(
        root.join("game/src/server.rs"),
        crate::code::files::declare(&server, "combat"),
    )
    .unwrap();
    std::fs::write(
        root.join("game/src/config.rs"),
        "//! Tuning every side reads.\n\npub const SPEED: f32 = 4.0;\n",
    )
    .unwrap();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    assert!(probe.press("Code_game/src/server.rs", 2));
    assert!(probe.press("Code_game/src/server.rs", 6));
    std::thread::sleep(std::time::Duration::from_millis(450));
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..3 {
            probe.step(2);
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
    assert!(probe.press("Code_game/src/client.rs", 2));
    assert!(probe.press("Code_game/src/client.rs", 8));
    shoot(&mut probe, "code-00-panel.png");
    assert!(probe.press("ProjectButton", 6));
    assert!(probe.press("MenuEntry_projectSettings", 20));
    assert!(probe.press("Rail_runtime", 20));
    shoot(&mut probe, "code-01-runtime.png");
    probe.key("Escape", false, false, 10);
    assert!(probe.press("Tab_Test", 10));
    assert!(probe.press("RunToggle", 4));
    shoot(&mut probe, "code-02-building.png");
    let counted = |host: &StudioHost| {
        host.invoke("process.playtest", &json!({ "action": "state" }))
            .is_ok_and(|state| {
                state["building"]["progress"]
                    .as_f64()
                    .is_some_and(|p| p > 0.02)
            })
    };
    probe.step_until(90.0, |_| counted(&host));
    shoot(&mut probe, "code-03-building-progress.png");
    if let Some(at) = probe.rect("RunToggle") {
        probe.hover("RunToggle", (at[0] + at[2] / 2.0, at[1] + at[3] / 2.0), 30);
        shoot(&mut probe, "code-04-building-hint.png");
    }
    assert!(probe.press("InboxChip", 12));
    shoot(&mut probe, "code-05-building-tasks.png");
    probe.key("Escape", false, false, 6);
    assert!(probe.press("RunToggle", 10));
    shoot(&mut probe, "code-06-cancelled.png");
}

#[test]
fn recovery_restores_unsaved_rust_source() {
    let state = asterune_testkit::scratch("code-recovery-state");
    crate::session::pin_state_for_test(Some(state.clone()));
    let (host, probe, root) = mount("recovery");
    let server = root.join("game/src/server.rs");
    let id = host
        .code
        .borrow_mut()
        .files
        .as_mut()
        .map(|files| files.id(&server))
        .expect("a Rust game's files");
    let text = "// recovered after a crash\n";
    let written = host
        .invoke(
            "session.snapshot",
            &serde_json::json!({ "buffers": { id.to_string(): text }, "reason": "crash" }),
        )
        .unwrap();
    assert_eq!(written["written"].as_array().map(Vec::len), Some(1));
    let recovery = crate::session::recovery::Recovery::for_project(&root).unwrap();
    let (meta, _) = recovery.read("main").expect("a copy for the unsaved file");
    assert_eq!(
        meta.buffers
            .get("file:game/src/server.rs")
            .map(String::as_str),
        Some(text),
        "kept by the file's path: {:?}",
        meta.buffers
    );
    let meta_path = state
        .join("recovery")
        .join(crate::session::project_key(&root))
        .join("main.json");
    let mut stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    stored["pid"] = serde_json::json!(u32::MAX - 3);
    std::fs::write(&meta_path, serde_json::to_vec(&stored).unwrap()).unwrap();
    drop(probe);
    drop(host);

    let project = crate::StudioProject::open(&root).unwrap();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false).unwrap();
    probe.step(10);
    assert!(probe.holds("RecoveryDialog"), "{:?}", probe.logs);
    assert!(probe.press("RecoveryRestore", 10));
    assert!(probe.holds("CodeSurface"), "the file is open again");
    let on_disk = std::fs::read_to_string(&server).unwrap();
    assert!(
        !on_disk.contains("recovered"),
        "the file is untouched until saved"
    );
    probe.key("KeyS", true, false, 6);
    assert_eq!(std::fs::read_to_string(&server).unwrap(), text);
    crate::session::pin_state_for_test(None);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(state);
}

#[test]
fn rendering_settings_override_and_reset_builtin_shader() {
    let project = test_support::scratch_project("studio-rendering", "Shaded");
    let root = project.root().to_path_buf();
    let host = StudioHost::new(project);
    let state = host.invoke("settings.state", &Value::Null).unwrap();
    let rendering = &state["rendering"];
    assert!(
        rendering["builtins"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id == "builtin://post/tonemap")
    );
    let tonemap = rendering["passes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pass| pass["label"] == "tonemap")
        .unwrap();
    assert_eq!(tonemap["replaceable"], true);

    let next = host
        .invoke(
            "project.shader",
            &json!({ "action": "override", "id": "builtin://post/tonemap" }),
        )
        .unwrap();
    assert_eq!(next["shaderAnswer"]["file"], "shaders/post/tonemap.wgsl");
    let overrides = next["rendering"]["overrides"].as_array().unwrap();
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides[0]["standing"], "current");
    assert!(root.join("shaders/post/tonemap.wgsl").is_file());
    let manifest = crate::project::application::checked(&root).unwrap();
    assert_eq!(
        manifest
            .runtime
            .shaders
            .get("builtin://post/tonemap")
            .map(String::as_str),
        Some("shaders/post/tonemap.wgsl")
    );
    let compared = host
        .invoke(
            "project.shader",
            &json!({ "action": "compare", "id": "post/tonemap" }),
        )
        .unwrap();
    assert!(compared["text"].as_str().unwrap().contains("the built-in"));

    host.invoke("project.setRuntime", &json!({ "preset": "basic-3d" }))
        .unwrap();
    let state = host.invoke("settings.state", &Value::Null).unwrap();
    if let Some(blur) = state["rendering"]["passes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pass| pass["label"] == "motion blur")
    {
        assert_eq!(blur["inBuild"], false);
    }

    host.invoke(
        "project.shader",
        &json!({ "action": "remove", "id": "builtin://post/tonemap" }),
    )
    .unwrap();
    let manifest = crate::project::application::checked(&root).unwrap();
    assert!(manifest.runtime.shaders.is_empty());
    assert!(
        root.join("shaders/post/tonemap.wgsl").is_file(),
        "the file stays"
    );
}

#[test]
fn project_settings_shows_rendering_page() {
    let (_host, mut probe, _root) = mount("rendering-page");
    assert!(probe.press("ProjectButton", 6));
    assert!(
        probe.press("MenuEntry_projectSettings", 20),
        "{:?}",
        probe.logs
    );
    assert!(
        probe.press("Rail_rendering", 20),
        "a Rendering page: {:?}",
        probe.logs
    );
    assert!(probe.holds("Select_rendering.create"), "{:?}", probe.logs);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn play_saves_rust_files_first() {
    let (host, mut probe, root) = mount("play-saves");
    let shared = root.join("game/src/shared.rs");
    assert!(probe.press("Code_game/src/shared.rs", 2));
    assert!(probe.press("Code_game/src/shared.rs", 6), "opened");
    assert!(probe.holds("CodeSurface"));
    probe.key("ArrowDown", true, false, 2);
    probe.type_text("// edited before Play\n", 4);
    assert!(
        !std::fs::read_to_string(&shared)
            .unwrap()
            .contains("edited before Play"),
        "not saved yet"
    );
    assert!(probe.press("RunToggle", 4));
    assert!(
        std::fs::read_to_string(&shared)
            .unwrap()
            .contains("edited before Play"),
        "Play saved it"
    );
    let state = host
        .invoke("process.playtest", &json!({ "action": "state" }))
        .unwrap();
    assert!(!state["building"].is_null(), "and builds: {state}");
    assert!(probe.press("RunToggle", 4), "cancelled");
    let output = probe.content("OutputText").unwrap_or_default();
    assert!(!output.contains("not saved"), "{output}");
}

#[test]
fn edits_from_outside_studio_count() {
    let (host, mut probe, root) = mount("outside-edits");
    let shared = root.join("game/src/shared.rs");
    assert!(probe.press("Code_game/src/shared.rs", 2));
    assert!(probe.press("Code_game/src/shared.rs", 6), "opened");
    let asked = host.playtest.borrow().prebuilds_asked();
    let text = |probe: &ShellProbe| probe.text_under("CodeSurface").join("\n");
    assert!(!text(&probe).contains("from another editor"));
    probe.step(2);
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(2);
    std::fs::write(&shared, "//! from another editor\nuse asterune::prelude::*;\n\npub fn install(_app: &mut App) -> Result {\n    Ok(())\n}\n").unwrap();
    std::fs::write(root.join("game/src/loot.rs"), "// new\n").unwrap();
    let mut seen = false;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        probe.step(2);
        if text(&probe).contains("from another editor") {
            seen = true;
            break;
        }
    }
    assert!(seen, "the clean tab reloaded: {}", text(&probe));
    assert!(
        probe.holds("Code_game/src/loot.rs"),
        "the new file is in the tree"
    );
    assert!(
        host.playtest.borrow().prebuilds_asked() > asked,
        "and the game builds again"
    );
    probe.type_text("// mine\n", 2);
    std::fs::write(&shared, "//! again from outside\n").unwrap();
    let mut warned = false;
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        probe.step(2);
        if probe
            .content("OutputText")
            .unwrap_or_default()
            .contains("Saving replaces those changes with your Studio edits.")
        {
            warned = true;
            break;
        }
    }
    assert!(
        warned,
        "{}",
        probe.content("OutputText").unwrap_or_default()
    );
    assert!(text(&probe).contains("mine"), "the edits stay");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn rust_file_is_formatted_with_rustfmt() {
    if crate::code::toolchain::rustfmt().is_none() {
        eprintln!("rustfmt is not installed; nothing to check");
        return;
    }
    let (host, mut probe, root) = mount("format");
    let shared = root.join("game/src/shared.rs");
    std::fs::write(
        &shared,
        "use asterune::prelude::*;\npub fn install(_app:&mut App)->Result{Ok(())}\n",
    )
    .unwrap();
    let id = host.code().files.as_mut().unwrap().id(&shared);
    let answer = host.invoke("lang.format", &json!({ "id": id })).unwrap();
    assert_eq!(
        answer["text"],
        "use asterune::prelude::*;\npub fn install(_app: &mut App) -> Result {\n    Ok(())\n}\n"
    );
    assert!(probe.press("Code_game/src/shared.rs", 2));
    assert!(probe.press("Code_game/src/shared.rs", 6), "opened");
    assert!(probe.right_click("CodeSurface", 4));
    assert!(
        probe.press("MenuEntry_format", 8),
        "the menu offers Format Document"
    );
    let mut shown = String::new();
    let mut tag = false;
    for c in probe.text_under("CodeSurface").join("\n").chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => shown.push(c),
            _ => {}
        }
    }
    let shown = shown
        .replace("&amp;", "&")
        .replace("&gt;", ">")
        .replace("&lt;", "<");
    assert!(
        shown.contains("pub fn install(_app: &mut App) -> Result {"),
        "{shown}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn rust_location_in_output_opens_file() {
    let (host, mut probe, _root) = mount("output-link");
    host.push_output_from(
        "game.shared.score panicked at game/src/shared.rs:3:5: no player",
        "error",
        "Client",
    );
    probe.step(6);
    assert!(probe.holds("OutputText"), "{:?}", probe.logs);
    assert!(probe.press("OutputLink", 6), "the location is a link");
    assert!(probe.holds("CodeSurface"), "the file opened");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let found = host
        .invoke("code.find", &json!({ "path": "src/shared.rs" }))
        .unwrap();
    assert!(crate::code::is_code(found["id"].as_u64().unwrap()));
    assert!(
        host.invoke("code.find", &json!({ "path": "nowhere.rs" }))
            .is_err()
    );
}

#[test]
fn play_rejects_rust_game_with_unsaved_rust_edits() {
    let (host, _probe, root) = mount("unsaved-play");
    let shared = root.join("game/src/shared.rs");
    let id = {
        let mut code = host.code();
        code.files.as_mut().unwrap().id(&shared)
    };
    let refused = host
        .invoke(
            "process.playtest",
            &json!({
                "action": "start",
                "clients": 1,
                "unsaved": { id.to_string(): "// not saved yet\n" },
            }),
        )
        .unwrap_err();
    assert!(
        refused.message.contains("unsaved Rust files")
            && refused.message.contains("game/src/shared.rs"),
        "{refused}"
    );
}

#[test]
fn play_builds_rust_game_in_background() {
    let (host, mut probe, root) = mount("background-play");
    let state = |host: &StudioHost| {
        host.invoke("process.playtest", &json!({ "action": "state" }))
            .unwrap()
    };
    let output = |probe: &ShellProbe| probe.content("OutputText").unwrap_or_default();

    assert!(probe.press("RunToggle", 2));
    let building = state(&host);
    assert_eq!(building["running"], false, "{building}");
    let task = building["building"]["task"]
        .as_u64()
        .unwrap_or_else(|| panic!("a build is under way: {building}"));
    let label = probe.text_under("RunToggle").join(" ");
    assert!(
        label.starts_with("Building"),
        "the Run button follows it: {label}"
    );
    let tasks = host.invoke("tasks.list", &json!({})).unwrap().to_string();
    assert!(
        tasks.contains("Building Orbit"),
        "a row of its own: {tasks}"
    );

    assert!(probe.press("RunToggle", 5));
    let stopped = state(&host);
    assert!(
        stopped["building"].is_null() && stopped["running"] == false,
        "{stopped}"
    );
    assert!(
        probe.step_until(10.0, |_| {
            host.tasks
                .borrow()
                .record(task)
                .is_some_and(|record| record.state == crate::tasks::State::Cancelled)
        }),
        "the task is cancelled"
    );
    assert!(
        output(&probe).contains("Build cancelled."),
        "{}",
        output(&probe)
    );
    assert!(
        !probe
            .text_under("RunToggle")
            .join(" ")
            .starts_with("Building")
    );

    let manifest = root.join("game/Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replacen(
            "[dependencies]\n",
            "[dependencies]\nmissing = { path = \"../missing\" }\n",
            1,
        ),
    )
    .unwrap();
    assert!(probe.press("RunToggle", 2));
    assert!(
        probe.step_until(120.0, |_| state(&host)["building"].is_null()),
        "the build ends"
    );
    let said = output(&probe);
    assert!(
        said.contains("Failed to start playtest: Cargo could not") && said.contains("missing"),
        "Cargo's own words: {said}"
    );
    assert_eq!(state(&host)["running"], false, "nothing plays");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn play_resumes_background_build() {
    let (host, mut probe, _root) = mount("prebuild");
    host.playtest.borrow_mut().prebuild_in_tests();
    probe.step(3);
    assert!(
        host.playtest.borrow().prebuilding(),
        "it builds as it opens"
    );
    let tasks = host.invoke("tasks.list", &json!({})).unwrap();
    let row = tasks["live"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["title"] == "Building Orbit in the background")
        .unwrap_or_else(|| panic!("shown the first time: {tasks}"));
    let task = row["id"].as_u64().unwrap();
    let state = host.invoke("code.state", &json!({})).unwrap();
    assert_eq!(state["checking"], true, "it is the check: {state}");

    assert!(probe.press("RunToggle", 2));
    let playing = host
        .invoke("process.playtest", &json!({ "action": "state" }))
        .unwrap();
    assert_eq!(
        playing["building"]["task"].as_u64(),
        Some(task),
        "Play waits for the build already going: {playing}"
    );
    assert!(!host.playtest.borrow().prebuilding(), "it is Play's now");
    assert!(probe.press("RunToggle", 5));
    assert!(
        probe.step_until(10.0, |_| {
            host.tasks
                .borrow()
                .record(task)
                .is_some_and(|record| record.state == crate::tasks::State::Cancelled)
        }),
        "cancelled with Play"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn find_in_scripts_searches_rust_files() {
    let (host, _probe, _root) = mount("find");
    let found = host
        .invoke(
            "document.findInScripts",
            &json!({ "query": "pub fn install" }),
        )
        .unwrap();
    let rows = found["rows"].as_array().unwrap();
    let server = rows
        .iter()
        .find(|row| row["path"] == "game/src/server.rs")
        .unwrap_or_else(|| panic!("server.rs holds an install: {found}"));
    assert_eq!(server["class"], "Script", "drawn as a script is");
    assert_eq!(server["script"], "server");
    let id = server["id"].as_u64().unwrap();
    assert!(crate::code::is_code(id));
    let source = host
        .invoke("document.source", &json!({ "id": id }))
        .unwrap();
    assert_eq!(source["language"], "rust");
}

#[test]
fn module_menu_changes_build_role() {
    let (_host, mut probe, root) = mount("move");
    assert!(probe.press("Code_game/src/server.rs", 2));
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("ExplorerInsert", 4));
    assert!(probe.press("Class_Script", 8));
    assert!(probe.set_text("RenameBox", "Loot", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(probe.press("Tab_workspace", 4));
    assert!(
        probe.right_click("Code_game/src/server/loot.rs", 6),
        "its menu opens"
    );
    assert!(
        probe.press("MenuEntry_code-move-shared", 8),
        "it offers Shared"
    );
    assert!(root.join("game/src/shared/loot.rs").is_file(), "moved");
    let shared = std::fs::read_to_string(root.join("game/src/shared.rs")).unwrap();
    let server = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    assert!(shared.contains("mod loot;"), "{shared}");
    assert!(!server.contains("loot"), "{server}");
    assert!(
        probe.holds("Code_game/src/shared/loot.rs"),
        "listed under Shared"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn drag_row(probe: &mut ShellProbe, from: &str, onto: &str) -> bool {
    let (Some(a), Some(b)) = (probe.rect(from), probe.rect(onto)) else {
        return false;
    };
    let start = (a[0] + a[2] / 2.0, a[1] + a[3] / 2.0);
    let end = (b[0] + b[2] / 2.0, b[1] + b[3] / 2.0);
    probe.mouse_move(start, 1);
    probe.mouse_down(start, 1);
    probe.mouse_move((start.0 + 10.0, start.1 + 10.0), 1);
    probe.mouse_move(end, 2);
    probe.mouse_up(4);
    true
}

#[test]
fn rust_module_folder_creation_supports_undo() {
    let (_host, mut probe, root) = mount("folder");
    let before = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    assert!(probe.right_click("Code_game/src/server.rs", 6));
    assert!(
        probe.press("MenuEntry_code-new-folder", 8),
        "it offers New Folder"
    );
    assert!(probe.set_text("RenameBox", "Combat", 2));
    assert!(probe.press("RenameConfirm", 8));
    let folder = root.join("game/src/server/combat.rs");
    assert!(folder.is_file(), "a module that holds others");
    assert!(probe.holds("Code_game/src/server/combat.rs"));
    let shown = probe.text_under("Code_game/src/server/combat.rs").join(" ");
    assert!(
        shown.contains("Folder") && shown.contains("combat"),
        "drawn as a Folder: {shown}"
    );
    assert!(probe.right_click("Code_game/src/server/combat.rs", 6));
    assert!(probe.press("MenuEntry_code-new", 8));
    assert!(probe.set_text("RenameBox", "hit", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(root.join("game/src/server/combat/hit.rs").is_file());
    assert!(
        std::fs::read_to_string(&folder)
            .unwrap()
            .contains("mod hit;")
    );
    assert!(probe.press("Tab_workspace", 4));
    probe.key("KeyZ", true, false, 8);
    assert!(
        !root.join("game/src/server/combat/hit.rs").exists(),
        "undone"
    );
    assert!(
        !std::fs::read_to_string(&folder)
            .unwrap()
            .contains("mod hit;")
    );
    probe.key("KeyZ", true, false, 8);
    assert!(!folder.exists(), "and the folder");
    assert_eq!(
        std::fs::read_to_string(root.join("game/src/server.rs")).unwrap(),
        before
    );
    probe.key("KeyY", true, false, 8);
    assert!(folder.is_file(), "redone");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn rows_are_dragged_into_others() {
    let (host, mut probe, root) = mount("drag");
    assert!(probe.right_click("Code_game/src/shared.rs", 6));
    assert!(probe.press("MenuEntry_code-new", 8));
    assert!(probe.set_text("RenameBox", "loot", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(probe.press("Tab_workspace", 4));
    let client = root.join("game/src/client.rs");
    std::fs::write(
        &client,
        std::fs::read_to_string(&client).unwrap()
            + "\nfn _uses() { let _ = crate::shared::loot::install; }\n",
    )
    .unwrap();
    assert!(drag_row(
        &mut probe,
        "Code_game/src/shared/loot.rs",
        "Code_game/src/client.rs"
    ));
    assert!(
        root.join("game/src/client/loot.rs").is_file(),
        "moved into client"
    );
    let text = std::fs::read_to_string(&client).unwrap();
    assert!(
        text.contains("mod loot;") && text.contains("crate::client::loot::install"),
        "{text}"
    );
    assert!(probe.holds("Code_game/src/client/loot.rs"));
    let server = host
        .invoke("document.findPath", &json!({ "path": "Server" }))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(drag_row(
        &mut probe,
        "Code_game/src/client/loot.rs",
        &format!("Row_{server}")
    ));
    assert!(
        root.join("game/src/server/loot.rs").is_file(),
        "onto Server: the server's"
    );
    let (bin, crate_part) = {
        use asterune_game_core::instance::ClassId;
        let mut project = host.project.borrow_mut();
        let document = project.document_mut();
        let world = document
            .arena()
            .iter()
            .find(|node| node.class == ClassId::World)
            .unwrap()
            .id;
        let bin = document
            .insert_instance(ClassId::Folder, Some(world))
            .unwrap();
        let part = document
            .insert_instance(ClassId::Object, Some(world))
            .unwrap();
        (bin, part)
    };
    host.announce_document();
    probe.step(2);
    let world = host
        .invoke("document.findPath", &json!({ "path": "World" }))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    if !probe.holds(&format!("Row_{crate_part}")) {
        assert!(probe.press(&format!("Twisty_{world}"), 4), "World opens");
    }
    assert!(
        probe.holds(&format!("Row_{crate_part}")),
        "the part is listed"
    );
    assert!(drag_row(
        &mut probe,
        &format!("Row_{crate_part}"),
        &format!("Row_{bin}")
    ));
    let parent = host
        .project
        .borrow()
        .document()
        .arena()
        .get(crate_part)
        .unwrap()
        .parent;
    assert_eq!(parent, Some(bin), "the part went inside the folder");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn rename_reports_unresolved_references() {
    let (_host, mut probe, root) = mount("rename-refactor");
    assert!(probe.right_click("Code_game/src/server.rs", 6));
    assert!(probe.press("MenuEntry_code-new", 8));
    assert!(probe.set_text("RenameBox", "doors", 2));
    assert!(probe.press("RenameConfirm", 8));
    let server = root.join("game/src/server.rs");
    std::fs::write(
        &server,
        std::fs::read_to_string(&server).unwrap()
            + "\nfn _open() { let _ = doors::install; let _ = crate::server::doors::install; }\n",
    )
    .unwrap();
    assert!(probe.press("Tab_workspace", 4));
    assert!(probe.press("Code_game/src/server/doors.rs", 4));
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.key("F2", false, false, 6);
    assert!(probe.set_text("RenameBox", "gates", 2));
    assert!(probe.press("RenameConfirm", 10));
    probe.step(4);
    let text = std::fs::read_to_string(&server).unwrap();
    assert!(
        text.contains("mod gates;") && text.contains("crate::server::gates::install"),
        "{text}"
    );
    let output = probe.content("OutputText").unwrap_or_default();
    assert!(
        output.contains("game/src/server.rs:") && output.contains("still references doors"),
        "{output}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn module_cut_and_paste_moves_between_services() {
    let (host, mut probe, root) = mount("cut");
    assert!(probe.press("Code_game/src/server.rs", 2));
    std::thread::sleep(std::time::Duration::from_millis(450));
    assert!(probe.press("ExplorerInsert", 4));
    assert!(probe.press("Class_Script", 8));
    assert!(probe.set_text("RenameBox", "Loot", 2));
    assert!(probe.press("RenameConfirm", 8));
    assert!(probe.press("Tab_workspace", 4));
    assert!(probe.press("Code_game/src/server/loot.rs", 4));
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.key("KeyX", true, false, 6);
    assert!(
        root.join("game/src/server/loot.rs").is_file(),
        "cut moves nothing yet"
    );
    let client = host
        .invoke("document.findPath", &json!({ "path": "Client" }))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(probe.press(&format!("Row_{client}"), 4));
    std::thread::sleep(std::time::Duration::from_millis(450));
    probe.key("KeyV", true, false, 8);
    assert!(
        root.join("game/src/client/loot.rs").is_file(),
        "pasted into Client"
    );
    assert!(!root.join("game/src/server/loot.rs").exists());
    let client_rs = std::fs::read_to_string(root.join("game/src/client.rs")).unwrap();
    assert!(client_rs.contains("mod loot;"), "{client_rs}");
    assert!(
        probe.holds("Code_game/src/client/loot.rs"),
        "listed under Client"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

struct Program(std::process::Child);

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct StoppedDebugger {
    pid: u32,
    resumed: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

impl crate::code::debugger::NativeDebugger for StoppedDebugger {
    fn pid(&self) -> u32 {
        self.pid
    }
    fn is_stopped(&self) -> bool {
        true
    }
    fn poll(&mut self) -> Vec<crate::code::debugger::Event> {
        Vec::new()
    }
    fn set_breakpoints(
        &mut self,
        breakpoints: &[crate::code::debugger::Breakpoint],
        _on_panic: bool,
    ) -> Vec<Option<i64>> {
        vec![None; breakpoints.len()]
    }
    fn resume(&mut self) -> anyhow::Result<()> {
        self.resumed
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }
    fn step_over(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    fn step_into(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    fn step_out(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    fn pause(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
    fn stack(&mut self) -> anyhow::Result<Vec<crate::code::debugger::Frame>> {
        Ok(Vec::new())
    }
    fn locals(&mut self, _level: u64) -> anyhow::Result<Vec<crate::code::debugger::Local>> {
        Ok(Vec::new())
    }
    fn evaluate(&mut self, _level: u64, _expression: &str) -> anyhow::Result<String> {
        Ok(String::new())
    }
    fn instance(&mut self, _level: u64, _handle: &str) -> Option<String> {
        None
    }
}

#[test]
fn late_attach_resumes_only_own_process() {
    use std::sync::atomic::Ordering::Relaxed;
    if !crate::code::debugger::support().available {
        eprintln!("no Rust debugger; skipping");
        return;
    }
    let (host, _probe, _root) = mount("late-attach");
    let debugger = |pid| {
        let resumed = std::sync::Arc::default();
        let held = StoppedDebugger {
            pid,
            resumed: std::sync::Arc::clone(&resumed),
        };
        (Box::new(held), resumed)
    };
    let (client, client_resumed) = debugger(1);
    let (server, server_resumed) = debugger(2);
    {
        let mut playtest = host.playtest.borrow_mut();
        playtest.pretend_running(true);
        playtest.set_debug_launch(Some("{}".into()));
        playtest.pretend_process("Server", 2);
    }
    let (tx, answer) = std::sync::mpsc::channel();
    {
        let mut code = host.code.borrow_mut();
        code.debuggers.insert("Client".into(), client);
        code.attaching.insert(
            "Server".into(),
            crate::code::debugger::Attaching { pid: 2, answer },
        );
    }

    host.invoke("debugger.poll", &Value::Null).unwrap();
    assert!(!host.code.borrow().debuggers.contains_key("Server"));

    tx.send(Ok(server as _)).expect("still awaited");
    host.invoke("debugger.poll", &Value::Null).unwrap();
    assert!(host.code.borrow().debuggers.contains_key("Server"));
    assert_eq!(server_resumed.load(Relaxed), 1);
    assert_eq!(client_resumed.load(Relaxed), 0, "it was paused");
}

#[test]
fn rust_game_stops_at_breakpoint_in_debugger() {
    if !crate::code::debugger::support().available
        || std::process::Command::new("rustc")
            .arg("--version")
            .output()
            .is_err()
    {
        eprintln!("no Rust debugger or rustc; skipping");
        return;
    }
    let (host, _probe, root) = mount("debug");
    let source = root.join("game/src/tick.rs");
    std::fs::write(
        &source,
        "fn tick(count: u64) -> u64 {\n    let doubled = count * 2;\n    doubled + 1\n}\n\nfn main() {\n    let mut total = 0;\n    for count in 0.. {\n        total = tick(count);\n        std::thread::sleep(std::time::Duration::from_millis(5));\n        if total == u64::MAX { break; }\n    }\n}\n",
    )
    .unwrap();
    let exe = root.join(format!("tick-program{}", std::env::consts::EXE_SUFFIX));
    assert!(
        std::process::Command::new("rustc")
            .args(["-g", "-C", "opt-level=0", "-o"])
            .arg(&exe)
            .arg(&source)
            .status()
            .unwrap()
            .success()
    );
    let mut program = Program(std::process::Command::new(&exe).spawn().unwrap());
    {
        let mut playtest = host.playtest.borrow_mut();
        playtest.pretend_running(true);
        playtest.set_debug_launch(Some("{}".into()));
        playtest.pretend_process("Client", program.0.id());
    }
    let file = host
        .code
        .borrow_mut()
        .files
        .as_mut()
        .map(|files| files.id(&source))
        .unwrap();
    let on = host
        .invoke("debugger.toggle", &json!({ "id": file, "line": 2 }))
        .unwrap();
    assert_eq!(on, json!(true), "a breakpoint on a Rust file");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let paused = loop {
        let polled = host.invoke("debugger.poll", &Value::Null).unwrap();
        if let Some(event) = polled["events"]
            .as_array()
            .and_then(|events| events.iter().find(|event| event["event"] == "paused"))
        {
            break event["paused"].clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the breakpoint was not hit"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    };
    assert_eq!(paused["process"], "Client");
    assert_eq!(paused["reason"], "breakpoint");
    assert_eq!(
        paused["frames"][0]["id"],
        json!(file),
        "the pause names the file: {paused}"
    );
    assert_eq!(paused["frames"][0]["class"], "ModuleScript");
    assert_eq!(paused["frames"][0]["line"], 2);
    let state = host.invoke("debugger.state", &Value::Null).unwrap();
    let row = &state["breakpoints"][0];
    assert_eq!(row["class"], "ModuleScript");
    assert_eq!(row["path"], "game/src/tick.rs");
    assert_eq!(row["landed"], 2);
    let scopes = host
        .invoke(
            "debugger.scopes",
            &json!({ "process": "Client", "frame": 0 }),
        )
        .unwrap();
    let locals = host
        .invoke(
            "debugger.variables",
            &json!({ "process": "Client", "reference": scopes[0]["reference"] }),
        )
        .unwrap();
    assert!(
        locals
            .as_array()
            .unwrap()
            .iter()
            .any(|local| local["name"] == "count"),
        "{locals}"
    );
    let value = host
        .invoke(
            "debugger.evaluate",
            &json!({ "process": "Client", "frame": 0, "expression": "count * 0 + 7" }),
        )
        .unwrap();
    assert_eq!(value["value"], "7");
    host.invoke("debugger.remove", &json!({ "id": file }))
        .unwrap();
    let going = host
        .invoke(
            "debugger.control",
            &json!({ "op": "continue", "process": "Client" }),
        )
        .unwrap();
    assert_eq!(going, json!(true));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let polled = host.invoke("debugger.poll", &Value::Null).unwrap();
        if polled["events"]
            .as_array()
            .is_some_and(|events| events.iter().any(|event| event["event"] == "continued"))
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "it did not go on");
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    host.playtest.borrow_mut().pretend_running(false);
    let _ = host.invoke("debugger.poll", &Value::Null);
    assert!(
        host.code.borrow().debuggers.is_empty(),
        "the debugger lets go when the run ends"
    );
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(
        program.0.try_wait().unwrap().is_none(),
        "the program runs on"
    );
}

#[test]
fn f9_in_rust_file_sets_breakpoint() {
    let (host, mut probe, _root) = mount("f9");
    assert!(probe.press("Code_game/src/server.rs", 2));
    assert!(probe.press("Code_game/src/server.rs", 6));
    assert!(probe.holds("CodeSurface"), "open in the editor");
    probe.press_key("F9", false, false, false, None, 6);
    let state = host.invoke("debugger.state", &Value::Null).unwrap();
    let rows = state["breakpoints"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{state}");
    assert_eq!(rows[0]["class"], "Script");
    assert_eq!(rows[0]["path"], "game/src/server.rs");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn huge_rust_file_opens_without_timeout() {
    let (_host, mut probe, root) = mount("huge");
    let body = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../luau-vm/src/native/translate.rs"
    ))
    .unwrap();
    let mut text = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    for _ in 0..3 {
        text.push_str(&body);
    }
    std::fs::write(root.join("game/src/server.rs"), text).unwrap();
    assert!(probe.press("Code_game/src/server.rs", 2));
    assert!(probe.press("Code_game/src/server.rs", 30));
    assert!(probe.holds("CodeSurface"), "the file is open in the editor");
    probe.press_key("End", true, false, false, None, 2);
    probe.type_text("\n/* opened\n", 10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn astra_and_rust_explorer_capture() {
    use asterune_game_core::instance::ClassId;
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let mut project = test_support::scratch_project("studio-astra-capture", "Orbit");
    let find = |project: &crate::project::StudioProject, path: &str| {
        let arena = project.document().arena();
        arena
            .iter()
            .find(|node| arena.full_name(node.id).as_deref() == Some(path))
            .map(|node| node.id)
            .unwrap()
    };
    for (service, class, name) in [
        ("Server", ClassId::Script, "Main"),
        ("Client", ClassId::Script, "Controls"),
        ("Shared", ClassId::ModuleScript, "Config"),
    ] {
        let parent = find(&project, service);
        let id = project
            .document_mut()
            .insert_instance(class, Some(parent))
            .unwrap();
        project.document_mut().rename(id, name).unwrap();
    }
    let main = find(&project, "Server.Main");
    let util = project
        .document_mut()
        .insert_instance(ClassId::ModuleScript, Some(main))
        .unwrap();
    project.document_mut().rename(util, "Combat").unwrap();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    for service in ["Server", "Client", "Shared", "Server.Main"] {
        let id = host
            .invoke("document.findPath", &json!({ "path": service }))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        assert!(probe.press(&format!("Row_{id}"), 2));
        assert!(probe.press(&format!("Row_{id}"), 6));
        std::thread::sleep(std::time::Duration::from_millis(450));
    }
    for _ in 0..3 {
        probe.step(2);
        probe.capture();
    }
    if let Some(rgba) = probe.rgba.take() {
        image::RgbaImage::from_raw(1600, 900, rgba)
            .unwrap()
            .save(dir.join("explorer-astra.png"))
            .unwrap();
    }
}

#[test]
#[ignore = "builds and plays tests/projects/teams-and-score; needs Cargo, a Rust debugger (gdb on Linux) and a display"]
fn rust_game_studio_workflow() {
    fn copy_project(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let name = entry.file_name();
            if [".asterune", ".cargo", "target"]
                .iter()
                .any(|skip| name == *skip)
            {
                continue;
            }
            let path = entry.path();
            if path.is_dir() {
                copy_project(&path, &to.join(&name));
            } else {
                std::fs::copy(&path, to.join(&name)).unwrap();
            }
        }
    }
    let _process = asterune_engine::GpuLease::acquire();
    asterune_log::init(asterune_log::Config {
        program: "studio".into(),
        product: "first hour".into(),
        directory: None,
        header: Vec::new(),
        filter: Some("info".into()),
        console: asterune_log::Console::Auto,
    });
    let root = asterune_platform::fs::temp_dir().join(format!(
        "asterune-first-hour-{}",
        asterune_platform::process_id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-{}.json",
        asterune_platform::process_id()
    ))));
    crate::settings::set(crate::settings::PLAYTEST_RESTART_ON_EDIT, &json!(true)).unwrap();
    copy_project(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/projects/teams-and-score"),
        &root,
    );
    let sdk = asterune_build::native::Sdk::locate().expect("the SDK");
    let native = asterune_build::native::NativeProject::open(&root).expect("a Rust project");
    asterune_build::native::set_up(&native, &sdk).expect("set up");
    let project = crate::StudioProject::open(&root).expect("open it");
    let host = StudioHost::new(project);
    let mut said: Vec<String> = Vec::new();
    let pump = |host: &Rc<StudioHost>, said: &mut Vec<String>| {
        for event in asterune_engine::HostBridge::poll(host.as_ref()) {
            if let Some(line) = event.get("text").and_then(Value::as_str) {
                eprintln!("  | {}", line.lines().next().unwrap_or(""));
                said.push(line.to_owned());
            }
        }
    };
    let wait = |host: &Rc<StudioHost>,
                said: &mut Vec<String>,
                seconds: u64,
                done: &dyn Fn(&[String]) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
        while std::time::Instant::now() < deadline {
            pump(host, said);
            if done(said) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        false
    };
    let says =
        |text: &'static str| move |said: &[String]| said.iter().any(|line| line.contains(text));
    let file = |host: &Rc<StudioHost>, path: &str| {
        host.code()
            .files
            .as_mut()
            .map(|files| files.id(&root.join(path)))
            .unwrap()
    };
    let save = |host: &Rc<StudioHost>, path: &str, edit: &dyn Fn(String) -> String| {
        let text = edit(std::fs::read_to_string(root.join(path)).unwrap());
        let id = file(host, path);
        host.invoke("code.save", &json!({ "id": id, "text": text }))
            .expect("save");
    };
    let play = |host: &Rc<StudioHost>, debug: bool| {
        host.invoke(
            "process.playtest",
            &json!({ "action": "start", "debug": debug }),
        )
        .expect("play");
    };
    let stop = |host: &Rc<StudioHost>, said: &mut Vec<String>| {
        let _ = host.invoke("process.playtest", &json!({ "action": "stop" }));
        wait(host, said, 20, &|_| {
            !host.playtest.borrow_mut().is_running()
        });
    };

    play(&host, false);
    assert!(
        wait(&host, &mut said, 900, &says("the hill is ready")),
        "the first Play built and started the game"
    );

    save(&host, "game/src/server.rs", &|text| {
        text.replace(
            "Color::from_rgb(240, 200, 90)",
            "Color::from_rgb(120, 200, 255)",
        )
    });
    assert!(
        wait(&host, &mut said, 240, &says("Rebuilt with your edit")),
        "the edited game restarted from its snapshot"
    );
    let ready = said
        .iter()
        .filter(|line| line.contains("the hill is ready"))
        .count();
    assert_eq!(ready, 1, "the restored game did not build the hill again");

    save(&host, "game/src/server.rs", &|text| {
        text.replace(
            "    app.add_systems(Stage::Update, score)?;",
            "    app.add_systems(Stage::Update, (score, boom))?;",
        ) + "\nfn boom() {\n    panic!(\"the walkthrough's panic\");\n}\n"
    });
    assert!(
        wait(&host, &mut said, 600, &says("the walkthrough's panic")),
        "the panic reached Output"
    );
    assert!(
        said.iter().any(|line| line.contains("game/src/server.rs:")),
        "Output names where it panicked"
    );
    std::thread::sleep(std::time::Duration::from_secs(1));
    pump(&host, &mut said);
    assert!(
        host.playtest.borrow_mut().is_running(),
        "the game went on after the panic"
    );
    stop(&host, &mut said);
    save(&host, "game/src/server.rs", &|text| {
        text.replace("(score, boom)", "score").replace(
            "\nfn boom() {\n    panic!(\"the walkthrough's panic\");\n}\n",
            "",
        )
    });

    host.invoke("tests.run", &json!({})).expect("run the tests");
    let finished = wait(&host, &mut said, 900, &|_| {
        let state = host.invoke("tests.state", &Value::Null).unwrap();
        state["running"] != json!(true)
            && state["cases"]
                .as_array()
                .is_some_and(|cases| !cases.is_empty())
    });
    assert!(finished, "the tests ran");
    let state = host.invoke("tests.state", &Value::Null).unwrap();
    let cases = state["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 2, "{state}");
    assert!(
        cases.iter().all(|case| case["outcome"] == "passed"),
        "{state}"
    );

    if crate::code::debugger::support().available {
        let server = file(&host, "game/src/server.rs");
        let text = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
        let line = text
            .lines()
            .position(|line| line.contains("joined {side}"))
            .unwrap()
            + 1;
        host.invoke("debugger.toggle", &json!({ "id": server, "line": line }))
            .expect("a breakpoint");
        play(&host, true);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
        let paused = loop {
            pump(&host, &mut said);
            let polled = host.invoke("debugger.poll", &Value::Null).unwrap();
            if let Some(event) = polled["events"]
                .as_array()
                .and_then(|events| events.iter().find(|event| event["event"] == "paused"))
            {
                break event["paused"].clone();
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the breakpoint was not hit"
            );
            std::thread::sleep(std::time::Duration::from_millis(30));
        };
        assert_eq!(paused["frames"][0]["id"], json!(server), "{paused}");
        assert_eq!(paused["frames"][0]["line"], json!(line), "{paused}");
        host.invoke("debugger.remove", &json!({ "id": server }))
            .unwrap();
        let _ = host.invoke(
            "debugger.control",
            &json!({ "op": "continue", "process": paused["process"] }),
        );
        stop(&host, &mut said);
    } else {
        eprintln!("no Rust debugger: the breakpoint step is skipped");
    }

    let out = root.join("exported");
    let host_target = crate::ExportTarget::host().expect("a host target");
    let exported = host.invoke(
        "export.run",
        &json!({ "targets": [host_target.key()], "name": "Teams and Score", "directory": out.to_string_lossy() }),
    );
    assert!(exported.is_ok(), "the export: {exported:?}");
    assert!(
        std::fs::read_dir(&out).is_ok_and(|mut entries| entries.next().is_some()),
        "the export wrote the game"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn live_edit_warns_once_when_restart_disabled() {
    let (host, mut probe, root) = mount("restart-off");
    assert!(
        !crate::settings::enabled(crate::settings::PLAYTEST_RESTART_ON_EDIT),
        "off by default"
    );
    host.playtest.borrow_mut().pretend_running(true);
    let id = host
        .code()
        .files
        .as_mut()
        .map(|files| files.id(&root.join("game/src/server.rs")))
        .unwrap();
    let hints = |_: &mut ShellProbe| {
        host.poll_all()
            .into_iter()
            .filter(|event| {
                event["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("Restart on edit"))
            })
            .count()
    };
    let text = std::fs::read_to_string(root.join("game/src/server.rs")).unwrap();
    host.invoke(
        "code.save",
        &json!({ "id": id, "text": format!("{text}\n// one\n") }),
    )
    .unwrap();
    let first = hints(&mut probe);
    host.invoke(
        "code.save",
        &json!({ "id": id, "text": format!("{text}\n// two\n") }),
    )
    .unwrap();
    let second = hints(&mut probe);
    assert_eq!((first, second), (1, 0), "said once a run");
    host.playtest.borrow_mut().pretend_running(false);
}

#[test]
fn code_explorer_feature_builds_reveals_opens_and_moves() {
    super::tasks::run_feature_spec(include_str!("code_feature.astra"), "code_feature");
}

#[test]
#[ignore = "needs rust-analyzer; writes captures with ASTERUNE_CAPTURE=<dir>"]
fn rust_completion_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    if crate::code::toolchain::analyzer().is_none() {
        eprintln!("rust-analyzer is not installed; nothing to capture");
        return;
    }
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let project = test_support::scratch_project("studio-code-completion-capture", "Orbit");
    let root = project.root().to_path_buf();
    crate::home::projects::make_rust(&root).unwrap();
    std::fs::write(
        root.join("game/src/shared.rs"),
        "//! What every role runs.\n\nuse asterune::prelude::*;\n\npub fn install(app: &mut App) -> Result {\n    let names: Vec<String> = Vec::new();\n    \n    Ok(())\n}\n",
    )
    .unwrap();
    let host = StudioHost::new(project);
    host.code().allow_analyzer();
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).unwrap();
    assert!(probe.press("Code_game/src/shared.rs", 2));
    assert!(probe.press("Code_game/src/shared.rs", 6));
    probe.step(20);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
            eprintln!("wrote {name}");
        }
    };
    let surface = probe.rect("CodeSurface").expect("code surface");
    let at = |line: usize, column: usize| {
        (
            surface[0] + 10.0 + (column as f32 - 1.0) * 7.8 + 2.0,
            surface[1] + (line as f32 - 1.0) * 20.0 + 10.0,
        )
    };
    probe.mouse_down(at(7, 6), 1);
    probe.mouse_up(2);
    std::thread::sleep(std::time::Duration::from_millis(450));
    let started = std::time::Instant::now();
    let mut ready = false;
    while started.elapsed() < std::time::Duration::from_secs(900) {
        probe.type_text("names.", 2);
        for _ in 0..40 {
            host.pump_code();
            probe.step(1);
            std::thread::sleep(std::time::Duration::from_millis(50));
            if probe.names_with_prefix("CompletionItem_").len() > 3 {
                ready = true;
                break;
            }
        }
        if ready {
            break;
        }
        probe.press_key("Escape", false, false, false, None, 1);
        for _ in 0..6 {
            probe.press_key("Backspace", false, false, false, None, 1);
        }
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
    assert!(ready, "rust-analyzer answered");
    shoot(&mut probe, "rust-completion-00-vec.png");
    probe.type_text("ext", 2);
    for _ in 0..20 {
        host.pump_code();
        probe.step(1);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    shoot(&mut probe, "rust-completion-01-docs.png");
    if let Some(list) = probe.rect("CompletionList") {
        probe.scroll_at((list[0] + 40.0, list[1] + 40.0), -1.0, 4);
    }
    shoot(&mut probe, "rust-completion-02-wheel.png");
    if let Some(docs) = probe.rect("PopupDocsArea") {
        probe.scroll_at((docs[0] + 40.0, docs[1] + 40.0), -3.0, 4);
    }
    shoot(&mut probe, "rust-completion-03-docs-scrolled.png");
    probe.press_key("Escape", false, false, false, None, 2);
    for _ in 0..9 {
        probe.press_key("Backspace", false, false, false, None, 1);
    }
    probe.type_text("app.", 2);
    for _ in 0..60 {
        host.pump_code();
        probe.step(1);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    shoot(&mut probe, "rust-completion-04-app.png");
    probe.press_key("Escape", false, false, false, None, 2);
    let (x, y) = at(6, 17);
    probe.mouse_move((x, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.mouse_move((x + 1.0, y), 2);
    for _ in 0..40 {
        host.pump_code();
        probe.step(1);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    shoot(&mut probe, "rust-completion-05-hover.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn shared_project_needs_trust_in_collaborators() {
    let folder = asterune_testkit::scratch("trust-shared-code");
    crate::session::pin_state_for_test(Some(folder.join("state")));
    let root = crate::home::projects::create(
        "Castle",
        &folder,
        "baseplate",
        asterune_build::Language::Rust,
    )
    .unwrap();
    let mount = || {
        let host = StudioHost::new(crate::StudioProject::open(&root).unwrap());
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let probe = shell::probe(&config(), bridge, (1600, 900), 60, false).unwrap();
        (host, probe)
    };
    assert!(!mount().1.holds("CodeTrust"), "Studio made it");
    std::fs::write(crate::code::trust::share_link(&root), "{}").unwrap();
    let (_host, mut probe) = mount();
    let asked = probe.text_under("CodeTrustText").join(" ");
    assert!(asked.contains("Anyone who can edit"), "{asked}");
    assert!(probe.press("CodeTrustButton", 60));
    assert!(!probe.holds("CodeTrust"), "{:?}", probe.logs);
    assert!(crate::code::trust::trusted(&root));
    crate::session::pin_state_for_test(None);
}

#[test]
fn astra_project_is_trusted_from_settings() {
    let folder = asterune_testkit::scratch("trust-astra");
    crate::session::pin_state_for_test(Some(folder.join("state")));
    let project = crate::StudioProject::create(folder.join("Orbs"), "Orbs").unwrap();
    let root = project.root().to_path_buf();
    let manifest = std::fs::read(root.join("asterune.json")).unwrap();
    let host = StudioHost::new(project);
    let trusted = |state: &Value| state["application"]["trusted"].as_bool().unwrap();
    assert!(!trusted(
        &host.invoke("settings.state", &Value::Null).unwrap()
    ));
    for wanted in [true, false] {
        let state = host
            .invoke("project.setTrusted", &json!({ "trusted": wanted }))
            .unwrap();
        assert_eq!(trusted(&state), wanted);
        assert_eq!(crate::code::trust::trusted(&root), wanted);
    }
    assert_eq!(
        std::fs::read(root.join("asterune.json")).unwrap(),
        manifest,
        "a project never says it is trusted"
    );
    crate::session::pin_state_for_test(None);
}
