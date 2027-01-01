use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::home::launch::{self, Launch};
use crate::home::projects;
use crate::studio_assets::STUDIO_MAIN;
use crate::{session, test_support};

fn scratch_project(tag: &str, name: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-home-{tag}"), name)
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

struct Session {
    host: Rc<StudioHost>,
    probe: ShellProbe,
    state: std::path::PathBuf,
    others: Vec<std::path::PathBuf>,
}

impl Session {
    fn new(tag: &str) -> Self {
        let state = asterune_testkit::scratch(&format!("menu-{tag}"));
        session::pin_state_for_test(Some(state.clone()));
        launch::set_next(None);
        let host = StudioHost::new(scratch_project(tag, "Current Game"));
        let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
        let probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
            .expect("mount the Studio interface");
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        Self {
            host,
            probe,
            state,
            others: Vec::new(),
        }
    }

    fn other(&mut self, name: &str) -> std::path::PathBuf {
        let project = scratch_project(&format!("other-{}", self.others.len()), name);
        projects::record(project.root()).unwrap();
        let root = asterune_fs::canonicalize(project.root()).unwrap();
        self.others.push(root.clone());
        root
    }

    fn open_menu(&mut self) {
        assert!(
            self.probe.press("ProjectButton", 4),
            "the project's name is a button"
        );
        assert!(self.probe.holds("MenuEntry_home"), "{:?}", self.probe.logs);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let root = self.host.project.borrow().root().to_path_buf();
        session::pin_state_for_test(None);
        launch::set_next(None);
        let _ = std::fs::remove_dir_all(root);
        let _ = std::fs::remove_dir_all(&self.state);
        for other in &self.others {
            let _ = std::fs::remove_dir_all(other);
        }
    }
}

#[test]
fn project_menu_lists_home_new_open_and_other_projects() {
    let mut session = Session::new("lists");
    session.other("Kart Racer");
    projects::record(session.host.project.borrow().root()).unwrap();
    session.open_menu();
    for entry in [
        "MenuEntry_new",
        "MenuEntry_open",
        "MenuEntry_recent",
        "MenuEntry_reveal",
    ] {
        assert!(session.probe.holds(entry), "{entry}");
    }
    let recent = session.host.invoke("home.recent", &Value::Null).unwrap();
    let names: Vec<&str> = recent["recent"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert_eq!(names, ["Kart Racer"]);
}

#[test]
fn clean_project_returns_home_immediately() {
    let mut session = Session::new("home");
    session.open_menu();
    assert!(session.probe.press("MenuEntry_home", 6));
    assert_eq!(
        launch::next(),
        Some(Launch::Home {
            new_project: false,
            notice: None
        })
    );
    assert!(session.probe.window_closed());
}

#[test]
fn unsaved_exit_prompt_allows_cancellation() {
    let mut session = Session::new("unsaved");
    session
        .host
        .invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject",  } }),
        )
        .unwrap();
    session.probe.step(10);
    session.open_menu();
    assert!(session.probe.press("MenuEntry_new", 6));
    assert!(
        session.probe.holds("UnsavedChangesDialog"),
        "{:?}",
        session.probe.logs
    );
    assert!(
        session
            .probe
            .text_under("UnsavedChangesDialog")
            .iter()
            .any(|text| text == "Save changes before leaving?"),
        "{:?}",
        session.probe.text_under("UnsavedChangesDialog")
    );
    assert!(!session.probe.window_closed());

    assert!(session.probe.press("SessionCancel", 6));
    assert_eq!(
        launch::next(),
        None,
        "Cancel stays, and nothing opens later"
    );
    assert!(!session.probe.window_closed());

    session.open_menu();
    assert!(session.probe.press("MenuEntry_new", 6));
    assert!(session.probe.press("SessionDiscard", 6));
    assert_eq!(
        launch::next(),
        Some(Launch::Home {
            new_project: true,
            notice: None
        })
    );
    assert!(session.probe.window_closed());
}

#[test]
fn cancelling_close_after_switch_clears_pending_launch() {
    let mut session = Session::new("switch-close");
    session
        .host
        .invoke(
            "document.command",
            &json!({ "command": { "command": "insertObject",  } }),
        )
        .unwrap();
    session.probe.step(10);
    session.open_menu();
    assert!(session.probe.press("MenuEntry_new", 6));
    session.probe.key("KeyQ", true, false, 3);
    assert!(session.probe.press("SessionCancel", 6));
    assert_eq!(launch::next(), None);
    assert!(!session.probe.window_closed());
}

#[test]
fn project_folder_selection_opens_studio() {
    let mut session = Session::new("chosen");
    let kart = session.other("Kart Racer");
    session.host.push(json!({
        "kind": "projectChosen",
        "path": session.state,
        "project": false,
    }));
    session.probe.step(6);
    assert_eq!(
        launch::next(),
        None,
        "a folder that is not a project is refused"
    );
    assert!(!session.probe.window_closed());

    session
        .host
        .push(json!({ "kind": "projectChosen", "path": kart, "project": true }));
    session.probe.step(6);
    assert_eq!(launch::next(), Some(Launch::Open { path: kart }));
    assert!(session.probe.window_closed());
}

#[test]
fn project_switch_rejects_nonproject_folder() {
    let session = Session::new("refused");
    let error = session
        .host
        .invoke(
            "home.leave",
            &json!({ "to": "open", "path": session.state }),
        )
        .unwrap_err();
    assert!(error.message.contains("No asterune.json found"), "{error}");
    assert_eq!(launch::next(), None);
}

#[test]
#[ignore]
fn project_menu_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the project menu capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let state = asterune_testkit::scratch("menu-capture");
    session::pin_state_for_test(Some(state.clone()));
    let mut others = Vec::new();
    for (index, name) in ["Kart Racer", "Space Race", "Tower Defense"]
        .iter()
        .enumerate()
    {
        let project = scratch_project(&format!("capture-{index}"), name);
        projects::record(project.root()).unwrap();
        others.push(project.root().to_path_buf());
    }
    let host = StudioHost::new(scratch_project("capture", "Current Game"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the project menu capture");
        return;
    }
    assert!(probe.press("ProjectButton", 6));
    if let Some([x, y, w, h]) = probe.rect("MenuEntry_recent") {
        probe.mouse_move((x + w / 2.0, y + h / 2.0), 20);
    }
    probe.step(12);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let path = dir.join("project-menu.png");
        image::RgbaImage::from_raw(1600, 900, rgba)
            .unwrap()
            .save(&path)
            .unwrap();
        eprintln!("wrote {}", path.display());
    }
    let root = host.project.borrow().root().to_path_buf();
    drop(host);
    session::pin_state_for_test(None);
    for path in others.into_iter().chain([root, state]) {
        let _ = std::fs::remove_dir_all(path);
    }
}
