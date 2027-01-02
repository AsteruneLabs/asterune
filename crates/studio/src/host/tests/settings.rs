use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::gui::GuiLayoutStats;
use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;
use crate::project::APPLICATION_FILE;
use crate::studio_assets::STUDIO_MAIN;
use crate::{settings, test_support};

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Scratch")
}

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn mount(tag: &str, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    let host = StudioHost::new(scratch_project(tag));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

#[test]
#[ignore]
fn settings_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the settings captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    const W: u32 = 1600;
    const H: u32 = 900;
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let preferences = dir.join("studio-settings.json");
    let _ = std::fs::remove_file(&preferences);
    settings::pin_for_test(Some(preferences));
    let (_host, mut probe) = mount("settings-capture", true);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the settings captures");
        return;
    }
    let shot = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(W, H, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    assert!(probe.press("SettingsButton", 20), "{:?}", probe.logs);
    let only = asterune_env::SETTINGS_PAGES.string();
    for window in ["studio", "project"] {
        assert!(probe.press(&format!("Window_{window}"), 20), "{window}");
        let pages: Vec<String> = probe
            .elements
            .iter()
            .filter_map(|(name, _)| name.strip_prefix("Rail_").map(str::to_owned))
            .collect();
        for page in pages {
            if let Some(only) = &only
                && !only.split(',').any(|wanted| wanted == page)
            {
                continue;
            }
            assert!(probe.press(&format!("Rail_{page}"), 20), "{page}");
            probe.step(12);
            shot(&mut probe, &format!("settings-{page}.png"));
        }
    }
    assert!(probe.press("Window_studio", 20));
    if only.is_some() {
        assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
        return;
    }
    assert!(probe.press("Rail_graphics", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").expect("graphics scroller");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -400.0, 12);
    probe.step(8);
    shot(&mut probe, "settings-graphics-scrolled.png");
    assert!(probe.press("Rail_privacy", 20));
    assert!(probe.press("PrivacyLevelStep_3", 6));
    shot(&mut probe, "settings-privacy-moving.png");
    probe.step(30);
    shot(&mut probe, "settings-privacy-crashes.png");

    assert!(probe.set_text("SettingsSearchBox", "speed", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(12);
    shot(&mut probe, "settings-search.png");
    assert!(probe.submit("SettingsSearchBox", "key", 12));
    shot(&mut probe, "settings-search-keys.png");
    let [x, y, w, h] = probe.rect("SettingsBody").expect("search scroller");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 12);
    shot(&mut probe, "settings-search-keys-bottom.png");
    assert!(probe.set_text("SettingsSearchBox", "", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(8);

    assert!(probe.press("Rail_shortcuts", 20));
    assert!(probe.press("KeyButton_closeTab", 12), "{:?}", probe.logs);
    shot(&mut probe, "settings-shortcuts-recording.png");
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyS", true, false, 12);
    probe.key("ControlLeft", false, false, 4);
    shot(&mut probe, "settings-shortcuts-took.png");

    let [x, y, w, h] = probe.rect("SettingsBody").expect("shortcuts scroller");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 12);
    assert!(probe.holds("KeyButton_nextKeyframe"));
    shot(&mut probe, "settings-shortcuts-bottom.png");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), 30.0, 12);
    shot(&mut probe, "settings-shortcuts-middle.png");

    assert!(probe.press("Rail_appearance", 20));
    assert!(
        probe.press("Swatch_appearance.accent_teal", 20),
        "{:?}",
        probe.logs
    );
    probe.step(12);
    shot(&mut probe, "settings-accent-teal.png");

    assert!(
        probe.press("Tile_appearance.density_compact", 12),
        "{:?}",
        probe.logs
    );
    probe.step(8);
    shot(&mut probe, "settings-appearance-compact.png");
    assert!(probe.press("Tile_appearance.density_default", 12));
    assert!(probe.press("Rail_graphics", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").expect("graphics scroller");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 12);
    probe.step(8);
    shot(&mut probe, "settings-graphics-tuning.png");

    assert!(probe.press("Rail_advanced", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").expect("advanced scroller");
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 12);
    probe.step(12);
    shot(&mut probe, "settings-experiments.png");
    assert!(probe.press("Select_experiment.tab_motion", 12));
    shot(&mut probe, "settings-experiments-open.png");
    assert!(probe.press("Option_control", 12));
    assert!(probe.press("Rail_appearance", 20));

    assert!(probe.press("Theme_contrast", 20), "{:?}", probe.logs);
    assert!(probe.press("Rail_accessibility", 20));
    probe.step(12);
    shot(&mut probe, "settings-theme-contrast.png");
    assert!(probe.press("Rail_appearance", 20));
    assert!(probe.press("Swatch_appearance.accent_lime", 20));
    assert!(probe.press("Theme_paper", 20), "{:?}", probe.logs);
    assert!(probe.press("Rail_accessibility", 20));
    probe.step(12);
    shot(&mut probe, "settings-theme-paper-lime.png");
    assert!(probe.press("Rail_appearance", 20));
    assert!(probe.press("Swatch_appearance.accent_teal", 20));
    probe.step(12);
    shot(&mut probe, "settings-theme-paper.png");
    probe.key("Escape", false, false, 12);
    shot(&mut probe, "shell-theme-paper.png");

    assert!(probe.press("ProjectButton", 6));
    assert!(
        probe.press("MenuEntry_projectSettings", 20),
        "{:?}",
        probe.logs
    );
    let pages: Vec<String> = probe
        .elements
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("Rail_").map(str::to_owned))
        .collect();
    for page in pages {
        assert!(probe.press(&format!("Rail_{page}"), 20), "{page}");
        probe.step(12);
        shot(&mut probe, &format!("project-settings-{page}.png"));
    }
    settings::pin_for_test(None);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn instances(host: &StudioHost) -> usize {
    host.project.borrow().document().arena().iter().count()
}

#[test]
fn shortcuts_rebind_and_reset() {
    let preferences = asterune_testkit::scratch_path("settings-keys").with_extension("json");
    let _ = std::fs::remove_file(&preferences);
    settings::pin_for_test(Some(preferences.clone()));
    let mut project = scratch_project("settings-keys");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to duplicate");
    project.document_mut().set_selection(Some(part));
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");

    let find_duplicate = |probe: &mut ShellProbe| {
        assert!(probe.press("SettingsButton", 20));
        assert!(probe.press("Rail_shortcuts", 20));
        assert!(probe.set_text("SettingsSearchBox", "Duplicate", 4));
        std::thread::sleep(std::time::Duration::from_millis(250));
        probe.step(12);
    };
    find_duplicate(&mut probe);
    assert!(probe.press("KeyButton_duplicate", 12), "{:?}", probe.logs);
    assert!(probe.holds("KeyPrompt"), "the key button asks for keys");
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyB", true, false, 12);
    probe.key("ControlLeft", false, false, 2);
    assert!(!probe.holds("KeyPrompt"), "and stops once it has them");
    assert_eq!(
        settings::resolved()["keys.bindings"]["studio"]["duplicate"],
        json!("Ctrl+KeyB"),
        "the new key is remembered: {:?}",
        probe.logs
    );
    assert!(probe.press("SettingsClose", 12));

    let before = instances(&host);
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyB", true, false, 12);
    probe.key("ControlLeft", false, false, 2);
    assert_eq!(instances(&host), before + 1, "Ctrl+B duplicates now");
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyD", true, false, 12);
    probe.key("ControlLeft", false, false, 2);
    assert_eq!(instances(&host), before + 1, "and Ctrl+D no longer does");

    find_duplicate(&mut probe);
    assert!(probe.press("KeyReset_duplicate", 12), "{:?}", probe.logs);
    assert!(
        settings::resolved()["keys.bindings"]["studio"]
            .get("duplicate")
            .is_none(),
        "put back as it ships"
    );
    assert!(probe.press("SettingsClose", 12));
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyD", true, false, 12);
    probe.key("ControlLeft", false, false, 2);
    assert_eq!(instances(&host), before + 2, "Ctrl+D duplicates again");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    settings::pin_for_test(None);
    let _ = std::fs::remove_file(&preferences);
}

#[test]
fn physics_page_writes_axes_and_group_chips() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("settings-physics", false);
    assert!(probe.press("ProjectButton", 6));
    assert!(probe.press("MenuEntry_projectSettings", 20));
    assert!(probe.press("Rail_physics", 20), "{:?}", probe.logs);
    assert!(probe.submit("Field_Physics.GravityDirection_XBox", "1", 20));
    assert!(probe.submit("Field_Physics.CollisionGroupsBox", "Debris, Ghosts", 20));
    assert!(
        probe.holds("Tag_Physics.CollisionGroups_Ghosts"),
        "a pasted list adds each name"
    );
    assert!(probe.press("TagRemove_Physics.CollisionGroups_Debris", 20));
    let root = host.project.borrow().root().to_path_buf();
    let written: Value =
        serde_json::from_slice(&std::fs::read(root.join("settings.json")).expect("settings.json"))
            .expect("json");
    let physics = &written["Physics"];
    assert_eq!(physics["CollisionGroups"], json!(["Ghosts"]), "{written}");
    let direction: Vec<f64> = physics["GravityDirection"]
        .as_array()
        .expect("three axes")
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect();
    assert!(
        direction.len() == 3
            && direction[0] > 0.0
            && (direction[0] + direction[1]).abs() < 1e-4
            && direction[2] == 0.0,
        "X set, Y kept: {written}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn project_and_studio_settings_use_distinct_pages() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("settings-project", false);

    assert!(probe.press("ProjectButton", 6));
    assert!(
        probe.press("MenuEntry_projectSettings", 20),
        "{:?}",
        probe.logs
    );
    assert!(probe.holds("Rail_app") && probe.holds("Rail_vr") && probe.holds("Rail_multiplayer"));
    assert!(
        !probe.holds("Rail_general"),
        "no preferences in Project settings"
    );
    assert!(
        probe.submit("Field_app.versionBox", "1.4.2", 20),
        "{:?}",
        probe.logs
    );
    let root = host.project.borrow().root().to_path_buf();
    let written: Value =
        serde_json::from_slice(&std::fs::read(root.join(APPLICATION_FILE)).expect("asterune.json"))
            .expect("json");
    assert_eq!(written["app"]["version"], json!("1.4.2"), "{written}");
    assert!(probe.press("SettingsClose", 12));

    assert!(probe.press("SettingsButton", 20));
    assert!(!probe.holds("Rail_app"), "no project pages in Settings");
    for gone in ["world", "environment", "players", "project", "play"] {
        assert!(
            !probe.holds(&format!("Rail_{gone}")),
            "{gone} is not a page"
        );
    }
    assert!(probe.press("Rail_camera", 20));
    assert!(probe.press("Switch_camera.invertY", 20), "{:?}", probe.logs);
    assert_eq!(
        probe
            .viewport("viewport.feel", json!({}))
            .ok()
            .and_then(|feel| feel["invertY"].as_bool()),
        Some(true),
        "the view's look is inverted: {:?}",
        probe.logs
    );
    assert!(
        probe.holds("Setting_camera.boost") && !probe.holds("Advanced_flying"),
        "the camera's speeds are on its page, not behind a link to Advanced"
    );

    assert!(probe.set_text("SettingsSearchBox", "fast speed", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(8);
    assert!(
        probe.holds("Result_camera") && probe.holds("Setting_camera.boost"),
        "a search finds it there: {:?}",
        probe.logs
    );
    assert!(probe.set_text("SettingsSearchBox", "move step", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(8);
    assert!(
        probe.holds("Result_viewport") && probe.holds("Setting_editor.snapMove"),
        "and finds the snap steps: {:?}",
        probe.logs
    );
    assert!(probe.set_text("SettingsSearchBox", "gravity", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(8);
    assert!(
        probe.holds("SettingsNoMatch"),
        "the place's own properties are not settings"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn settings_pages_filter_rows_by_category() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-pages", false);
    assert!(probe.press("SettingsButton", 20));
    for group in ["prefs", "editing", "play", "connect"] {
        assert!(
            probe.holds(&format!("RailGroup_{group}")),
            "the rail heads its {group} group: {:?}",
            probe.logs
        );
    }

    let homes: &[(&str, &[&str])] = &[
        ("general", &["forgetSearches"]),
        (
            "appearance",
            &[
                "appearance.labels",
                "appearance.viewportBars",
                "appearance.density",
            ],
        ),
        (
            "accessibility",
            &["colorMode", "highContrast", "reduceMotion"],
        ),
        (
            "viewport",
            &[
                "editor.snapMove",
                "editor.snapRotate",
                "editor.snapScale",
                "editor.grid",
            ],
        ),
        ("camera", &["camera.boost", "camera.crawl", "camera.fov"]),
        (
            "scripting",
            &[
                "script.whitespace",
                "script.overview",
                "script.caretBlink",
                "script.smoothCaret",
            ],
        ),
        (
            "output",
            &["output.maxLines", "output.engine", "output.timestamps"],
        ),
        (
            "graphics",
            &[
                "antiAliasing",
                "renderScale",
                "dynamicResolution",
                "cloudQuality",
                "rayTracing",
                "reflectionQuality",
            ],
        ),
        (
            "playtest",
            &[
                "playtest.devTools",
                "playtest.stats",
                "playtest.devPanel",
                "volume",
            ],
        ),
    ];
    for (page, rows) in homes {
        assert!(
            probe.press(&format!("Rail_{page}"), 20),
            "{page}: {:?}",
            probe.logs
        );
        for row in *rows {
            assert!(
                probe.holds(&format!("Setting_{row}")),
                "{row} is on {page}: {:?}",
                probe.logs
            );
        }
    }

    assert!(probe.press("Rail_advanced", 20));
    for (_, rows) in homes {
        for row in *rows {
            assert!(
                !probe.holds(&format!("Setting_{row}")),
                "{row} is not in Advanced"
            );
        }
    }
    for kept in ["tasks.workers", "logging.detail", "resetStudio"] {
        assert!(
            probe.holds(&format!("Setting_{kept}")),
            "Advanced keeps {kept}: {:?}",
            probe.logs
        );
    }
    assert!(
        probe.holds("Select_experiment.tab_motion"),
        "and the experiments"
    );

    assert!(probe.press("Rail_appearance", 20));
    assert!(
        probe.press("Tile_appearance.density_compact", 12),
        "{:?}",
        probe.logs
    );
    assert_eq!(settings::resolved()["appearance.density"], json!("compact"));
    assert!(
        probe.press("Reset_appearance.density", 12),
        "{:?}",
        probe.logs
    );
    assert_eq!(settings::resolved()["appearance.density"], json!("default"));

    assert_eq!(settings::resolved()["appearance.font"], json!("plex"));
    for font in ["system", "plex"] {
        let fonts = asterune_text::fallback_generation();
        assert!(
            probe.press(&format!("Tile_appearance.font_{font}"), 12),
            "{:?}",
            probe.logs
        );
        assert_eq!(settings::resolved()["appearance.font"], json!(font));
        assert_eq!(asterune_text::fallback_generation(), fonts + 1);
    }

    assert!(probe.press("Rail_viewport", 20));
    assert!(
        probe.press("Select_editor.snapRotate", 12),
        "{:?}",
        probe.logs
    );
    assert!(probe.press("Option_5", 12), "{:?}", probe.logs);
    assert_eq!(
        settings::resolved()["editor.snapRotate"].as_f64(),
        Some(5.0)
    );
    assert!(
        probe.holds("Reset_editor.snapRotate"),
        "the row offers its default back"
    );
    assert!(probe.press("Reset_editor.snapRotate", 12));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn switch_moves_between_studio_and_project_settings() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-switch", false);
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.holds("Window_studio") && probe.holds("Window_project"));
    assert!(probe.press("Rail_appearance", 20));

    assert!(probe.press("Window_project", 20), "{:?}", probe.logs);
    assert!(
        probe.holds("Rail_app") && !probe.holds("Rail_general"),
        "the same sheet shows the project's pages: {:?}",
        probe.logs
    );
    assert!(probe.press("Rail_vr", 20));

    assert!(probe.press("Window_studio", 20));
    assert!(
        probe.holds("Setting_appearance.density"),
        "Studio's settings come back on Appearance: {:?}",
        probe.logs
    );
    assert!(probe.press("Window_project", 20));
    assert!(
        probe.holds("Setting_vr.mode"),
        "and the project's on Virtual reality: {:?}",
        probe.logs
    );

    assert!(probe.press("Window_studio", 20));
    assert!(probe.set_text("SettingsSearchBox", "version", 4));
    std::thread::sleep(std::time::Duration::from_millis(250));
    probe.step(8);
    assert!(
        probe.holds("TabBadge"),
        "the project's half counts what the search finds there: {:?}",
        probe.logs
    );
    assert!(probe.press("Window_project", 20));
    assert!(
        probe.holds("Result_app"),
        "and switching searches there: {:?}",
        probe.logs
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn shortcuts_scroll_mounts_distant_rows_and_search_returns_to_top() {
    let _process = asterune_engine::GpuLease::acquire();
    let preferences = scratch_project("settings-scroll")
        .root()
        .join("preferences.json");
    settings::pin_for_test(Some(preferences));
    let (_host, mut probe) = mount("settings-scroll-ui", false);
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_shortcuts", 20));
    let extent = probe.rect("SettingsRows").unwrap()[3];
    assert!(
        extent > 3000.0,
        "every shortcut contributes to the scroll extent"
    );
    assert!(probe.holds("KeyButton_commandBar"));
    assert!(
        !probe.holds("KeyButton_nextKeyframe"),
        "distant controls stay unmounted"
    );
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 4);
    assert!(probe.canvas_position("SettingsBody").unwrap()[1] > 2000.0);
    assert!(
        probe.holds("KeyButton_nextKeyframe"),
        "the last group mounts after a large wheel jump: offset={:?} extent={extent} body={:?} mounted={:?} logs={:?}",
        probe.canvas_position("SettingsBody"),
        probe.rect("SettingsBody"),
        probe
            .elements
            .iter()
            .filter(|(name, _)| name.starts_with("KeyButton_"))
            .collect::<Vec<_>>(),
        probe.logs,
    );
    assert!(!probe.holds("KeyButton_commandBar"));
    assert_eq!(
        probe.rect("SettingsRows").unwrap()[3],
        extent,
        "placeholder rows preserve layout"
    );
    assert!(probe.press("KeyButton_nextKeyframe", 4));
    probe.key("ControlLeft", true, false, 1);
    probe.key("KeyU", true, false, 4);
    probe.key("ControlLeft", false, false, 1);
    assert_eq!(
        settings::resolved()["keys.bindings"]["studio"]["nextKeyframe"],
        json!("Ctrl+KeyU")
    );
    assert!(probe.set_text("ShortcutSearchBox", "command bar", 4));
    assert_eq!(probe.canvas_position("SettingsBody").unwrap(), [0.0, 0.0]);
    assert!(probe.holds("KeyButton_commandBar"));
    assert!(!probe.holds("KeyButton_nextKeyframe"));
    assert!(probe.set_text("ShortcutSearchBox", "", 4));
    assert!(probe.holds("KeyButton_commandBar"));
    assert_eq!(
        probe.rect("SettingsRows").unwrap()[3],
        extent + 8.0,
        "the rebound key's hint adds eight pixels"
    );
    assert!(probe.submit("SettingsSearchBox", "key", 4));
    assert!(probe.holds("Result_shortcuts"));
    assert!(!probe.holds("KeyButton_nextKeyframe"));
    let search_extent = probe.rect("SettingsRows").unwrap()[3];
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 4);
    assert!(
        probe.holds("Fact_key.navigation.close"),
        "the keys that move around come last"
    );
    let mut tries = 0;
    while !probe.holds("KeyButton_nextKeyframe") && tries < 30 {
        probe.scroll_at((x + w * 0.6, y + h * 0.5), 1.0, 2);
        tries += 1;
    }
    assert!(
        probe.holds("KeyButton_nextKeyframe"),
        "broad search also mounts its distant matching rows"
    );
    assert_eq!(probe.rect("SettingsRows").unwrap()[3], search_extent);
    assert!(probe.submit("SettingsSearchBox", "", 4));
    assert_eq!(probe.canvas_position("SettingsBody").unwrap(), [0.0, 0.0]);
    assert!(probe.holds("KeyButton_commandBar"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    settings::pin_for_test(None);
}

#[test]
fn accent_and_preference_changes_preserve_scroll_and_text_focus() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-focus", false);
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_scripting", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -4.0, 4);
    let offset = probe.canvas_position("SettingsBody").unwrap();
    assert!(offset[1] > 0.0);
    let [x, y, w, h] = probe.rect("SettingsSearchBox").unwrap();
    probe.mouse_down((x + w * 0.5, y + h * 0.5), 1);
    probe.mouse_up(1);
    assert_eq!(probe.focused_box().as_deref(), Some("SettingsSearchBox"));
    assert!(probe.press("Switch_script.indentGuides", 4));
    assert_eq!(probe.canvas_position("SettingsBody").unwrap(), offset);
    assert_eq!(probe.focused_box().as_deref(), Some("SettingsSearchBox"));
    assert!(probe.press("Rail_appearance", 20));
    let offset = probe.canvas_position("SettingsBody").unwrap();
    assert!(probe.press("Swatch_appearance.accent_teal", 4));
    assert_eq!(probe.canvas_position("SettingsBody").unwrap(), offset);
    assert_eq!(probe.focused_box().as_deref(), Some("SettingsSearchBox"));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn preference_delta_preserves_unrelated_scopes_and_schema() {
    let host = StudioHost::new(scratch_project("settings-delta"));
    let payload =
        json!({ "scope": "studio", "name": "camera.invertY", "value": true, "delta": true });
    let delta = host.invoke("settings.set", &payload).unwrap();
    assert_eq!(delta.as_object().unwrap().len(), 1);
    assert_eq!(delta["studio"]["camera.invertY"], json!(true));
    let full = host
        .invoke(
            "settings.set",
            &json!({ "name": "camera.invertY", "value": false }),
        )
        .unwrap();
    assert_eq!(full["studio"]["camera.invertY"], json!(false));
    assert!(full.get("project").is_some() && full.get("studioDefaults").is_some());
}

#[test]
fn camera_slider_updates_live_speed_readout() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-camera-speed", false);
    let before = probe.text_under("Camera_Speed");
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_camera", 20));
    let [x, y, w, h] = probe.rect("Slider_camera.speed").unwrap();
    probe.mouse_down((x + w - 10.0, y + h * 0.5), 1);
    probe.mouse_up(4);
    assert_ne!(probe.text_under("Camera_Speed"), before);
    let value = settings::resolved()["camera.speed"].as_f64().unwrap();
    assert!(value > 100.0, "the speed changed: {value}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn output_preferences_update_live_log_from_settings() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("settings-output", false);
    for _ in 0..3 {
        host.push_output_from("repeat", "warning", "Play");
    }
    host.push_output_from("print", "output", "Play");
    probe.step(8);
    assert_eq!(probe.content("OutputText").unwrap().lines().count(), 4);
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_output", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -1000.0, 8);
    assert!(probe.press("Switch_output.timestamps", 4));
    let stamped = probe.content("OutputText").unwrap();
    assert_eq!(
        stamped.lines().next().unwrap().len(),
        "00:00:00 WARNING: repeat".len(),
        "{stamped}"
    );
    assert!(probe.press("Switch_output.collapse", 4));
    assert_eq!(probe.content("OutputText").unwrap().lines().count(), 2);
    assert!(probe.content("OutputText").unwrap().contains("(3) repeat"));
    assert!(probe.press("Switch_output.timestamps", 4));
    let content = probe.content("OutputText").unwrap();
    assert_eq!(content.lines().count(), 2);
    assert!(!content.contains("00:00"), "{content}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn script_preferences_update_open_editor_without_rebuilding_shell() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _) =
        super::editor::open_script("settings-editor", super::editor::SAMPLE, false);
    let gutter = probe.rect("Gutter").unwrap()[2];
    let line_height = probe.rect("CodeLine").unwrap()[3];
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_scripting", 20));
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), -6.0, 8);
    assert!(probe.press("Switch_script.lineNumbers", 4));
    assert!(
        probe.rect("Gutter").unwrap()[2] < gutter,
        "the open editor hides its line numbers"
    );
    let [x, y, w, h] = probe.rect("SettingsBody").unwrap();
    probe.scroll_at((x + w * 0.6, y + h * 0.5), 1000.0, 8);
    let [x, y, w, h] = probe.rect("Slider_script.fontSize").unwrap();
    probe.mouse_down((x + w - 10.0, y + h * 0.5), 1);
    probe.mouse_up(4);
    assert!(
        probe.rect("CodeLine").unwrap()[3] > line_height,
        "the open editor uses the larger font"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "manual repeatable Settings interaction benchmark"]
fn settings_interaction_benchmark() {
    use std::time::Instant;

    fn measure(
        probe: &mut ShellProbe,
        scenario: &str,
        gpu: bool,
        mut interact: impl FnMut(&mut ShellProbe, usize),
    ) {
        let mut input = Vec::new();
        let mut submitted = Vec::new();
        let mut layout_passes = 0;
        for index in 0..80 {
            let layouts = GuiLayoutStats::peek();
            let start = Instant::now();
            interact(probe, index);
            let cpu = start.elapsed().as_secs_f64() * 1000.0;
            if gpu {
                probe.submit_frame().expect("submit the Settings frame");
            }
            if index >= 20 {
                input.push(cpu);
                submitted.push(start.elapsed().as_secs_f64() * 1000.0);
                layout_passes += GuiLayoutStats::peek().since(layouts).passes;
            }
        }
        input.sort_by(f64::total_cmp);
        submitted.sort_by(f64::total_cmp);
        eprintln!(
            "SETTINGS_BENCH {scenario}: input_p50_ms={:.3} input_p95_ms={:.3} input_max_ms={:.3} submitted_p50_ms={:.3} submitted_p95_ms={:.3} layout_passes_per_frame={:.2}",
            input[30],
            input[57],
            input[59],
            submitted[30],
            submitted[57],
            layout_passes as f64 / 60.0,
        );
    }

    let _process = asterune_engine::GpuLease::acquire();
    let mut project = scratch_project("settings-bench");
    let script = if asterune_env::SETTINGS_BENCH_EDITOR.flag() {
        let id = project
            .document_mut()
            .insert_instance(ClassId::ModuleScript, None)
            .unwrap();
        let source = "-- a long script\n\tprint('settings benchmark')\n".repeat(2000);
        project
            .document_mut()
            .set_script_property(id, ScriptProperty::Source(source))
            .unwrap();
        Some(id)
    } else {
        None
    };
    let root = project.root().to_path_buf();
    let preferences = root.join("studio-settings.json");
    settings::pin_for_test(Some(preferences));
    let host = StudioHost::new(project);
    let gpu = asterune_env::SETTINGS_BENCH_GPU.flag();
    let mut probe = shell::probe(&config(), host.clone(), (1600, 900), 120, gpu)
        .expect("mount the Studio interface");
    assert!(
        !gpu || probe.rgba.is_some(),
        "GPU benchmark needs an adapter"
    );
    if let Some(id) = script {
        host.invoke("document.select", &json!({ "ids": [id] }))
            .unwrap();
        probe.step(6);
        probe.key("Enter", false, false, 20);
        probe.step(120);
        assert!(probe.holds("CodeSurface"));
    }
    assert!(probe.press("SettingsButton", 30));

    let pages: Vec<String> = probe
        .elements
        .iter()
        .filter_map(|(name, _)| name.strip_prefix("Rail_").map(str::to_owned))
        .collect();
    let mut page_times: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    measure(&mut probe, "pages", gpu, |probe, index| {
        let start = Instant::now();
        assert!(probe.press(&format!("Rail_{}", pages[index % pages.len()]), 1));
        if index >= 20 {
            page_times
                .entry(pages[index % pages.len()].as_str())
                .or_default()
                .push(start.elapsed().as_secs_f64() * 1000.0);
        }
    });
    for (page, mut samples) in page_times {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "SETTINGS_PAGE {page}: p50_ms={:.3} max_ms={:.3}",
            samples[samples.len() / 2],
            samples.last().unwrap()
        );
    }

    for (page, setting) in [
        ("scripting", "script.indentGuides"),
        ("viewport", "camera.invertY"),
        ("scripting", "output.timestamps"),
        ("general", "general.autosave"),
        ("play", "vsync"),
    ] {
        assert!(probe.press(&format!("Rail_{page}"), 30));
        measure(&mut probe, &format!("toggle-{page}"), gpu, |probe, _| {
            assert!(probe.press(&format!("Switch_{setting}"), 1), "{setting}");
        });
    }

    assert!(probe.press("Rail_viewport", 30));
    let mut invert_y = settings::resolved()["camera.invertY"].as_bool().unwrap();
    measure(&mut probe, "mouse-toggle-camera", gpu, |probe, _| {
        let [x, y, w, h] = probe.rect("Switch_camera.invertY").expect("camera switch");
        probe.mouse_down((x + w * 0.5, y + h * 0.5), 0);
        probe.mouse_up(1);
        invert_y = !invert_y;
        assert_eq!(
            settings::resolved()["camera.invertY"],
            json!(invert_y),
            "the routed mouse click toggles the option"
        );
    });

    assert!(probe.press("Rail_appearance", 30));
    measure(&mut probe, "accent", gpu, |probe, index| {
        let accent = if index % 2 == 0 { "teal" } else { "violet" };
        assert!(probe.press(&format!("Swatch_appearance.accent_{accent}"), 1));
    });
    assert!(probe.press("Rail_shortcuts", 30));
    measure(&mut probe, "shortcut-recording", gpu, |probe, _| {
        assert!(probe.press("KeyButton_closeTab", 1));
    });

    for (page, setting) in [
        ("viewport", "camera.speed"),
        ("scripting", "script.fontSize"),
    ] {
        assert!(probe.press(&format!("Rail_{page}"), 30));
        let [x, y, w, h] = probe
            .rect(&format!("Slider_{setting}"))
            .expect("the slider");
        probe.mouse_down((x + w * 0.5, y + h * 0.5), 1);
        measure(
            &mut probe,
            &format!("slider-{page}"),
            gpu,
            |probe, index| {
                let fraction = 0.1 + (index % 20) as f32 / 20.0 * 0.8;
                probe.mouse_move((x + w * fraction, y + h * 0.5), 1);
            },
        );
        measure(
            &mut probe,
            &format!("slider-unchanged-{page}"),
            gpu,
            |probe, _| {
                probe.mouse_move((x + w * 0.5, y + h * 0.5), 1);
            },
        );
        probe.mouse_up(4);
    }

    for page in ["script", "shortcuts", "graphics"] {
        assert!(probe.press(&format!("Rail_{page}"), 30));
        let [x, y, w, h] = probe.rect("SettingsBody").expect("the page scroller");
        measure(
            &mut probe,
            &format!("scroll-{page}"),
            gpu,
            |probe, index| {
                probe.scroll_at(
                    (x + w * 0.6, y + h * 0.5),
                    if index % 20 < 10 { -1.0 } else { 1.0 },
                    1,
                );
            },
        );
        measure(&mut probe, &format!("idle-{page}"), gpu, |probe, _| {
            probe.step(1)
        });
    }
    measure(&mut probe, "search", gpu, |probe, index| {
        let query = ["shadow", "volume", "camera", "key"][index % 4];
        assert!(probe.submit("SettingsSearchBox", query, 1));
    });
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    settings::pin_for_test(None);
    drop(probe);
    drop(host);
    std::fs::remove_dir_all(root).expect("remove the benchmark project");
}

fn widest_pill_on_the_way(probe: &mut ShellProbe) -> f32 {
    assert!(probe.press("Tab_Home", 60));
    assert!(probe.press("Tab_Terrain", 1));
    let mut widest: f32 = 0.0;
    for _ in 0..12 {
        probe.step(2);
        widest = widest.max(probe.rect("TabPill").expect("the tab pill")[2]);
    }
    probe.step(60);
    widest
}

#[test]
fn experiment_selection_persists_and_resets() {
    let preferences = asterune_testkit::scratch_path("settings-experiments").with_extension("json");
    let _ = std::fs::remove_file(&preferences);
    settings::pin_for_test(Some(preferences.clone()));
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-experiments", false);

    let plain = widest_pill_on_the_way(&mut probe);
    let home = probe.rect("Tab_Home").expect("Home")[2];
    let model = probe.rect("Tab_Model").expect("Model")[2];
    assert!(
        plain < home + model,
        "left alone, the pill only glides: {plain}"
    );

    assert!(probe.press("SettingsButton", 30));
    assert!(probe.press("Rail_advanced", 20), "{:?}", probe.logs);
    assert!(probe.press("Select_experiment.tab_motion", 12));
    assert!(probe.press("Option_stretch", 20), "{:?}", probe.logs);
    assert_eq!(
        settings::resolved()[settings::EXPERIMENTS],
        json!({ "tab_motion": "stretch" }),
        "the choice is kept with Studio's preferences"
    );
    probe.key("Escape", false, false, 12);

    let stretched = widest_pill_on_the_way(&mut probe);
    assert!(
        stretched > plain + 40.0,
        "and takes effect at once: {plain} -> {stretched}"
    );

    assert!(probe.press("SettingsButton", 30));
    assert!(probe.press("Rail_advanced", 20));
    assert!(probe.press("Select_experiment.tab_motion", 12));
    assert!(probe.press("Option_control", 20));
    assert_eq!(
        settings::resolved()[settings::EXPERIMENTS],
        json!({}),
        "choosing what it does anyway keeps no override"
    );
    settings::pin_for_test(None);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn collaborate_shows_only_with_experiment() {
    let preferences =
        asterune_testkit::scratch_path("settings-collaborate-experiment").with_extension("json");
    let _ = std::fs::remove_file(&preferences);
    settings::pin_for_test(Some(preferences));
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-collaborate-experiment", false);

    assert!(probe.holds("Tab_Model"), "the ribbon is drawn");
    assert!(!probe.holds("Tab_Collaborate"), "off: no Collaborate tab");
    assert!(probe.press("SettingsButton", 30));
    assert!(probe.holds("Rail_advanced"), "Settings is open");
    assert!(!probe.holds("Rail_collaborate"), "nor its settings page");
    assert!(!crate::collaborate::enabled());

    assert!(probe.press("Rail_advanced", 20));
    assert!(probe.press("Select_experiment.collaborate", 12));
    assert!(probe.press("Option_on", 20), "{:?}", probe.logs);
    assert_eq!(
        settings::resolved()[settings::EXPERIMENTS],
        json!({ "collaborate": "on" })
    );
    assert!(
        crate::collaborate::enabled(),
        "the host follows the same preference"
    );
    assert!(
        probe.holds("Rail_collaborate"),
        "on: its settings page shows at once"
    );
    probe.key("Escape", false, false, 12);
    assert!(probe.holds("Tab_Collaborate"), "and its ribbon tab");
    settings::pin_for_test(None);
}

#[test]
fn unknown_experiments_are_ignored() {
    let preferences =
        asterune_testkit::scratch_path("settings-experiments-gone").with_extension("json");
    std::fs::write(
        &preferences,
        json!({ "experiments.overrides": { "retired": "treatment", "tab_motion": "no_such_treatment" } })
            .to_string(),
    )
    .expect("write the preferences");
    settings::pin_for_test(Some(preferences));
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-experiments-gone", false);
    let width = widest_pill_on_the_way(&mut probe);
    let home = probe.rect("Tab_Home").expect("Home")[2];
    let model = probe.rect("Tab_Model").expect("Model")[2];
    assert!(
        width < home + model,
        "it behaves as if never chosen: {width}"
    );
    settings::pin_for_test(None);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn declared_preference_writes_return_typed_delta() {
    let host = StudioHost::new(scratch_project("typed-settings-delta"));
    let call = |kind, key, value| {
        host.invoke(
            "settings.write",
            &json!({
                "edit": { "kind": kind, "key": key, "value": value }
            }),
        )
    };
    assert!(call("boolean", "camera.speed", json!(true)).is_err());
    assert!(call("object", "camera.invertY", json!(true)).is_err());
    let delta = call("number", "camera.speed", json!(30)).unwrap();
    assert_eq!(delta["scope"], "studio");
    assert_eq!(delta["values"]["camera.speed"].as_f64(), Some(30.0));
    let delta = call("boolean", "vsync", json!(true)).unwrap();
    assert_eq!(delta["scope"], "client");
    assert_eq!(delta["values"]["vsync"], true);
}

#[test]
fn settings_feature_keeps_navigation_preference_and_autosave_rules() {
    super::tasks::run_feature_spec(include_str!("settings_feature.astra"), "settings_feature");
}

#[test]
fn engine_modules_are_named_in_words() {
    use asterune_build::modules::{Group, Module};
    let modules: Vec<String> = Module::ALL
        .iter()
        .filter(|module| module.group() != Group::Core)
        .map(|module| format!("{:?}", module.id()))
        .collect();
    let source = format!(
        r#"
            local RuntimePage = require("@studio-internal/features/settings/RuntimePage")
            local modules = {{}}
            for index, id in {{ {} }} do
                modules[index] = {{ id = id, group = "other", summary = "", on = true, neededBy = {{ "render-gi" }} }}
            end
            local sections = RuntimePage.sections({{ settings = {{ runtime = {{ modules = modules }} }} }})
            local rows, seen = sections[#sections].rows, {{}}
            assert(#rows == #modules)
            for index, row in rows do
                assert(row.title ~= modules[index].id, `{{row.title}} is an id`)
                assert(not seen[row.title], `two are called {{row.title}}`)
                assert(not string.find(row.hint, "render-gi", 1, true), row.hint)
                seen[row.title] = true
            end
            print("module names: cases passed")
        "#,
        modules.join(", ")
    );
    super::tasks::run_feature_spec(&source, "module_names");
}

#[test]
fn shortcuts_dispatch_from_registry() {
    super::tasks::run_feature_spec(include_str!("shortcuts_feature.astra"), "shortcuts_feature");
}

#[test]
fn preferences_apply_immediately_and_retain_write_errors() {
    super::tasks::run_feature_spec(
        include_str!("preferences_feature.astra"),
        "preferences_feature",
    );
}

#[test]
fn agents_page_reports_bridge_rejection() {
    super::tasks::run_feature_spec(
        include_str!("settings_agents_feature.astra"),
        "settings_agents_feature",
    );
}

#[test]
fn privacy_level_updates_telemetry_indicators() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe) = mount("settings-privacy-level", false);
    let level = || asterune_studio_services::settings::resolved()["telemetry.level"].as_f64();
    let ticked = |probe: &ShellProbe| {
        probe
            .elements
            .iter()
            .filter(|(name, _)| name == "PartIncluded")
            .count()
    };
    assert!(probe.press("SettingsButton", 20));
    assert!(probe.press("Rail_privacy", 20));
    assert_eq!(level(), Some(0.0));
    assert_eq!(ticked(&probe), 0, "Off sends nothing");
    assert!(probe.holds("Action_policy_1"), "the policy can be opened");

    assert!(probe.press("PrivacyLevelStep_3", 20));
    assert_eq!(level(), Some(2.0), "the third stop is crash reports");
    assert_eq!(ticked(&probe), 2, "count and crash reports are ticked");

    let mut reached = false;
    for _ in 0..200 {
        probe.press_key("Tab", false, false, false, None, 1);
        let now = probe.focused_id();
        if probe
            .focus_stops()
            .iter()
            .any(|stop| Some(stop.id) == now && stop.name.starts_with("PrivacyLevelStep_"))
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the level");
    probe.press_key("ArrowRight", false, false, false, None, 12);
    assert_eq!(level(), Some(3.0), "Right chooses performance");
    assert_eq!(ticked(&probe), 3);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
