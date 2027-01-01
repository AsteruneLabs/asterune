use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::session::history;
use crate::session::recovery::Recovery;
use crate::studio_assets::STUDIO_MAIN;
use crate::{library, session, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-session-{tag}"), "Scratch")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount_project(project: StudioProject) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

fn insert_part(host: &StudioHost) {
    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insertObject",  } }),
    )
    .expect("a part goes in");
}

fn parts(host: &StudioHost) -> usize {
    host.project
        .borrow()
        .document()
        .arena()
        .iter()
        .filter(|node| node.name == "Block")
        .count()
}

fn root_of(host: &StudioHost) -> std::path::PathBuf {
    host.project.borrow().root().to_path_buf()
}

fn scene_files(root: &std::path::Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut files: Vec<_> = asterune_fs::tree::Walk::new(root.join("places"))
        .flatten()
        .filter(|entry| entry.kind() == asterune_fs::tree::Kind::File)
        .map(|entry| {
            (
                entry.path().to_path_buf(),
                std::fs::read(entry.path()).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

#[test]
fn clean_window_closes_without_prompt() {
    let (host, mut probe) = mount_project(scratch_project("clean-close"));
    assert!(probe.request_close(10), "the host takes the request up");
    assert!(
        probe.window_closed(),
        "nothing to ask about: the window closes"
    );
    assert!(!probe.holds("UnsavedChangesDialog"));
    let root = root_of(&host);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn unsaved_close_prompt_handles_all_choices() {
    let (host, mut probe) = mount_project(scratch_project("dirty-close"));
    insert_part(&host);
    probe.step(10);
    assert!(probe.request_close(10));
    assert!(probe.holds("UnsavedChangesDialog"), "{:?}", probe.logs);
    assert!(!probe.window_closed());
    assert!(
        !probe.close_pending(),
        "the interface answered: it is asking"
    );

    assert!(probe.press("SessionCancel", 10));
    assert!(!probe.holds("UnsavedChangesDialog"));
    assert!(!probe.window_closed());
    assert!(host.project.borrow().is_dirty());

    assert!(probe.request_close(10));
    assert!(probe.press("SessionSave", 1), "{:?}", probe.logs);
    assert!(
        probe.step_until(10.0, |probe| probe.window_closed()),
        "{:?}",
        probe.logs
    );
    assert!(!host.project.borrow().is_dirty(), "saved before closing");
    let root = root_of(&host);
    let reopened = StudioProject::open(&root).unwrap();
    assert_eq!(
        reopened
            .document()
            .arena()
            .iter()
            .filter(|node| node.name == "Block")
            .count(),
        parts(&host),
        "what was saved is what reopens"
    );
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn discard_closes_without_saving_scene() {
    let (host, mut probe) = mount_project(scratch_project("discard-close"));
    let root = root_of(&host);
    let before = scene_files(&root);
    insert_part(&host);
    probe.step(10);
    assert!(probe.request_close(10));
    assert!(probe.press("SessionDiscard", 10));
    assert!(probe.window_closed());
    assert_eq!(scene_files(&root), before);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn window_title_marks_unsaved_work() {
    let (host, mut probe) = mount_project(scratch_project("title"));
    probe.step(5);
    insert_part(&host);
    probe.step(10);
    let title = probe.window_title();
    assert!(title.starts_with("● "), "{title:?}");
    let root = root_of(&host);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn crash_recovery_offers_and_restores_snapshot() {
    let project = scratch_project("recovery");
    let root = project.root().to_path_buf();
    let recovered = {
        let host = StudioHost::new(project);
        insert_part(&host);
        insert_part(&host);
        let overlay = host.project.borrow().recovery_overlay().unwrap();
        drop(host);
        overlay
    };
    let project = StudioProject::open(&root).unwrap();

    let state = asterune_testkit::scratch("recovery-state");
    session::pin_state_for_test(Some(state.clone()));
    let recovery = Recovery::for_project(&root).unwrap();
    recovery
        .write("main", "Scratch", &recovered, Default::default(), "crash")
        .unwrap();
    let meta_path = state
        .join("recovery")
        .join(session::project_key(&root))
        .join("main.json");
    let mut meta: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&meta_path).unwrap()).unwrap();
    meta["pid"] = json!(u32::MAX - 3);
    std::fs::write(&meta_path, serde_json::to_vec(&meta).unwrap()).unwrap();

    let (host, mut probe) = mount_project(project);
    probe.step(10);
    assert!(probe.holds("RecoveryDialog"), "{:?}", probe.logs);
    assert_eq!(parts(&host), 0);
    assert!(probe.press("RecoveryRestore", 10));
    assert!(!probe.holds("RecoveryDialog"));
    assert_eq!(parts(&host), 2, "the copy's parts are back");
    assert!(host.project.borrow().is_dirty(), "and unsaved, until Save");
    assert!(recovery.read("main").is_none(), "the copy is used up");

    let written = host
        .invoke("session.snapshot", &json!({ "buffers": {} }))
        .unwrap();
    assert_eq!(written["written"].as_array().map(Vec::len), Some(1));
    assert!(recovery.read("main").is_some());
    let none = json!({ "buffers": [] });
    host.invoke("session.snapshot", &none).unwrap();
    assert!(probe.request_close(10));
    assert!(probe.press("SessionDiscard", 10));
    assert!(
        recovery.read("main").is_none(),
        "a clean exit leaves no copy"
    );

    session::pin_state_for_test(None);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(state);
}

#[test]
fn panic_recovery_preserves_unsaved_edits() {
    let state = asterune_testkit::scratch("panic-state");
    session::pin_state_for_test(Some(state.clone()));
    let host = StudioHost::new(scratch_project("panic"));
    let root = root_of(&host);
    insert_part(&host);
    let held = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _host = host;
        panic!("a bug");
    }));
    assert!(held.is_err());
    let recovery = Recovery::for_project(&root).unwrap();
    let (meta, _) = recovery
        .read("main")
        .expect("the work was kept on the way down");
    assert_eq!(meta.reason, "crash");
    session::pin_state_for_test(None);
    let _ = std::fs::remove_dir_all(root);
    let _ = std::fs::remove_dir_all(state);
}

#[test]
fn scene_reload_prompts_only_on_conflicts() {
    let (host, mut probe) = mount_project(scratch_project("disk"));
    let root = root_of(&host);
    probe.step(5);
    let wait = |probe: &mut ShellProbe, done: &dyn Fn(&ShellProbe) -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !done(probe) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(100));
            probe.step(2);
        }
    };
    let history = host.project.borrow().document().history().len();
    for name in ["Block", "Block~2"] {
        std::fs::write(
            root.join(format!("scenes/main/{name}.json")),
            "{\n\t\"class\": \"Object\",\n\t\"name\": \"Block\"\n}\n",
        )
        .unwrap();
    }
    wait(&mut probe, &|_| parts(&host) == 2);
    assert_eq!(
        parts(&host),
        2,
        "the changed files came in: {:?}",
        probe.logs
    );
    assert!(!probe.holds("DiskChangedDialog"), "nothing to ask about");
    assert_eq!(
        host.project.borrow().document().history().len(),
        history + 1
    );
    host.invoke("project.save", &Value::Null).unwrap();

    let server = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::Server)
        .unwrap()
        .id;
    let script = host
        .project
        .borrow_mut()
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::Script, Some(server))
        .unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .rename(script, "Main")
        .unwrap();
    host.invoke("project.save", &Value::Null).unwrap();
    host.project
        .borrow_mut()
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source("print('mine')".into()),
        )
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    probe.step(5);
    let file = std::fs::read_dir(root.join("Server"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name().is_some_and(|name| {
                name.to_string_lossy().starts_with("Main.")
                    && name.to_string_lossy().ends_with(".astra")
            })
        })
        .expect("the script's file");
    std::fs::write(&file, "print('theirs')").unwrap();
    wait(&mut probe, &|probe| probe.holds("DiskChangedDialog"));
    assert!(probe.holds("DiskChangedDialog"), "{:?}", probe.logs);
    assert!(probe.holds("DiskFile_1"));
    assert!(probe.press("DiskFile_1", 5), "a file's choice switches");
    assert!(probe.press("DiskApply", 10));
    assert!(!probe.holds("DiskChangedDialog"));
    let source = match &host.project.borrow().document().arena().get(
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .find(|node| node.name == "Main")
            .unwrap()
            .id,
    ) {
        Some(node) => match &node.component {
            asterune_game_core::instance::InstanceComponent::Script(script) => {
                script.source.clone()
            }
            _ => String::new(),
        },
        None => String::new(),
    };
    assert_eq!(source, "print('theirs')", "theirs, as chosen");

    insert_part(&host);
    host.invoke("project.save", &Value::Null).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    probe.step(5);
    assert!(!probe.holds("DiskChangedDialog"), "a save is not reported");
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn save_history_restores_earlier_version() {
    let (host, mut probe) = mount_project(scratch_project("history"));
    let root = root_of(&host);
    insert_part(&host);
    host.invoke("project.save", &Value::Null).unwrap();
    insert_part(&host);
    host.invoke("project.save", &Value::Null).unwrap();
    assert_eq!(parts(&host), 2);
    let versions = history::list(&root);
    assert_eq!(versions.len(), 2, "each save kept what it replaced");

    probe.step(5);
    let opened = host.invoke("session.versions", &Value::Null).unwrap();
    assert_eq!(opened["versions"].as_array().map(Vec::len), Some(2));
    probe.step(2);
    assert!(probe.press("Ribbon_versionHistory", 10), "{:?}", probe.logs);
    assert!(probe.holds("VersionHistoryDialog"));
    assert!(probe.press("VersionRestore", 10), "{:?}", probe.logs);
    assert!(!probe.holds("VersionHistoryDialog"), "{:?}", probe.logs);
    assert_eq!(parts(&host), 1, "the place is back as it was one save ago");
    assert!(!host.project.borrow().is_dirty());
    assert_eq!(
        history::list(&root).len(),
        3,
        "and the restore can itself be undone"
    );
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn version_history_lists_offscreen_entries() {
    let (host, mut probe) = mount_project(scratch_project("history-long"));
    let root = root_of(&host);
    for _ in 0..9 {
        insert_part(&host);
        host.invoke("project.save", &Value::Null).unwrap();
    }
    let versions = history::list(&root);
    assert_eq!(versions.len(), 9);
    probe.step(5);
    assert!(probe.press("Ribbon_versionHistory", 10), "{:?}", probe.logs);
    for version in versions {
        let row = format!("Version_{}", version.id);
        assert!(probe.holds(&row), "{row}: {:?}", probe.logs);
    }
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ctrl_q_matches_close_button_prompt() {
    let (host, mut probe) = mount_project(scratch_project("ctrl-q"));
    insert_part(&host);
    probe.step(5);
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyQ", true, false, 10);
    probe.key("ControlLeft", false, false, 2);
    assert!(probe.holds("UnsavedChangesDialog"), "{:?}", probe.logs);
    assert!(probe.press("SessionCancel", 10));
    assert!(!probe.window_closed());
    let root = root_of(&host);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

fn source_of(host: &StudioHost, id: u64) -> String {
    host.invoke("document.source", &json!({ "id": id }))
        .ok()
        .and_then(|answer| answer["source"].as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[test]
fn dirty_script_tab_prompts_before_close() {
    let (host, mut probe, id) = super::editor::open_script("session-tab", "return 1\n", false);
    probe.type_text("-- edited\n", 4);
    probe.step(4);
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyW", true, false, 10);
    probe.key("ControlLeft", false, false, 2);
    assert!(probe.holds("UnsavedTabDialog"), "{:?}", probe.logs);
    assert!(probe.press("TabCancel", 10));
    assert!(!probe.holds("UnsavedTabDialog"));

    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyW", true, false, 10);
    probe.key("ControlLeft", false, false, 2);
    assert!(probe.press("TabSave", 10), "{:?}", probe.logs);
    assert!(
        source_of(&host, id).contains("-- edited"),
        "{:?}",
        source_of(&host, id)
    );

    host.invoke("document.select", &json!({ "ids": [id] }))
        .unwrap();
    probe.step(4);
    probe.key("Enter", false, false, 20);
    probe.type_text("-- thrown away\n", 4);
    probe.step(4);
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyW", true, false, 10);
    probe.key("ControlLeft", false, false, 2);
    assert!(probe.press("TabDiscard", 10), "{:?}", probe.logs);
    assert!(!source_of(&host, id).contains("thrown away"));
    let root = root_of(&host);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore]
fn session_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the session captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("capture"));
    let root = root_of(&host);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the session captures");
        return;
    }
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.step(12);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let path = dir.join(name);
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(&path)
                .unwrap();
            eprintln!("wrote {}", path.display());
        }
    };
    insert_part(&host);
    host.invoke("project.save", &Value::Null).unwrap();
    insert_part(&host);
    host.invoke("project.save", &Value::Null).unwrap();
    insert_part(&host);
    probe.step(5);
    assert!(probe.request_close(10));
    shot(&mut probe, "session-unsaved.png");
    assert!(probe.press("SessionCancel", 10));

    host.push(json!({ "kind": "recovery", "place": "main", "name": "Scratch", "ago": 300, "savedAt": 1_791_200_000u64, "scripts": 2, "reason": "crash" }));
    shot(&mut probe, "session-recovery.png");
    assert!(probe.press("RecoveryDiscard", 10));

    host.push(json!({ "kind": "diskChanged", "files": ["scenes/lobby/Map.json", "scenes/lobby/Main.server.astra", "Shared/Rules.astra"], "dirty": true }));
    shot(&mut probe, "session-disk.png");
    assert!(probe.press("DiskKeep", 10));

    assert!(probe.press("Ribbon_versionHistory", 10));
    shot(&mut probe, "session-history.png");
    let _ = probe.press("VersionCancel", 10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn model_is_stored_as_folder_from_explorer() {
    let mut project = scratch_project("store-as");
    let world = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == asterune_game_core::instance::ClassId::World)
        .unwrap()
        .id;
    let model = project
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::Object, Some(world))
        .unwrap();
    project.document_mut().rename(model, "Machine").unwrap();
    project
        .document_mut()
        .insert_object(
            asterune_game_core::instance::object::Recipe::Block,
            Some(model),
        )
        .unwrap();
    project.save().unwrap();
    let (host, mut probe) = mount_project(project);
    let root = root_of(&host);
    host.invoke("document.select", &json!({ "ids": [model] }))
        .unwrap();
    assert_eq!(
        host.invoke("document.subject", &Value::Null).unwrap()["storedAs"],
        "file"
    );
    probe.step(10);
    assert!(
        probe.right_click(&format!("Row_{model}"), 10),
        "{:?}",
        probe.logs
    );
    assert!(
        probe.press("MenuEntry_store-as-folder", 10),
        "{:?}",
        probe.logs
    );
    assert!(host.project.borrow().is_dirty());
    host.invoke("project.save", &Value::Null).unwrap();
    assert!(root.join("scenes/main/Machine/init.json").is_file());
    assert!(!root.join("scenes/main/Machine.json").exists());
    assert_eq!(
        host.invoke("document.subject", &Value::Null).unwrap()["storedAs"],
        "folder"
    );
    drop(host);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn session_feature_keeps_failed_save_open_and_ignores_stale_waiters() {
    super::tasks::run_feature_spec(include_str!("session_feature.astra"), "session_feature");
}

fn old_image(root: &std::path::Path) -> std::path::PathBuf {
    let image = library::root_of(root).join(format!("Images/imported/{}.png", "a".repeat(56)));
    std::fs::create_dir_all(image.parent().unwrap()).unwrap();
    std::fs::write(&image, b"old").unwrap();
    image
}

fn run_task(host: &StudioHost, task: crate::tasks::TaskId) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while host.tasks.borrow().is_live(task) {
        assert!(std::time::Instant::now() < until, "still running");
        host.pump_tasks();
        std::thread::yield_now();
    }
}

#[test]
fn opening_removes_images_of_old_imports() {
    let project = scratch_project("old-images");
    let image = old_image(project.root());
    let host = StudioHost::new(project);
    let task = host.remove_old_import_images().unwrap();
    run_task(&host, task);
    assert!(!image.exists());
    let told = host.poll().into_iter().any(|event| {
        event["kind"] == "output"
            && event["text"]
                .as_str()
                .is_some_and(|t| t.contains("1 unused"))
    });
    assert!(told, "the Output panel says what went");
}

#[test]
fn edit_during_scan_keeps_old_import_images() {
    let project = scratch_project("old-images-edited");
    let image = old_image(project.root());
    let host = StudioHost::new(project);
    let task = host.remove_old_import_images().unwrap();
    insert_part(&host);
    run_task(&host, task);
    assert!(image.exists());
}
