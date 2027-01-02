use std::path::{Path, PathBuf};
use std::rc::Rc;

use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_engine::{HostBridge, shell};
use serde_json::{Value, json};

use super::launch::{self, Launch};
use super::{HomeHost, projects};
use crate::session;
use crate::studio_assets::HOME_MAIN;

fn config() -> ShellConfig {
    ShellConfig {
        title: "Home test".into(),
        size: (1280, 800),
        packages: crate::studio_assets::PACKAGES,
        entry: HOME_MAIN,
    }
}

struct Scratch {
    state: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        let state = asterune_testkit::scratch(&format!("home-{tag}"));
        session::pin_state_for_test(Some(state.clone()));
        std::fs::create_dir_all(state.join("Projects")).unwrap();
        projects::set_directory(&state.join("Projects")).unwrap();
        launch::set_next(None);
        Self { state }
    }

    fn projects(&self) -> PathBuf {
        asterune_fs::canonicalize(self.state.join("Projects")).unwrap()
    }

    fn project(&self, name: &str) -> PathBuf {
        let made = crate::StudioProject::create(self.state.join("Elsewhere").join(name), name)
            .expect("make a project");
        projects::record(made.root()).unwrap();
        asterune_fs::canonicalize(made.root()).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        session::pin_state_for_test(None);
        launch::set_next(None);
        let _ = std::fs::remove_dir_all(&self.state);
    }
}

fn mount(host: HomeHost, capture: bool) -> (Rc<HomeHost>, ShellProbe) {
    let host = Rc::new(host);
    let bridge: Rc<dyn HostBridge> = Rc::clone(&host) as _;
    let probe =
        shell::probe(&config(), bridge, (1280, 800), 8, capture).expect("mount the home page");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    (host, probe)
}

fn typed(probe: &mut ShellProbe, name: &str, text: &str) {
    assert!(probe.set_text(name, text, 2), "{name} is there");
    std::thread::sleep(std::time::Duration::from_millis(120));
    probe.step(6);
}

fn opens(path: &Path) -> Option<Launch> {
    Some(Launch::Open {
        path: path.to_path_buf(),
    })
}

#[test]
fn first_launch_opens_setup() {
    let scratch = Scratch::new("setup");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let setting = |name: &str| crate::settings::resolved().get(name).cloned();
    assert!(
        probe.holds("SetupSheet"),
        "the setup opens on a first start"
    );
    assert!(probe.press("SetupNext", 3));
    assert!(probe.press("SetupTheme_paper", 3));
    assert_eq!(setting("appearance.theme"), Some(json!("paper")));
    assert!(probe.press("SetupNext", 3));
    assert!(probe.holds("SetupStartup"), "how you work, after the look");
    assert!(probe.press("SetupNext", 3));
    assert!(
        probe.press("SetupTelemetry_3", 3),
        "the privacy step shows the level's stops"
    );
    assert_eq!(
        setting("telemetry.level").and_then(|level| level.as_f64()),
        Some(2.0),
        "the third stop is crash reports"
    );
    assert!(probe.press("SetupFinish", 3));
    assert!(!probe.holds("SetupSheet"));
    assert!(probe.holds("SetupFinale"), "the finale plays before Home");
    probe.step(150);
    assert!(probe.holds("SetupFinale"), "for its whole length");
    probe.step(15);
    assert!(!probe.holds("SetupFinale"), "then the setup is gone");
    assert!(!crate::telemetry::setup_needed(), "remembered as seen");
    crate::settings::pin_for_test(None);
}

#[test]
fn setup_lists_reports_sent_at_level() {
    let scratch = Scratch::new("setup-parts");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("SetupNext", 3));
    assert!(probe.press("SetupStep_privacy", 3));
    let sent = |probe: &ShellProbe| {
        ["count", "crashes", "performance"].map(|part| {
            probe
                .text_under(&format!("SetupPart_{part}"))
                .iter()
                .any(|text| text == "Sent")
        })
    };
    assert_eq!(sent(&probe), [false; 3]);
    assert!(probe.press("SetupTelemetry_3", 3));
    assert_eq!(sent(&probe), [true, true, false]);
    assert!(probe.press("SetupTelemetry_1", 3));
    assert_eq!(sent(&probe), [false; 3]);
    crate::settings::pin_for_test(None);
}

#[test]
fn setup_step_bar_opens_any_step() {
    let scratch = Scratch::new("setup-jump");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(!probe.holds("SetupSteps"), "the welcome has no step bar");
    assert!(probe.press("SetupNext", 3));
    assert!(probe.holds("SetupTheme_ink"));
    assert!(probe.press("SetupStep_privacy", 3));
    assert!(
        probe.holds("SetupTelemetry_1"),
        "privacy, skipping workflow"
    );
    assert!(probe.holds("SetupPrivacyPolicy"));
    assert!(!probe.holds("SetupTheme_ink"));
    assert!(probe.press("SetupStep_workflow", 3));
    assert!(probe.holds("SetupStartup_last"), "and back to workflow");
    assert!(probe.press("SetupBack", 3));
    assert!(probe.press("SetupBack", 3));
    assert!(!probe.holds("SetupOptions"), "back at the welcome");
    crate::settings::pin_for_test(None);
}

#[test]
fn setup_blocks_clicks_on_home() {
    let scratch = Scratch::new("setup-modal");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("SetupSkip", 3));
    let [x, y, w, h] = probe.rect("RailNewProject").expect("Home's rail is drawn");
    let click = |probe: &mut ShellProbe| {
        probe.mouse_down((x + w / 2.0, y + h / 2.0), 2);
        probe.mouse_up(3);
    };
    assert!(probe.press("RailVersion", 3));
    assert!(probe.press("VersionSetup", 3));
    click(&mut probe);
    assert!(
        !probe.holds("HomeCreateLayer"),
        "the click stays with the setup"
    );
    assert!(probe.press("SetupSkip", 3));
    click(&mut probe);
    assert!(
        probe.holds("HomeCreateLayer"),
        "once it is gone, Home takes it"
    );
    crate::settings::pin_for_test(None);
}

#[test]
fn setup_hides_home_until_finale() {
    let scratch = Scratch::new("setup-cover");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(!probe.shown("RailNewProject"));
    for _ in 0..3 {
        assert!(probe.press("SetupNext", 3));
        assert!(!probe.shown("RailNewProject"));
    }
    assert!(probe.press("SetupFinish", 3));
    assert!(probe.holds("SetupFinale"));
    assert!(probe.shown("RailNewProject"));
    crate::settings::pin_for_test(None);
}

#[test]
fn title_bar_names_open_setup() {
    let scratch = Scratch::new("setup-title");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert_eq!(probe.text_under("HomeTitle"), vec!["Setup".to_owned()]);
    assert!(probe.press("SetupSkip", 3));
    assert_eq!(probe.text_under("HomeTitle"), vec!["Projects".to_owned()]);
    crate::settings::pin_for_test(None);
}

