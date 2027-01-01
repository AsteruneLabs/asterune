use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Arena")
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
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    (host, probe)
}

fn centre(rect: [f32; 4]) -> (f32, f32) {
    (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0)
}

fn open_profiler(host: &StudioHost, probe: &mut ShellProbe) {
    show_panel(host, probe, "Profiler");
    assert!(probe.press("Tab_Profiler", 20), "the Profiler has a tab");
    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    let at = centre(splitter);
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 260.0), 10);
    probe.step(20);
}

fn no_errors(probe: &ShellProbe) {
    let errors: Vec<&String> = probe
        .logs
        .iter()
        .filter(|line| {
            let lowered = line.to_lowercase();
            lowered.contains("error") || lowered.contains("attempt to") || lowered.contains("stack")
        })
        .collect();
    assert!(errors.is_empty(), "the Profiler logged: {errors:#?}");
}

#[test]
fn profiler_starts_empty_and_offers_to_record() {
    let (host, mut probe) = mount("profiler-empty", false);
    open_profiler(&host, &mut probe);
    assert!(
        probe.holds("ProfilerEmpty"),
        "an empty state before anything is recorded"
    );
    assert!(probe.holds("ProfilerRecordPlay"));
    assert!(probe.press("ProfilerRecord", 10));
    assert!(
        host.profiler.control.get().recording,
        "the record button records"
    );
    assert!(probe.press("ProfilerRecord", 10));
    assert!(!host.profiler.control.get().recording);
    no_errors(&probe);
}

#[test]
fn every_profiler_view_draws_recording() {
    let (host, mut probe) = mount("profiler-views", false);
    host.force_profile("Client", 600);
    open_profiler(&host, &mut probe);
    probe.step(10);
    assert!(probe.holds("ProfilerGraphCanvas"), "the timeline is drawn");
    assert!(probe.holds("ProfilerStat_fps"));
    assert!(probe.holds("ProfilerLegend_scripts"));
    assert!(
        probe.holds("ProfilerBreakdown"),
        "the breakdown is the first view"
    );
    assert!(probe.holds("BreakdownRow_1"));
    for (view, element) in [
        ("frame", "ProfilerFrameLanes"),
        ("calltree", "ProfilerCallTree"),
        ("flame", "ProfilerFlameCanvas"),
        ("scripts", "ProfilerScripts"),
        ("scopes", "ProfilerScopes"),
        ("counters", "ProfilerCounter_astraHeap"),
        ("breakdown", "ProfilerBreakdown"),
    ] {
        assert!(
            probe.press(&format!("ProfilerView_{view}"), 10),
            "{view} has a button"
        );
        probe.step(6);
        assert!(probe.holds(element), "{view} shows {element}");
        no_errors(&probe);
    }
    assert!(probe.press("ProfilerView_calltree", 10));
    probe.step(6);
    assert!(probe.holds("CallRow_2"), "the hot path opens by itself");
    assert!(
        !probe.holds("ProfilerMode_bottom-up"),
        "a narrow detail bar folds the call order into its overflow"
    );
    assert!(probe.press("ProfilerDetailBarMore", 10));
    assert!(probe.press("MenuEntry_modes", 10));
    assert!(probe.press("MenuEntry_modes.bottom-up", 10));
    probe.step(6);
    assert!(probe.holds("CallRow_1"));
    no_errors(&probe);
}

#[test]
fn flame_view_updates_for_sources_with_and_without_samples() {
    let (host, mut probe) = mount("profiler-flame-empty", false);
    host.force_profile("Client", 60);
    host.force_profile("Quiet", 60);
    {
        let profiles = host.playtest.borrow().profiles();
        let mut store = profiles.lock().unwrap();
        crate::profiler::fixture::clear_samples(&mut store, "Quiet");
    }
    open_profiler(&host, &mut probe);
    assert!(probe.press("ProfilerView_flame", 10));
    assert!(probe.holds("ProfilerFlameCanvas"));
    assert!(probe.press("ProfilerSource", 10));
    assert!(probe.press("MenuEntry_source:Quiet", 10));
    assert!(probe.holds("ProfilerFlameEmpty"));
    assert!(probe.press("ProfilerSource", 10));
    assert!(probe.press("MenuEntry_source:Client", 10));
    assert!(probe.holds("ProfilerFlameCanvas"));
    no_errors(&probe);
}

#[test]
fn profiler_interval_clamps_large_integer_and_updates_revision() {
    let host = StudioHost::new(scratch_project("profiler-interval"));
    let before = host
        .invoke("profiler.state", &serde_json::json!({}))
        .unwrap();
    let answer = host
        .invoke(
            "profiler.configure",
            &serde_json::json!({
                "intervalUs": (1u64 << 32) + 250,
            }),
        )
        .unwrap();
    assert_eq!(answer["intervalUs"], 20_000);
    assert!(answer["revision"].as_u64() > before["revision"].as_u64());
    let recording = host
        .invoke(
            "profiler.configure",
            &serde_json::json!({ "recording": true }),
        )
        .unwrap();
    assert!(recording["revision"].as_u64() > answer["revision"].as_u64());
}

