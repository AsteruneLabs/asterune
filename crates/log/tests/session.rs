use std::time::Duration;

#[test]
fn session_writes_file_and_taps() {
    let directory = asterune_testkit::scratch("log-session");
    // Safety: nothing else in this test binary reads the environment yet.
    unsafe {
        std::env::remove_var(asterune_env::LOG.name());
        std::env::remove_var(asterune_env::LOG_FILE.name());
        std::env::remove_var(asterune_env::LOG_PIPE.name());
        std::env::set_var(asterune_env::LOG_DIR.name(), &directory);
    }
    assert!(asterune_log::init(asterune_log::Config {
        program: "probe".into(),
        product: "Probe 1.0 (abc1234)".into(),
        directory: None,
        header: vec!["application com.example.probe".into()],
        filter: None,
        console: asterune_log::Console::Off,
    }));
    assert!(
        !asterune_log::init(asterune_log::Config::default()),
        "a second init won"
    );
    let tap = asterune_log::Tap::new(tracing::Level::WARN, 16);

    tracing::info!(target: "asterune_engine::app", place = "Obby", "Place loaded");
    tracing::debug!(target: "asterune_engine::app", "not kept at the default level");
    tracing::info!(target: "wgpu_core::device", "not kept: a quiet library");
    log::warn!(target: "winit::platform", "a log-crate warning");
    for attempt in 0..50 {
        tracing::warn!(target: "asterune_engine::render", "Image 'a.png' failed to load (attempt {attempt})");
    }
    tracing::info!(target: "script", "hello from a script");

    asterune_log::set_filter(Some(&asterune_log::filter::verbose_spec()));
    tracing::debug!(target: "asterune_engine::app", "kept once verbose");
    asterune_log::set_filter(None);
    tracing::debug!(target: "asterune_engine::app", "dropped again");

    let tapped = tap.drain();
    assert!(
        tapped
            .iter()
            .all(|record| record.level <= tracing::Level::WARN)
    );
    assert!(
        tapped
            .iter()
            .any(|record| record.message.contains("log-crate warning"))
    );
    assert_eq!(
        tapped
            .iter()
            .filter(|record| record.message.contains("a.png"))
            .count(),
        5,
        "{tapped:?}"
    );

    asterune_log::finish();
    std::thread::sleep(Duration::from_millis(50));
    let path = asterune_log::file_path().expect("a log file").to_path_buf();
    assert!(path.starts_with(&directory), "{}", path.display());
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        name.starts_with("probe-") && name.ends_with(".log"),
        "{name}"
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("Probe 1.0 (abc1234)\napplication com.example.probe\nOS: "),
        "{text}"
    );
    assert!(text.contains("Log filter: "), "{text}");
    assert!(
        text.contains(" INFO log: Starting Probe 1.0 (abc1234)"),
        "{text}"
    );
    assert!(
        text.contains(" INFO engine.app: Place loaded place=Obby"),
        "{text}"
    );
    assert!(!text.contains("not kept"), "{text}");
    assert!(
        text.contains(" WARN winit.platform: a log-crate warning"),
        "{text}"
    );
    assert!(text.contains(" INFO script: hello from a script"), "{text}");
    assert!(text.contains("kept once verbose"), "{text}");
    assert!(!text.contains("dropped again"), "{text}");
    assert!(text.contains("(repeated 45 more times in "), "{text}");
    assert!(
        text.contains("Shutting down Probe 1.0 (abc1234): uptime "),
        "{text}"
    );
    assert!(text.contains("45 repeated lines suppressed"), "{text}");

    let recent = asterune_log::recent();
    assert!(recent.iter().any(|line| line.contains("Place loaded")));
    let report = asterune_log::recent_for_report();
    let line = report
        .iter()
        .find(|line| line.contains("Place loaded"))
        .unwrap();
    assert!(
        line.contains(" INFO engine.app [crates/log/tests/session.rs:"),
        "{line}"
    );
}