#[test]
#[ignore]
fn setup_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the setup captures");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let scratch = Scratch::new("setup-capture");
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let (_host, mut probe) = mount(HomeHost::new(false), true);
    if probe.rgba.is_none() {
        crate::settings::pin_for_test(None);
        return;
    }
    let shot = |probe: &mut ShellProbe, (width, height): (u32, u32), name: &str| {
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let image = image::RgbaImage::from_raw(width, height, rgba).expect("rgba");
            image.save(dir.join(name)).expect("save the capture");
        }
    };
    let usual = (1280, 800);
    let settled = |probe: &mut ShellProbe, size: (u32, u32), at: f32, name: &str| {
        probe.hold_gui_clock(Some(at));
        probe.capture();
        std::thread::sleep(std::time::Duration::from_millis(250));
        probe.step(3);
        probe.capture();
        probe.hold_gui_clock(Some(at + 1.0));
        shot(probe, size, name);
    };
    settled(&mut probe, usual, 10.0, "setup-welcome.png");
    assert!(probe.press("SetupNext", 120));
    settled(&mut probe, usual, 15.0, "setup-look.png");
    assert!(probe.press("SetupTheme_paper", 120));
    settled(&mut probe, usual, 20.0, "setup-look-paper.png");
    assert!(probe.press("SetupTheme_ink", 3));
    assert!(probe.press("SetupNext", 120));
    settled(&mut probe, usual, 25.0, "setup-workflow.png");
    assert!(probe.press("SetupNext", 3));
    assert!(probe.press("SetupTelemetry_3", 120));
    settled(&mut probe, usual, 30.0, "setup-privacy.png");
    for (size, name) in [((1920, 1080), "wide"), ((900, 720), "narrow")] {
        probe.resize(size.0, size.1, 3);
        for step in ["privacy", "workflow", "look"] {
            probe.press(&format!("SetupStep_{step}"), 120);
            settled(&mut probe, size, 32.0, &format!("setup-{step}-{name}.png"));
        }
        assert!(probe.press("SetupBack", 120));
        settled(&mut probe, size, 34.0, &format!("setup-welcome-{name}.png"));
        assert!(probe.press("SetupNext", 3));
    }
    probe.resize(usual.0, usual.1, 3);
    assert!(probe.press("SetupStep_privacy", 120));
    assert!(probe.press("SetupFinish", 2));
    probe.hold_gui_clock(Some(40.0));
    probe.capture();
    for ms in [
        150, 350, 550, 750, 950, 1100, 1300, 1600, 1850, 1950, 2100, 2300, 2500, 2700,
    ] {
        probe.hold_gui_clock(Some(40.0 + ms as f32 / 1000.0));
        shot(&mut probe, usual, &format!("setup-finale-{ms:04}.png"));
    }
    probe.hold_gui_clock(None);
    crate::settings::pin_for_test(None);
}

#[test]
fn first_launch_offers_project_creation_and_templates() {
    let _scratch = Scratch::new("first");
    let (_host, probe) = mount(HomeHost::new(false), false);
    for name in [
        "HomeFirstStart",
        "EmptyNewProject",
        "EmptyOpenProject",
        "EmptyAddFolder",
        "RailNewProject",
        "RailOpenProject",
        "Template_baseplate",
        "Template_first-person",
        "Template_vr",
        "Template_empty",
        "RailLink_docs",
        "RailLink_cloud",
        "RailLink_discord",
        "RailLink_fluxer",
    ] {
        assert!(probe.holds(name), "{name} is on the home page");
    }
    assert!(
        !probe.holds("ProjectInspector"),
        "nothing to show details of yet"
    );
    assert!(
        !probe.holds("ProjectsAdd"),
        "the banner has what Add's menu would"
    );
}

#[test]
fn template_selection_prefills_new_project() {
    let scratch = Scratch::new("first-template");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("Template_vr", 3));
    assert!(probe.holds("NewProjectSheet"));
    assert!(probe.press("NewProjectCreate", 3));
    let made = scratch.projects().join("My Game");
    assert_eq!(launch::next(), opens(&made));
    let manifest = std::fs::read_to_string(made.join("asterune.json")).unwrap();
    assert!(manifest.contains("@asterune/vr"), "{manifest}");
}

#[test]
fn selection_border_overlays_tile_image() {
    let scratch = Scratch::new("tile-edge");
    scratch.project("Kart Racer");
    let (_host, probe) = mount(HomeHost::new(false), false);
    assert!(probe.draws_over("TileEdge", "TilePicture"));
}

#[test]
fn new_project_marks_selected_template() {
    let scratch = Scratch::new("ticked");
    scratch.project("Kart Racer");
    let (_host, mut probe) = mount(HomeHost::new(true), false);
    for template in ["Template_baseplate", "Template_empty"] {
        assert!(probe.press(template, 30));
        let [x, y, width, height] = probe.rect(template).unwrap();
        let [left, top, tick, _] = probe.rect("TileChosen").expect("the pick is ticked");
        assert!(
            left > x && left + tick < x + width && top > y && top + tick < y + height,
            "{template} is not the one ticked"
        );
    }
}

#[test]
fn rail_lists_and_opens_pinned_projects_only() {
    let scratch = Scratch::new("rail");
    let kart = scratch.project("Kart Racer");
    let _space = scratch.project("Space Race");
    {
        let (_host, probe) = mount(HomeHost::new(false), false);
        assert!(!probe.holds("RailHeading_pinned"));
        assert!(!probe.holds("RailProject_1"));
    }
    projects::pin(&kart, true).unwrap();
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let listed = probe.text_under("RailProject_1");
    assert!(listed.iter().any(|text| text == "Kart Racer"), "{listed:?}");
    assert!(!probe.holds("RailProject_2"));
    assert!(probe.press("RailProject_1", 3));
    assert_eq!(launch::next(), opens(&kart));
}

#[test]
fn pinned_projects_respect_link_area_in_short_window() {
    let scratch = Scratch::new("rail-short");
    for index in 0..8 {
        let project = scratch.project(&format!("Game {index}"));
        projects::pin(&project, true).unwrap();
    }
    let _pinned = PinnedPhase::ready("99.1.0");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let mut counts = Vec::new();
    for height in [600, 800, 1080] {
        probe.resize(900, height, 8);
        let shown: Vec<_> = (1..=8)
            .filter_map(|index| probe.rect(&format!("RailProject_{index}")))
            .collect();
        let [_, last, _, row] = *shown.last().expect("room for a pinned project");
        let [_, links, _, _] = probe.rect("RailLinks").unwrap();
        assert!(last + row <= links, "{height}: {} over {links}", last + row);
        let [_, rail, _, tall] = probe.rect("HomeRail").unwrap();
        let [_, foot, _, card] = probe.rect("RailUpdate").unwrap();
        assert!(foot + card <= rail + tall, "{height}: the foot is cut off");
        counts.push(shown.len());
    }
    assert!(
        counts[0] < counts[1] && counts[1] <= counts[2],
        "{counts:?}"
    );
}

#[test]
fn rail_links_show_names() {
    let _scratch = Scratch::new("rail-links");
    let (_host, probe) = mount(HomeHost::new(false), false);
    for (link, name) in [
        ("RailLink_docs", "Documentation"),
        ("RailLink_cloud", "Asterune Cloud"),
        ("RailLink_discord", "Discord"),
        ("RailLink_fluxer", "Fluxer"),
    ] {
        assert_eq!(probe.text_under(link), vec![name.to_owned()]);
    }
}

#[test]
fn unopened_link_shows_soon_toast() {
    let _scratch = Scratch::new("soon-links");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    for (link, name) in [
        ("RailLink_cloud", "Asterune Cloud"),
        ("RailLink_discord", "Discord"),
        ("RailLink_fluxer", "Fluxer"),
    ] {
        assert!(probe.press(link, 3));
        let said = probe.text_under("HomeToast").join(" ");
        assert!(said.contains(&format!("{name} is coming soon")), "{said:?}");
    }
}

struct PinnedPhase;

impl PinnedPhase {
    fn at(phase: crate::updates::Phase) -> Self {
        crate::updates::pin_phase_for_test(Some(phase));
        Self
    }

    fn ready(version: &str) -> Self {
        Self::at(crate::updates::Phase::Ready {
            version: asterune_version::Version::parse(version).unwrap(),
            rollback: false,
        })
    }

    fn downloading(version: &str, fraction: f32) -> Self {
        Self::at(crate::updates::Phase::Downloading {
            version: asterune_version::Version::parse(version).unwrap(),
            fraction,
        })
    }