#[test]
fn profiler_bar_click_inspects_frame() {
    let (host, mut probe) = mount("profiler-click", false);
    host.force_profile("Client", 600);
    open_profiler(&host, &mut probe);
    probe.step(6);
    let graph = probe.rect("ProfilerGraphCanvas").expect("the graph");
    let at = (graph[0] + graph[2] * 0.7, graph[1] + graph[3] * 0.5);
    probe.mouse_down(at, 0);
    probe.mouse_up(0);
    probe.mouse_down(at, 0);
    probe.mouse_up(8);
    probe.step(6);
    assert!(
        probe.holds("ProfilerFrameLanes"),
        "a double click opens the frame"
    );
    assert!(probe.holds("ProfilerPreviousFrame"));
    assert!(probe.holds("FrameTitle"));
    assert!(probe.press("ProfilerNextFrame", 10));
    probe.step(4);
    assert!(probe.holds("ProfilerClearSelection"));
    assert!(probe.press("ProfilerClearSelection", 10));
    assert!(probe.press("ProfilerLive", 10), "back to following");
    no_errors(&probe);
}

#[test]
fn comparing_with_baseline_shows_deltas() {
    let (host, mut probe) = mount("profiler-compare", false);
    host.force_profile("Client", 400);
    host.force_profile("Before", 200);
    open_profiler(&host, &mut probe);
    probe.step(6);
    assert!(probe.press("ProfilerSource", 10));
    assert!(
        probe.press("MenuEntry_compare", 10),
        "the sources menu offers a comparison"
    );
    assert!(probe.press("MenuEntry_baseline:Before", 10));
    probe.step(6);
    assert!(
        probe.holds("ProfilerBaseline"),
        "the toolbar says what it compares with"
    );
    assert!(probe.holds("StatDelta"), "the numbers carry their change");
    assert!(probe.holds("Column_delta"), "and so does the breakdown");
    assert!(probe.press("ProfilerView_scripts", 10));
    probe.step(4);
    assert!(probe.holds("Column_delta"));
    assert!(
        probe.press("ProfilerBaseline", 10),
        "pressing it stops comparing"
    );
    probe.step(4);
    assert!(!probe.holds("ProfilerBaseline"));
    no_errors(&probe);
}

#[test]
#[ignore]
fn profiler_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Profiler captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("profiler-capture", true);
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    host.force_profile("Compact", 600);
    show_panel(&host, &mut probe, "Profiler");
    assert!(probe.press("Tab_Profiler", 20));
    probe.step(10);
    shoot(&mut probe, "profiler-00-compact.png");
    host.playtest
        .borrow()
        .profiles()
        .lock()
        .unwrap()
        .clear(None);
    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    let at = centre(splitter);
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 260.0), 10);
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(10);
    shoot(&mut probe, "profiler-00-empty.png");
    host.force_profile("Client", 900);
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(10);
    shoot(&mut probe, "profiler-01-breakdown.png");
    probe.press("ProfilerLegend_scripts", 4);
    let graph = probe.rect("ProfilerGraphCanvas").expect("the graph");
    probe.mouse_move((graph[0] + graph[2] * 0.62, graph[1] + graph[3] * 0.55), 6);
    shoot(&mut probe, "profiler-02-hover.png");
    for view in ["calltree", "flame", "scripts", "scopes", "counters"] {
        assert!(probe.press(&format!("ProfilerView_{view}"), 10));
        shoot(&mut probe, &format!("profiler-03-{view}.png"));
    }
    probe.mouse_down((graph[0] + graph[2] * 0.40, graph[1] + graph[3] * 0.5), 2);
    probe.mouse_move((graph[0] + graph[2] * 0.55, graph[1] + graph[3] * 0.5), 2);
    probe.mouse_up(6);
    assert!(probe.press("ProfilerView_breakdown", 10));
    shoot(&mut probe, "profiler-04-selection.png");
    assert!(probe.press("ProfilerWorst", 10));
    shoot(&mut probe, "profiler-05-frame.png");
    assert!(probe.press("ProfilerSettings", 10));
    shoot(&mut probe, "profiler-06-settings.png");
    probe.key("Escape", false, false, 4);
    host.force_profile("Baseline run", 300);
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(6);
    assert!(probe.press("ProfilerSource", 10));
    assert!(probe.press("MenuEntry_compare", 10));
    assert!(probe.press("MenuEntry_baseline:Baseline run", 10));
    assert!(probe.press("ProfilerLive", 10));
    assert!(probe.press("ProfilerView_scripts", 10));
    shoot(&mut probe, "profiler-07-compare.png");
    assert!(probe.press("ProfilerBaseline", 10));
    assert!(probe.press("ProfilerSettings", 10));
    assert!(probe.press("MenuEntry_graph", 10));
    assert!(probe.press("MenuEntry_graph:heat", 10));
    assert!(probe.press("ProfilerView_breakdown", 10));
    shoot(&mut probe, "profiler-08-heat.png");
    probe.press("Tab_View", 10);
    probe.press("Ribbon_layouts", 10);
    assert!(probe.press("MenuEntry_dock-preset-profiling", 40));
    assert!(probe.press("ProfilerSettings", 10));
    assert!(probe.press("MenuEntry_graph", 10));
    assert!(probe.press("MenuEntry_graph:stacked", 10));
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(10);
    shoot(&mut probe, "profiler-09-preset.png");
}