    fn withdrawn() -> Self {
        Self::at(crate::updates::Phase::Yanked {
            reason: "Projects could lose terrain edits.".to_owned(),
            offer: None,
            in_place: false,
        })
    }
}

impl Drop for PinnedPhase {
    fn drop(&mut self) {
        crate::updates::pin_phase_for_test(None);
    }
}

#[test]
fn rail_update_card_replaces_version_and_opens_details() {
    let _scratch = Scratch::new("rail-update");
    {
        let (_host, probe) = mount(HomeHost::new(false), false);
        assert!(!probe.holds("RailUpdate"));
        assert_eq!(probe.text_under("RailVersion"), vec![crate::VERSION]);
    }
    let _pinned = PinnedPhase::ready("99.1.0");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let mut said = probe.text_under("RailUpdate");
    said.sort();
    assert_eq!(said, ["99.1.0", "Restart now", "Restart to update"]);
    assert!(!probe.holds("RailUpdateProgress"));
    assert!(probe.press("RailVersion", 3));
    assert!(probe.holds("VersionUpdatesAction"));
}

#[test]
fn update_card_reports_restart_blockers() {
    let _scratch = Scratch::new("rail-restart");
    let _pinned = PinnedPhase::ready("99.1.0");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("RailUpdateAction", 3));
    assert!(!probe.window_closed());
    assert!(!probe.holds("HomeVersion"), "the button is not the row");
    let said = probe.text_under("RailVersion");
    assert!(
        said.iter()
            .any(|text| text.contains("updates are not running")),
        "{said:?}"
    );
}

#[test]
fn update_download_updates_progress_bar() {
    let _scratch = Scratch::new("rail-download");
    for fraction in [0.25, 0.75] {
        let _pinned = PinnedPhase::downloading("99.1.0", fraction);
        let (_host, probe) = mount(HomeHost::new(false), false);
        assert!(!probe.holds("RailUpdateAction"));
        let [_, _, track, _] = probe.rect("RailUpdateProgress").unwrap();
        let [_, _, fill, _] = probe.rect("ProgressFill").unwrap();
        assert!((fill / track - fraction).abs() < 0.02, "{fill} of {track}");
    }
}

#[test]
fn recent_project_opens_in_studio() {
    let scratch = Scratch::new("recent");
    let older = scratch.project("Kart Racer");
    let _newer = scratch.project("Space Race");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.holds("ProjectsPage"), "Studio starts on its projects");
    assert!(probe.press("Recent_2", 3), "the older project's card");
    assert_eq!(launch::next(), None, "one click chooses");
    assert!(probe.press("InspectorOpen", 3));
    assert_eq!(launch::next(), opens(&older));
    assert!(probe.holds("HomeLeaving"), "it says it is opening");
    probe.step(4);
    assert!(probe.window_closed(), "and the window closes for Studio");
}

#[test]
fn enter_resumes_last_project() {
    let scratch = Scratch::new("carry-on");
    let pinned = scratch.project("Kart Racer");
    let newer = scratch.project("Space Race");
    projects::pin(&pinned, true).unwrap();
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert_eq!(
        probe.content("InspectorName").as_deref(),
        Some("Space Race")
    );
    probe.key("Enter", false, false, 3);
    assert_eq!(launch::next(), opens(&newer));
}

#[test]
fn missing_project_notice_allows_removal() {
    let scratch = Scratch::new("missing");
    let gone = scratch.project("Lost Place");
    std::fs::remove_dir_all(&gone).unwrap();
    let (host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.holds("RecentMissing"));
    assert!(probe.press("Recent_1", 3));
    assert!(probe.press("Recent_1", 1), "a second click opens");
    assert_eq!(launch::next(), None, "nothing to open");
    assert!(probe.holds("HomeNotice"), "it says the project has gone");
    assert!(!probe.window_closed());
    host.invoke("home.forget", &json!({ "path": gone }))
        .unwrap();
    assert!(projects::recent().is_empty());
}

#[test]
fn project_creation_opens_new_directory() {
    let scratch = Scratch::new("new");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("RailNewProject", 3));
    assert!(probe.holds("NewProjectSheet"));
    assert_eq!(
        probe.content("NewProjectNameBox").as_deref(),
        Some("My Game"),
        "a name to start from"
    );
    let expected = Path::new("Projects").join("My Game");
    let where_ = probe.content("NewProjectWhere").unwrap_or_default();
    assert!(where_.contains(&expected.display().to_string()), "{where_}");

    assert!(
        probe.press("Template_first-person", 3),
        "start from First Person"
    );
    assert_eq!(
        probe.content("NewProjectNameBox").as_deref(),
        Some("My Game"),
        "a template is not the game's name"
    );
    typed(&mut probe, "NewProjectNameBox", "Lava Run");
    assert!(probe.press("NewProjectCreate", 3));
    let made = scratch.projects().join("Lava Run");
    assert_eq!(launch::next(), opens(&made));
    assert_eq!(projects::kind_of(&made), Some(projects::ProjectKind::Game));
    assert_eq!(projects::name_of(&made), "Lava Run");
    let camera = std::fs::read_to_string(made.join("scenes/main/CharacterCamera.json")).unwrap();
    assert!(
        camera.contains("\"MaxDistance\": 0"),
        "First Person's camera: {camera}"
    );
    probe.step(4);
    assert!(probe.window_closed());
}

#[test]
fn project_creation_supports_rust_games() {
    let scratch = Scratch::new("new-rust");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("RailNewProject", 3));
    assert!(
        probe.holds("NewProjectLanguage"),
        "the language comes first"
    );
    assert!(probe.press("Template_vr", 3));
    assert!(probe.press("NewProjectLanguage_rust", 3));
    assert!(probe.holds("Template_vr"), "every template comes in Rust");
    let summary = probe
        .content("NewProjectLanguageSummary")
        .unwrap_or_default();
    assert!(summary.contains("Rust"), "{summary}");
    typed(&mut probe, "NewProjectNameBox", "Orbit");
    assert!(probe.press("NewProjectCreate", 3));
    let made = scratch.projects().join("Orbit");
    assert_eq!(launch::next(), opens(&made));
    let manifest = crate::project::application::checked(&made).unwrap();
    assert_eq!(manifest.runtime.language, asterune_build::Language::Rust);
    assert!(made.join("game/src/lib.rs").is_file());
    let listed = std::fs::read_to_string(made.join("asterune.json")).unwrap();
    assert!(listed.contains("@asterune/vr"), "{listed}");
}

#[test]
fn project_submission_uses_name_field() {
    let scratch = Scratch::new("submit");
    let (_host, mut probe) = mount(HomeHost::new(true), false);
    assert!(probe.submit("NewProjectNameBox", "Enter Game", 3));
    assert_eq!(
        launch::next(),
        opens(&scratch.projects().join("Enter Game"))
    );
}

#[test]
fn project_cards_fit_measured_column() {
    let scratch = Scratch::new("column");
    for index in 0..8 {
        scratch.project(&format!("Project {index}"));
    }
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let before = probe.rect("Recent_1").unwrap()[2];
    probe.resize(1000, 800, 8);
    let after = probe.rect("Recent_1").unwrap()[2];
    assert!(
        (before - after).abs() > 1.0,
        "cards adapt when the window resizes"
    );
    let [x, _, width, _] = probe.rect("ProjectsList").unwrap();
    for index in 1..=8 {
        if let Some([left, _, card_width, _]) = probe.rect(&format!("Recent_{index}")) {
            assert!(
                left >= x && left + card_width <= x + width + 1.0,
                "card {index} overflows the column: {left} + {card_width} > {x} + {width}"
            );
        }
    }
}

#[test]
fn duplicate_project_name_blocks_creation() {
    let scratch = Scratch::new("taken");
    std::fs::create_dir_all(scratch.projects().join("My Game")).unwrap();
    std::fs::write(scratch.projects().join("My Game").join("notes.txt"), "mine").unwrap();
    let (_host, mut probe) = mount(HomeHost::new(true), false);
    assert!(
        probe.holds("NewProjectSheet"),
        "`home --new` opens on New Project"
    );
    assert_eq!(
        probe.content("NewProjectNameBox").as_deref(),
        Some("My Game 2"),
        "the suggested name is free"
    );
    typed(&mut probe, "NewProjectNameBox", "My Game");
    let where_ = probe.content("NewProjectWhere").unwrap_or_default();
    assert!(where_.contains("already exists"), "{where_}");
    assert!(probe.press("NewProjectCreate", 3));
    assert_eq!(
        launch::next(),
        None,
        "Create is off while the folder is taken"
    );
    assert!(probe.press("NewProjectCancel", 3));
    assert!(!probe.holds("NewProjectSheet"));
}

#[test]
fn projects_page_finds_projects_by_name() {
    let scratch = Scratch::new("search");
    scratch.project("Kart Racer");
    scratch.project("Space Race");
    scratch.project("Tower Defense");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    assert!(probe.holds("ProjectsList"));
    typed(&mut probe, "ProjectsSearchBox", "tower");
    let shown = probe.text_under("ProjectsList");
    assert!(shown.contains(&"Tower Defense".to_owned()), "{shown:?}");
    assert!(!shown.contains(&"Kart Racer".to_owned()), "{shown:?}");
    typed(&mut probe, "ProjectsSearchBox", "zzz");
    assert!(probe.holds("ProjectsNoMatches"));
}

#[test]
fn folder_picker_rejects_nonproject_directory() {
    let scratch = Scratch::new("refuse");
    let (host, mut probe) = mount(HomeHost::new(false), false);
    let error = host
        .invoke("home.open", &json!({ "path": scratch.state }))
        .unwrap_err();
    assert!(error.message.contains("No asterune.json found"), "{error}");
    let project = scratch.project("Real One");
    host.events
        .borrow_mut()
        .push(json!({ "kind": "homeFolder", "purpose": "open", "path": project }));
    probe.step(3);
    assert_eq!(launch::next(), opens(&project));
}

#[test]
fn state_names_version_and_templates() {
    let _scratch = Scratch::new("state");
    let host = HomeHost::new(false);
    let state = host.invoke("home.state", &Value::Null).unwrap();
    assert_eq!(state["version"], crate::VERSION);
    let templates: Vec<&str> = state["templates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|template| template["id"].as_str())
        .collect();
    assert_eq!(templates, ["baseplate", "first-person", "vr", "empty"]);
}

#[test]
fn failed_project_open_reports_error_once() {
    let _scratch = Scratch::new("notice");
    let host = HomeHost::new(false).with_notice(Some("Kart could not be opened: broken".into()));
    let (host, mut probe) = mount(host, false);
    assert!(probe.holds("HomeNotice"));
    assert!(
        probe
            .text_under("HomeNotice")
            .iter()
            .any(|text| text.contains("Kart could not be opened")),
        "{:?}",
        probe.text_under("HomeNotice")
    );
    let again = host.invoke("home.state", &Value::Null).unwrap();
    assert!(again["notice"].is_null(), "said once");
    probe.key("Escape", false, false, 3);
    assert!(!probe.holds("HomeNotice"), "Escape puts it away");
}

#[test]
fn shortcut_opens_new_project_and_escape_closes() {
    let _scratch = Scratch::new("keys");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    probe.key("KeyN", true, false, 3);
    assert!(probe.holds("NewProjectSheet"), "Ctrl+N");
    probe.key("Escape", false, false, 3);
    assert!(!probe.holds("NewProjectSheet"), "Escape");
    probe.key("KeyN", true, true, 3);
    assert!(probe.holds("NewProjectSheet"), "Ctrl+Shift+N, as in Studio");
}

#[test]
fn project_open_blocks_further_input() {
    let scratch = Scratch::new("once");
    let first = scratch.project("First");
    let second = scratch.project("Second");
    for project in [&first, &second] {
        projects::pin(project, true).unwrap();
    }
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let row = |probe: &ShellProbe, name: &str| {
        ["RailProject_1", "RailProject_2"]
            .into_iter()
            .find(|row| probe.text_under(row).iter().any(|text| text == name))
            .unwrap_or_else(|| panic!("{name} is pinned"))
    };
    let (chosen, other) = (row(&probe, "First"), row(&probe, "Second"));
    assert!(probe.press(chosen, 1));
    assert_eq!(launch::next(), opens(&first));
    assert!(probe.press(other, 1) || probe.window_closed());
    assert!(probe.press("InspectorOpen", 1) || probe.window_closed());
    assert_eq!(launch::next(), opens(&first), "the first choice stands");
}

#[test]
fn hover_preserves_card_button_positions() {
    let scratch = Scratch::new("hover");
    scratch.project("Kart Racer");
    scratch.project("Space Race");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let settle = |probe: &mut ShellProbe| {
        std::thread::sleep(std::time::Duration::from_millis(120));
        probe.step(2);
    };
    assert!(!probe.shown("RecentMore"), "hidden at rest");
    let [x, y, w, h] = probe.rect("Recent_1").expect("the card");
    probe.mouse_move((x + w / 2.0, y + h - 12.0), 2);
    settle(&mut probe);
    let [bx, by, bw, bh] = probe.rect("RecentMore").expect("shown on hover");
    let from = (x + w / 2.0, y + h - 12.0);
    let to = (bx + bw / 2.0, by + bh / 2.0);
    for step in 1..=6 {
        let t = step as f32 / 6.0;
        probe.mouse_move(
            (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t),
            1,
        );
        assert!(probe.shown("RecentMore"), "still there at step {step}");
    }
    for _ in 0..3 {
        settle(&mut probe);
        assert!(probe.shown("RecentMore"), "and stays under the pointer");
    }
    probe.mouse_move((x + w / 2.0, y + h + 200.0), 2);
    settle(&mut probe);
    settle(&mut probe);
    assert!(!probe.shown("RecentMore"), "gone once the pointer has left");
}

#[test]
fn project_list_makes_only_rows_in_view() {
    let scratch = Scratch::new("long-list");
    for index in 0..40 {
        scratch.project(&format!("Game {index}"));
    }
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("Tab_list", 12));
    let rows = |probe: &ShellProbe| {
        let mut rows: Vec<usize> = probe
            .names_with_prefix("Recent_")
            .iter()
            .map(|name| name["Recent_".len()..].parse().unwrap())
            .collect();
        rows.sort_unstable();
        rows
    };
    let [x, y, width, height] = probe.rect("ProjectsScroll").unwrap();
    let [_, _, _, row] = probe.rect("Recent_1").unwrap();
    let fit = (height / row).ceil() as usize;
    let first = rows(&probe);
    assert_eq!(first[0], 1);
    assert!((fit - 1..=fit + 1).contains(&first.len()), "{first:?}");
    for _ in 0..40 {
        probe.scroll_at((x + width / 2.0, y + height / 2.0), -3.0, 1);
    }
    probe.step(12);
    let last = rows(&probe);
    assert_eq!(last.last(), Some(&40));
    assert!(last.len() <= fit + 1, "{last:?}");
    let bottom = probe.rect("Recent_40").unwrap();
    assert!(
        bottom[1] + bottom[3] <= y + height,
        "the last row can be scrolled into view"
    );
}

#[test]
fn project_list_persists_layout_and_sort_order() {
    let scratch = Scratch::new("view");
    scratch.project("Apple Hunt");
    scratch.project("Zebra Run");
    let (host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    assert!(probe.press("Tab_list", 3), "the list layout");
    assert_eq!(projects::view().layout, "list", "kept for next time");
    assert!(probe.shown("RecentPath"), "rows say where each project is");
    let names = |probe: &ShellProbe| -> Vec<String> {
        ["Recent_1", "Recent_2"]
            .iter()
            .filter_map(|row| {
                probe
                    .text_under(row)
                    .into_iter()
                    .find(|text| text == "Apple Hunt" || text == "Zebra Run")
            })
            .collect()
    };
    assert_eq!(names(&probe), ["Zebra Run", "Apple Hunt"], "newest first");
    assert!(probe.press("ProjectsSort", 3));
    assert!(probe.press("Option_name", 3), "{:?}", probe.logs);
    assert_eq!(names(&probe), ["Apple Hunt", "Zebra Run"], "by name");
    assert_eq!(projects::view().sort, "name");
    let state = host
        .invoke("home.setView", &json!({ "layout": "sideways" }))
        .unwrap();
    assert_eq!(
        state["view"]["layout"], "list",
        "what it does not know is left alone"
    );
}

#[test]
fn first_launch_displays_splash_over_home() {
    let _scratch = Scratch::new("splash");
    let host = HomeHost::new(false);
    host.splash.borrow_mut().pretend = Some(Some(0.2));
    let (host, mut probe) = mount(host, false);
    assert!(
        !probe.reveal_asked(),
        "not before the splash has been up a moment"
    );
    let said = host
        .splash
        .borrow()
        .said
        .clone()
        .expect("it told the splash");
    assert_eq!(said.status, "Starting…");
    host.splash.borrow_mut().pretend = Some(Some(1.5));
    probe.step(2);
    assert!(probe.reveal_asked(), "then it shows its window");
    host.invoke("shell.revealed", &Value::Null).unwrap();
    assert_eq!(
        host.invoke("shell.splash", &Value::Null).unwrap()["show"],
        false
    );

    let (_host, probe) = mount(HomeHost::new(false), false);
    assert!(!probe.reveal_asked(), "the window was never hidden");
}

fn settle_jobs(probe: &mut ShellProbe, until: impl Fn(&ShellProbe) -> bool) -> bool {
    for _ in 0..100 {
        probe.step(2);
        if until(probe) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    false
}

#[test]
fn second_click_opens_selected_project() {
    let scratch = Scratch::new("choose");
    let older = scratch.project("Kart Racer");
    let newer = scratch.project("Space Race");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    assert_eq!(
        probe.content("InspectorName").as_deref(),
        Some("Space Race"),
        "the first project is chosen to begin with"
    );
    assert!(probe.press("Recent_2", 3), "one click chooses");
    assert_eq!(launch::next(), None, "and does not open");
    assert_eq!(
        probe.content("InspectorName").as_deref(),
        Some("Kart Racer")
    );
    assert!(
        settle_jobs(&mut probe, |probe| probe
            .text_under("ProjectFact_size")
            .iter()
            .any(|text| text.ends_with('B'))),
        "its size is measured: {:?}",
        probe.text_under("ProjectFact_size")
    );
    assert!(
        probe.press("Recent_2", 1),
        "a second click soon after opens"
    );
    assert_eq!(launch::next(), opens(&older));
    let _ = newer;
}

#[test]
fn enter_opens_chosen_project() {
    let scratch = Scratch::new("enter");
    let only = scratch.project("Kart Racer");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    probe.key("Enter", false, false, 3);
    assert_eq!(launch::next(), opens(&only));
}

#[test]
fn project_is_renamed_from_menu() {
    let scratch = Scratch::new("rename");
    let project = scratch.project("Kart Racer");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    assert!(probe.press("InspectorMore", 3));
    assert!(probe.press("MenuEntry_rename", 3));
    assert!(probe.holds("RenameDialog"));
    typed(&mut probe, "NameBox", "Drift Kings");
    assert!(probe.press("NameConfirm", 3));
    assert!(!probe.holds("RenameDialog"), "put away once done");
    assert_eq!(projects::name_of(&project), "Drift Kings");
    assert_eq!(
        probe.content("InspectorName").as_deref(),
        Some("Drift Kings")
    );
    assert!(project.ends_with("Kart Racer"), "the folder keeps its name");
}

#[test]
fn duplication_creates_sibling_project() {
    let scratch = Scratch::new("duplicate");
    let project = scratch.project("Kart Racer");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_projects", 3));
    assert!(probe.press("InspectorDuplicate", 3));
    assert!(probe.holds("DuplicateDialog"));
    assert!(probe.press("NameConfirm", 3));
    let copy = project.with_file_name("Kart Racer Copy");
    assert!(
        settle_jobs(&mut probe, |probe| probe.holds("HomeToast")),
        "it says when the copy is ready"
    );
    assert_eq!(projects::name_of(&copy), "Kart Racer Copy");
    assert_eq!(
        probe.content("InspectorName").as_deref(),
        Some("Kart Racer Copy"),
        "and the copy is chosen"
    );
}

#[test]
fn folder_of_projects_is_added_to_list() {
    let scratch = Scratch::new("scan");
    let games = scratch.state.join("Games");
    crate::StudioProject::create(games.join("One"), "One").unwrap();
    crate::StudioProject::create(games.join("Nested/Two"), "Two").unwrap();
    let (host, _probe) = mount(HomeHost::new(false), false);
    let answer = host.invoke("home.scan", &json!({ "path": games })).unwrap();
    assert_eq!(answer["found"], 2);
    assert_eq!(answer["added"], 2);
    let again = host.invoke("home.scan", &json!({ "path": games })).unwrap();
    assert_eq!(again["added"], 0, "known ones are not added twice");
    assert_eq!(projects::recent().len(), 2);
}

#[test]
fn version_flyout_displays_and_copies_build_info() {
    let _scratch = Scratch::new("version");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("RailVersion", 3));
    assert!(probe.holds("HomeVersion"));
    assert_eq!(
        probe.content("VersionNumber").as_deref(),
        Some(crate::VERSION)
    );
    assert!(probe.press("VersionCopy", 3));
    assert!(
        probe
            .text_under("VersionCopy")
            .iter()
            .any(|text| text == "Copied"),
        "the button says it is done"
    );
    assert!(probe.press("VersionSetup", 3));
    assert!(!probe.holds("HomeVersion"), "the flyout makes way");
    assert!(probe.holds("SetupSheet"), "the setup opens again");
    assert!(probe.press("SetupSkip", 3));
    assert!(!probe.holds("SetupSheet"));
}

fn updated_start() -> asterune_update::client::Startup {
    let version = |text: &str| asterune_version::Version::parse(text).unwrap();
    asterune_update::client::Startup {
        updated_from: Some(version("26.1.2")),
        notes: Some(asterune_update::client::state::Notes {
            version: version("26.1.3"),
            notes: "## Studio\n\n- **Updates**: Studio checks for updates and\n  installs them.\n- A `setup-asterune` [Action](https://github.com/AsteruneLabs/setup-asterune).\n\n## Fixes\n\n1. Terrain saves its water again.\n".into(),
            url: Some("https://github.com/AsteruneLabs/asterune/releases/tag/v26.1.3".into()),
        }),
        ..Default::default()
    }
}

pub(crate) const RICH_NOTES: &str = "## Highlights\n\nStudio now **updates itself**: it checks in the background, downloads the next build while you work, and asks before it restarts. See the [update guide](https://asterune.dev/docs/updates).\n\n> [!NOTE]\n> Beta builds keep their own settings folder, so trying one never touches your stable setup.\n\n### What changed\n\n- **Inbox**: notes like these draw as real Markdown, with `code`, *emphasis*, ~~old words~~ and links.\n- Settings \u{203a} Updates shows the channel and a *Restart now* button once a build is ready.\n  - Nested lists keep their own markers.\n\n- [x] Delta downloads\n- [ ] Roll back from the Inbox\n\n| Platform | Package | Size |\n|:--|:--|--:|\n| Linux | tar.zst | 84 MB |\n| Windows | zip | 91 MB |\n\n```sh\nasterune-release manifest verify --manifest beta.json\n```\n\n1. Terrain saves its water again.\n2. Undo after a paste restores the selection.[^1]\n\n> Quoted words keep their bar.\n\n---\n\n[^1]: Only in projects opened since 26.1.\n";

pub(crate) fn updated_with(notes: &str) -> asterune_update::client::Startup {
    let version = |text: &str| asterune_version::Version::parse(text).unwrap();
    asterune_update::client::Startup {
        updated_from: Some(version("26.1.2")),
        notes: Some(asterune_update::client::state::Notes {
            version: version("26.1.3"),
            notes: notes.into(),
            url: Some("https://github.com/AsteruneLabs/asterune/releases/tag/v26.1.3".into()),
        }),
        ..Default::default()
    }
}

#[test]
fn update_shows_release_notes_once() {
    let _scratch = Scratch::new("whats-new");
    crate::updates::pin_startup_for_test(Some(updated_start()));
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.holds("NewsDialog"), "the notes open over Home");
    assert!(probe.holds("NewsNotes"), "with a link to read them online");
    assert!(probe.press("NewsClose", 3));
    assert!(!probe.holds("NewsDialog"));
    drop(probe);
    let (_host, probe) = mount(HomeHost::new(false), false);
    assert!(!probe.holds("NewsDialog"), "seen once, not again");
    crate::updates::pin_startup_for_test(None);
}

#[test]
#[ignore]
fn home_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the home page captures");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let shot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..12 {
            probe.step(10);
            std::thread::sleep(std::time::Duration::from_millis(60));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let path = dir.join(name);
            image::RgbaImage::from_raw(1280, 800, rgba)
                .unwrap()
                .save(&path)
                .unwrap();
            eprintln!("wrote {}", path.display());
        }
    };

    {
        let _scratch = Scratch::new("capture-first");
        let (_host, mut probe) = mount(HomeHost::new(false), true);
        if probe.rgba.is_none() {
            eprintln!("no GPU adapter; skipping the home captures");
            return;
        }
        shot(&mut probe, "home-first.png");
    }
    {
        let _scratch = Scratch::new("capture-news");
        crate::updates::pin_startup_for_test(Some(updated_with(RICH_NOTES)));
        let (_host, mut probe) = mount(HomeHost::new(false), true);
        shot(&mut probe, "home-whats-new.png");
        crate::updates::pin_startup_for_test(None);
    }
    let scratch = Scratch::new("capture-returning");
    for name in [
        "Space Race",
        "Kart Racer",
        "Tower Defense",
        "Haunted Mansion",
    ] {
        scratch.project(name);
    }
    for (name, from, to) in [
        ("Kart Racer", [240u8, 150, 70], [60u8, 70, 130]),
        ("Tower Defense", [90u8, 160, 90], [30u8, 50, 40]),
    ] {
        let root = scratch.state.join("Elsewhere").join(name);
        let picture = super::thumbnails::path(&root);
        std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(640, 360, |_, y| {
            let t = y as f32 / 359.0;
            image::Rgb(std::array::from_fn(|i| {
                (from[i] as f32 * (1.0 - t) + to[i] as f32 * t) as u8
            }))
        })
        .save(&picture)
        .unwrap();
    }
    let kart = scratch.state.join("Elsewhere").join("Kart Racer");
    std::fs::create_dir_all(kart.join(".git")).unwrap();
    std::fs::write(kart.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
    for version in [
        "2026-10-28-033243-000",
        "2026-10-29-101500-000",
        "2026-10-30-090000-000",
    ] {
        std::fs::create_dir_all(kart.join(".asterune/history").join(version)).unwrap();
    }
    std::fs::write(
        kart.join("README.md"),
        "# Kart Racer\n\nArcade kart racing round a harbour town at sunset: drift boosts, item boxes and a three-lap time trial.\n",
    )
    .unwrap();
    let gone = scratch.project("Old Prototype");
    std::fs::remove_dir_all(&gone).unwrap();
    projects::record(&kart).unwrap();
    projects::pin(&kart, true).unwrap();
    let (_host, mut probe) = mount(HomeHost::new(false), true);
    shot(&mut probe, "home-returning.png");
    assert!(probe.press("HomePage_projects", 3));
    shot(&mut probe, "home-projects.png");
    assert!(probe.press("Tab_list", 3));
    if let Some([x, y, w, h]) = probe.rect("Recent_2") {
        probe.mouse_move((x + w / 2.0, y + h / 2.0), 4);
    }
    shot(&mut probe, "home-projects-list.png");
    assert!(probe.press("Tab_grid", 3));
    assert!(probe.press("InspectorMore", 3));
    shot(&mut probe, "home-projects-menu.png");
    probe.key("Escape", false, false, 3);
    if let Some([x, y, w, h]) = probe.rect("InspectorReveal") {
        probe.mouse_move((x + w / 2.0, y + h / 2.0), 4);
    }
    shot(&mut probe, "home-hint.png");
    assert!(probe.press("InspectorDuplicate", 3));
    shot(&mut probe, "home-duplicate.png");
    probe.key("Escape", false, false, 3);
    assert!(probe.press("HomePage_learn", 3));
    shot(&mut probe, "home-learn.png");
    assert!(probe.press("RailVersion", 3));
    shot(&mut probe, "home-version.png");
    probe.key("Escape", false, false, 3);
    assert!(probe.press("RailNewProject", 3));
    assert!(probe.press("Template_first-person", 3));
    shot(&mut probe, "home-new-project.png");
    probe.key("Escape", false, false, 3);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore]
fn home_themes_and_sizes_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the home page captures");
        return;
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    let shot = |probe: &mut ShellProbe, (width, height): (u32, u32), name: &str| {
        probe.resize(width, height, 8);
        for _ in 0..8 {
            probe.step(10);
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(width, height, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
        }
    };
    let usual = (1280, 800);
    let scratch = Scratch::new("capture-looks");
    std::fs::create_dir_all(scratch.projects().join("Taken")).unwrap();
    std::fs::write(scratch.projects().join("Taken").join("notes.txt"), "mine").unwrap();
    crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
    let set = |name: &str, value: Value| crate::settings::set_deferred(name, &value).unwrap();
    set(
        crate::settings::SETUP_VERSION,
        json!(crate::telemetry::SETUP_VERSION),
    );
    set("appearance.theme", json!("paper"));
    let (_host, mut probe) = mount(HomeHost::new(false), true);
    shot(&mut probe, usual, "looks-paper-first.png");
    assert!(probe.press("RailNewProject", 3));
    assert!(probe.press("NewProjectLanguage_rust", 3));
    shot(&mut probe, usual, "looks-paper-new.png");
    drop(probe);

    set("appearance.theme", json!("ink"));
    set("appearance.accent", json!("teal"));
    let (_host, mut probe) = mount(HomeHost::new(false), true);
    shot(&mut probe, usual, "looks-teal-first.png");
    shot(&mut probe, (900, 600), "looks-small-first.png");
    shot(&mut probe, (1920, 1080), "looks-large-first.png");
    assert!(probe.press("EmptyNewProject", 3));
    typed(&mut probe, "NewProjectNameBox", "Taken");
    shot(&mut probe, usual, "looks-taken-new.png");
    shot(&mut probe, (900, 600), "looks-small-new.png");
    drop(probe);

    for name in [
        "Space Race",
        "Kart Racer",
        "Tower Defense",
        "Haunted Mansion",
    ] {
        let project = scratch.project(name);
        projects::pin(&project, name != "Space Race").unwrap();
    }
    let _pinned = PinnedPhase::ready("99.1.0");
    set("appearance.accent", json!("violet"));
    for theme in ["ink", "paper"] {
        set("appearance.theme", json!(theme));
        let (_host, mut probe) = mount(HomeHost::new(false), true);
        shot(&mut probe, usual, &format!("looks-{theme}-pinned.png"));
        shot(
            &mut probe,
            (900, 600),
            &format!("looks-{theme}-small-pinned.png"),
        );
    }
    for (state, phase) in [
        (
            "downloading",
            PinnedPhase::downloading as fn(&str, f32) -> PinnedPhase,
        ),
        ("withdrawn", |_, _| PinnedPhase::withdrawn()),
    ] {
        let _pinned = phase("99.1.0", 0.6);
        set("appearance.theme", json!("ink"));
        let (_host, mut probe) = mount(HomeHost::new(false), true);
        shot(&mut probe, usual, &format!("looks-ink-{state}.png"));
    }
    crate::settings::pin_for_test(None);
}

#[test]
fn home_feature_uses_scoped_commands_and_events() {
    use asterune_game_core::{ScriptHost, ScriptLogLevel, World, WorldRef};

    fn run_checked(host: &ScriptHost, source: &str, name: &str) {
        host.run_internal(source, name).expect("execute the spec");
        let logs = host.drain_logs();
        for log in &logs {
            assert_ne!(log.level, ScriptLogLevel::Error, "{}", log.message);
        }
        assert!(
            logs.iter().any(|log| log.message.contains("cases passed")),
            "{name} did not finish: {logs:?}"
        );
    }

    let mut world = World::new();
    crate::studio_assets::install_modules(&mut world);
    let host = ScriptHost::new_studio(WorldRef::new(world), "home feature").unwrap();
    run_checked(
        &host,
        include_str!("../host/tests/home_feature.astra"),
        "home_feature",
    );
}

#[test]
fn every_home_control_has_name() {
    let _scratch = Scratch::new("access");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    let tree = probe.accessibility();
    for landmark in ["HomeRail", "HomePageCard"] {
        let node = tree
            .named(landmark)
            .unwrap_or_else(|| panic!("{landmark} is in the tree"));
        assert_eq!(
            node.role,
            asterune_game_core::gui::access::AccessibleRole::Region
        );
        assert!(!node.name.is_empty(), "{landmark} is named");
    }
    let mut missing = tree.unnamed_controls();
    probe.press("Rail_learn", 12);
    missing.extend(probe.accessibility().unnamed_controls());
    missing.dedup();
    assert!(missing.is_empty(), "controls with no name: {missing:#?}");
}

#[test]
fn keyboard_reaches_every_home_control() {
    let _scratch = Scratch::new("reach");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    for page in ["Rail_projects", "Rail_learn"] {
        probe.press(page, 12);
        let (problems, rested) = crate::test_support::keyboard_reach(&mut probe, None);
        assert!(problems.is_empty(), "{page}: {problems:#?}");
        assert!(rested > 8, "{page}: Tab walks Home ({rested})");
    }
}

#[test]
fn team_page_joins_server_with_invite() {
    let _scratch = Scratch::new("collaborate-join");
    let Some(collab) = crate::test_support::start_collaborate_server("home-join") else {
        return;
    };
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(probe.press("HomePage_collaborate", 3));
    assert!(probe.holds("HomeCollaborate"), "the Collaborate page shows");
    typed(&mut probe, "CollaborateBox_invite", &collab.invite);
    assert!(probe.press("Collaborate_look", 3));
    let settle = |probe: &mut ShellProbe, name: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            probe.step(2);
            if probe.holds(name) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    assert!(
        settle(&mut probe, "CollaborateBox_name"),
        "the invite asks for a name: {:?} {:#?}",
        probe.text_under("HomeCollaborate"),
        _host.invoke("collaborate.state", &json!({}))
    );
    typed(&mut probe, "CollaborateBox_name", "Mia");
    assert!(probe.press("Collaborate_join", 3));
    assert!(
        settle(&mut probe, "CollaborateRow_account"),
        "signed in: {:?}",
        probe.text_under("HomeCollaborate")
    );
    let texts = probe.text_under("HomeCollaborate");
    assert!(
        texts.iter().any(|text| text == "Signed in as Mia"),
        "{texts:?}"
    );
}

#[test]
fn device_code_authenticates_second_studio() {
    let _scratch = Scratch::new("collaborate-device");
    let Some(collab) = crate::test_support::start_collaborate_server("home-device") else {
        return;
    };
    let settle = |probe: &mut ShellProbe, name: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::time::Instant::now() < deadline {
            probe.step(2);
            if probe.holds(name) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        false
    };
    let code = {
        let (host, mut probe) = mount(HomeHost::new(false), false);
        assert!(probe.press("HomePage_collaborate", 3));
        typed(&mut probe, "CollaborateBox_invite", &collab.invite);
        assert!(probe.press("Collaborate_look", 3));
        assert!(settle(&mut probe, "CollaborateBox_name"));
        typed(&mut probe, "CollaborateBox_name", "Mia");
        assert!(probe.press("Collaborate_join", 3));
        assert!(
            settle(&mut probe, "Collaborate_linkDevice"),
            "{:?}",
            probe.text_under("HomeCollaborate")
        );
        assert!(probe.press("Collaborate_linkDevice", 3));
        assert!(
            settle(&mut probe, "Collaborate_deviceCode"),
            "the code shows: {:?}",
            probe.text_under("HomeCollaborate")
        );
        let state = host.invoke("collaborate.state", &json!({})).unwrap();
        let code = state["deviceCode"]["code"].as_str().unwrap().to_owned();
        assert!(
            probe
                .text_under("HomeCollaborate")
                .iter()
                .any(|text| text.contains(&code)),
            "{:?}",
            probe.text_under("HomeCollaborate")
        );
        code
    };

    crate::collaborate::fresh_hub_for_test();
    let (host, mut probe) = mount(HomeHost::new(false), false);
    let state = host
        .invoke("collaborate.addServer", &json!({ "url": collab.url }))
        .unwrap();
    let url = state["servers"][0]["url"].as_str().unwrap().to_owned();
    assert!(probe.press("HomePage_collaborate", 3));
    let field = format!("CollaborateBox_deviceCode-{url}");
    assert!(
        settle(&mut probe, &field),
        "{:?}",
        probe.text_under("HomeCollaborate")
    );
    typed(&mut probe, &field, &format!(" {} ", code.to_lowercase()));
    assert!(probe.press("Collaborate_claim", 3));
    assert!(
        settle(&mut probe, "CollaborateRow_account"),
        "signed in: {:?} {:#?}",
        probe.text_under("HomeCollaborate"),
        host.invoke("collaborate.state", &json!({}))
    );
    let texts = probe.text_under("HomeCollaborate");
    assert!(
        texts.iter().any(|text| text == "Signed in as Mia"),
        "{texts:?}"
    );
}

#[test]
fn home_shows_collaborate_only_with_experiment() {
    let _scratch = Scratch::new("collaborate-experiment");
    let refused = crate::collaborate::open_link("asterune://collaborate/join?invite=x")
        .expect_err("off, a link is refused");
    assert!(
        refused.contains("Settings › Advanced › Experiments"),
        "{refused}"
    );
    {
        let (_host, probe) = mount(HomeHost::new(false), false);
        assert!(probe.holds("HomePage_learn"), "Home's rail is drawn");
        assert!(
            !probe.holds("HomePage_collaborate"),
            "off: no Collaborate page"
        );
    }
    crate::test_support::collaborate_on();
    let (_host, probe) = mount(HomeHost::new(false), false);
    assert!(probe.holds("HomePage_collaborate"), "on: the page is there");
}

#[test]
fn invite_link_opens_home_on_invite() {
    let _scratch = Scratch::new("collaborate-link");
    let Some(collab) = crate::test_support::start_collaborate_server("home-link") else {
        return;
    };
    let page = collab.invite.replace(':', "%3A").replace('/', "%2F");
    let link = format!("asterune://collaborate/join?invite={page}");
    assert!(crate::collaborate::is_link(&link));
    crate::collaborate::open_link(&link).expect("the link is taken");
    let (_host, mut probe) = mount(HomeHost::new(false), false);
    assert!(
        probe.holds("HomeCollaborate"),
        "Home starts on the Collaborate page"
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !probe.holds("CollaborateBox_name") && std::time::Instant::now() < deadline {
        probe.step(2);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(
        probe.holds("CollaborateBox_name"),
        "the invite asks for a name: {:?}",
        probe.text_under("HomeCollaborate")
    );
}

/// Frame costs of Home and the setup: `HOME_BENCH_SIZE=1920x1080`, and
/// `HOME_BENCH_ONLY=<part of a name>` for some of them.
#[test]
#[ignore]
fn home_bench() {
    let size = std::env::var("HOME_BENCH_SIZE")
        .ok()
        .and_then(|size| {
            let (width, height) = size.split_once('x')?;
            Some((width.parse().ok()?, height.parse().ok()?))
        })
        .unwrap_or((1920, 1080));
    let only = std::env::var("HOME_BENCH_ONLY").unwrap_or_default();
    const DT: f32 = 1.0 / 60.0;
    let open = || {
        let host: Rc<dyn HostBridge> = Rc::new(HomeHost::new(false));
        let started = std::time::Instant::now();
        let mut probe = shell::probe(&config(), host, size, 1, false).expect("mount");
        eprintln!(
            "{:<22}{:>8.1} ms",
            "mount",
            started.elapsed().as_secs_f32() * 1000.0
        );
        probe.open_window().expect("a graphics device");
        for _ in 0..90 {
            probe.window_frame(DT).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        probe
    };
    let run = |probe: &mut ShellProbe,
               name: &str,
               frames: usize,
               each: &mut dyn FnMut(&mut ShellProbe, usize)| {
        if !name.contains(&only) {
            for at in 0..frames {
                each(probe, at);
                probe.window_frame(DT).unwrap();
            }
            return;
        }
        let costs: Vec<shell::WindowFrame> = (0..frames)
            .map(|at| {
                each(probe, at);
                probe.window_frame(DT).unwrap()
            })
            .collect();
        let at = |part: fn(&shell::WindowFrame) -> f32| {
            let mut all: Vec<f32> = costs.iter().map(part).collect();
            all.sort_by(f32::total_cmp);
            (
                all[all.len() / 2],
                all[all.len() * 95 / 100],
                all[all.len() - 1],
            )
        };
        let drawn = costs.iter().filter(|cost| cost.drew).count();
        let mut line = format!("{name:<22}{drawn:>4}/{frames:<4}");
        for (label, part) in [
            (
                "script",
                (|cost| cost.script) as fn(&shell::WindowFrame) -> f32,
            ),
            ("layout", |cost| cost.layout),
            ("build", |cost| cost.build),
            ("paint", |cost| cost.paint),
            ("cpu", shell::WindowFrame::cpu),
            ("gpu", |cost| cost.gpu),
        ] {
            let (mid, high, most) = at(part);
            line += &format!(" {label} {mid:5.2}/{high:5.2}/{most:5.1}");
        }
        eprintln!("{line}");
    };
    let sweep = |from: (f32, f32), to: (f32, f32), frames: usize| {
        move |probe: &mut ShellProbe, at: usize| {
            let t = at as f32 / frames as f32;
            probe.move_pointer((from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t));
        }
    };
    let press = |name: &'static str| {
        move |probe: &mut ShellProbe, at: usize| {
            if at == 0 {
                assert!(probe.activate(name), "{name} is there");
            }
        }
    };
    let (wide, tall) = (size.0 as f32, size.1 as f32);

    eprintln!("median/95th/worst ms at {}x{}", size.0, size.1);
    if only.is_empty() || only.starts_with("setup") {
        let scratch = Scratch::new("bench-setup");
        crate::settings::pin_for_test(Some(scratch.state.join("studio.json")));
        let mut probe = open();
        run(&mut probe, "setup.welcome", 90, &mut |_, _| {});
        run(&mut probe, "setup.to-look", 100, &mut press("SetupNext"));
        run(&mut probe, "setup.look", 90, &mut |_, _| {});
        run(
            &mut probe,
            "setup.pointer",
            90,
            &mut sweep((wide * 0.1, tall * 0.5), (wide * 0.9, tall * 0.5), 90),
        );
        run(
            &mut probe,
            "setup.theme",
            100,
            &mut press("SetupTheme_paper"),
        );
        run(
            &mut probe,
            "setup.to-workflow",
            100,
            &mut press("SetupNext"),
        );
        run(&mut probe, "setup.to-privacy", 100, &mut press("SetupNext"));
        run(
            &mut probe,
            "setup.level",
            60,
            &mut press("SetupTelemetry_3"),
        );
        run(&mut probe, "setup.finale", 168, &mut press("SetupFinish"));
        run(&mut probe, "setup.home-after", 60, &mut |_, _| {});
        crate::settings::pin_for_test(None);
    }
    if only.starts_with("setup") {
        return;
    }
    let scratch = Scratch::new("bench-home");
    for index in 0..40 {
        let root = scratch.project(&format!("Game {index}"));
        let picture = super::thumbnails::path(&root);
        std::fs::create_dir_all(picture.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(640, 360, |x, y| {
            image::Rgb([(x / 3) as u8, (y / 2) as u8, (index * 6) as u8])
        })
        .save(&picture)
        .unwrap();
        if index < 4 {
            projects::pin(&root, true).unwrap();
        }
    }
    let mut probe = open();
    run(&mut probe, "home.idle", 60, &mut |_, _| {});
    run(
        &mut probe,
        "home.pointer",
        180,
        &mut sweep((wide * 0.2, tall * 0.3), (wide * 0.7, tall * 0.9), 180),
    );
    run(
        &mut probe,
        "home.rail",
        90,
        &mut sweep((100.0, tall * 0.05), (100.0, tall * 0.95), 90),
    );
    run(&mut probe, "home.scroll", 120, &mut |probe, at| {
        probe.scroll_at(
            (wide * 0.4, tall * 0.6),
            if at < 60 { -1.0 } else { 1.0 },
            0,
        );
    });
    run(&mut probe, "home.search", 60, &mut |probe, at| {
        if at % 6 == 0 {
            probe.set_text("ProjectsSearchBox", &"Game 1"[..(at / 6 + 1).min(6)], 0);
        }
    });
    probe.set_text("ProjectsSearchBox", "", 0);
    run(&mut probe, "home.list", 60, &mut press("Tab_list"));
    run(&mut probe, "home.grid", 60, &mut press("Tab_grid"));
    run(&mut probe, "home.learn", 60, &mut press("HomePage_learn"));
    run(
        &mut probe,
        "home.projects",
        60,
        &mut press("HomePage_projects"),
    );
    run(&mut probe, "home.new", 60, &mut press("RailNewProject"));
    run(&mut probe, "home.new-type", 60, &mut |probe, at| {
        if at % 6 == 0 {
            probe.set_text("NewProjectNameBox", &"My Kart Game"[..at / 6 + 1], 0);
        }
    });
}
