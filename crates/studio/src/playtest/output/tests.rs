use super::*;
use std::sync::TryLockError;

fn prefix() -> String {
    asterune_engine::log_pipe_prefix("0f1e2d3c")
}

#[test]
fn structured_log_record_parsed() {
    let record = format!(
        "{}{}",
        prefix(),
        serde_json::json!({ "level": "warning", "message": "two\nlines" })
    );
    assert_eq!(
        PlayLine::read(record, false, &prefix()),
        PlayLine {
            text: "two\nlines".into(),
            level: PlayLevel::Warning,
            source: String::new(),
        }
    );
}

#[test]
fn engine_log_records_keep_level_and_area() {
    let read = |level: &str| {
        let record = format!(
            "{}{}",
            prefix(),
            serde_json::json!({ "log": {
                "level": level,
                "area": "engine.render",
                "message": "Texture 'a.png' failed to load: not found",
            }})
        );
        PlayLine::read(record, false, &prefix())
    };
    let warning = read("warn");
    assert_eq!(warning.level, PlayLevel::EngineWarning);
    assert_eq!(
        warning.text,
        "engine.render: Texture 'a.png' failed to load: not found"
    );
    assert_eq!(read("error").level, PlayLevel::EngineError);
    assert_eq!(read("info").level, PlayLevel::Engine);
    assert_eq!(read("debug").level, PlayLevel::Engine);
    assert!(PlayLevel::EngineWarning.shown_with("warnings"));
    assert!(!PlayLevel::Engine.shown_with("warnings"));
    assert!(PlayLevel::Engine.shown_with("all"));
    assert!(!PlayLevel::EngineError.shown_with("off"));
    assert!(PlayLevel::Output.shown_with("off"));
}

#[test]
fn forged_log_severity_rejected() {
    let forged = format!(
        "{}{}",
        asterune_engine::LOG_PIPE_MARKER,
        serde_json::json!({ "level": "error", "message": "not really" })
    );
    assert_eq!(
        PlayLine::read(forged, false, &prefix()).level,
        PlayLevel::Engine
    );
    let guessed = format!(
        "{}{}",
        asterune_engine::log_pipe_prefix("deadbeef"),
        serde_json::json!({ "level": "error", "message": "not really" })
    );
    assert_eq!(
        PlayLine::read(guessed, true, &prefix()).level,
        PlayLevel::Engine
    );
}

#[test]
fn stale_reader_rejected() {
    let line = |text: &str| PlayLine {
        text: text.into(),
        level: PlayLevel::Engine,
        source: String::new(),
    };
    let mut output = PlayOutput::default();
    output.begin_run();
    let first = output.run;
    assert!(output.push(first, line("first run")));
    output.run += 1;
    output.lines.clear();
    assert!(
        !output.push(first, line("late line from the old run")),
        "the old run's reader was allowed to carry on"
    );
    assert!(output.push(first + 1, line("current line")));
    assert_eq!(
        output
            .lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>(),
        ["current line"]
    );
}

#[test]
fn new_run_discards_old_devtools_and_source_requests() {
    let mut output = PlayOutput::default();
    output
        .devtools
        .insert("Client".into(), serde_json::json!({"enabled": true}));
    output
        .requests
        .push(serde_json::json!({"openScript": {"chunk": "old", "line": 1}}));
    output.begin_run();
    assert_eq!(output.run, 1);
    assert!(output.devtools.is_empty());
    assert!(output.requests.is_empty());
}

#[test]
fn engine_output_log_level() {
    let read = |line: &str, stderr| PlayLine::read(line.to_owned(), stderr, &prefix()).level;
    assert_eq!(read("wgpu: using adapter Vulkan", true), PlayLevel::Engine);
    assert_eq!(
        read("thread 'main' panicked at src/main.rs:1:1", true),
        PlayLevel::Error
    );
    assert_eq!(
        read("script: task.spawn thread failed: boom", true),
        PlayLevel::Error
    );
    assert_eq!(
        read("Error: the place would not load", true),
        PlayLevel::Error
    );
    assert_eq!(
        read("error in a sentence on stdout", false),
        PlayLevel::Output,
        "what a program prints itself (a Rust game's println!) is its output"
    );
}

#[test]
fn game_requests_use_dedicated_studio_records() {
    let prefix = asterune_engine::log_pipe_prefix("token");
    let open = format!(
        "{prefix}{}",
        serde_json::json!({ "studio": { "openScript": { "chunk": "World.Door", "line": 12 } } })
    );
    assert_eq!(
        studio_record(&open, &prefix),
        Some(serde_json::json!({ "openScript": { "chunk": "World.Door", "line": 12 } }))
    );
    assert_eq!(
        studio_record("{\"studio\":{}}", &prefix),
        None,
        "no prefix, no record"
    );
    let state = format!(
        "{prefix}{}",
        serde_json::json!({ "devtools": { "enabled": true } })
    );
    assert_eq!(studio_record(&state, &prefix), None);
    assert_eq!(
        devtools_record(&state, &prefix),
        Some(serde_json::json!({ "enabled": true }))
    );
}

#[test]
fn stopping_run_closes_every_output_channel() {
    let telemetry = Telemetry::default();
    let run = telemetry.begin("old").unwrap();
    let router = run.router("Client");
    let prefix = &run.prefix;
    assert!(router.route(format!("{prefix}{{\"profile\":{{\"epoch\":1}}}}"), false));
    run.finish();
    for line in [
        "late plain output".to_owned(),
        format!("{prefix}{{\"level\":\"warning\",\"message\":\"late warning\"}}"),
        format!("{prefix}{{\"profile\":{{\"epoch\":1}}}}"),
        format!("{prefix}{{\"debug\":{{\"event\":\"paused\"}}}}"),
        format!("{prefix}{{\"schedule\":{{}}}}"),
        format!("{prefix}{{\"devtools\":{{\"enabled\":true}}}}"),
        format!("{prefix}{{\"studio\":{{\"openScript\":{{}}}}}}"),
    ] {
        assert!(
            !router.route(line.clone(), false),
            "accepted after stop: {line}"
        );
    }
    assert!(telemetry.drain_output().is_empty());
    assert!(telemetry.drain_debug().is_empty());
    assert!(telemetry.drain_requests().is_empty());
    assert!(telemetry.devtools().is_empty());
    assert!(
        !telemetry
            .profiles()
            .lock()
            .unwrap()
            .source("Client")
            .unwrap()
            .live
    );
    let current = telemetry.begin("new").unwrap();
    drop(run);
    assert!(!router.route("old".into(), false));
    assert!(current.router("Client").route("current".into(), false));
}

#[test]
fn profile_ingestion_finishes_before_next_session_begins() {
    let telemetry = Telemetry::default();
    let run = telemetry.begin("old").unwrap();
    let router = run.router("Client");
    let profiles = telemetry.profiles();
    let held = profiles.lock().unwrap();
    let line = format!("{}{{\"profile\":{{\"epoch\":1}}}}", run.prefix);
    let writer = std::thread::spawn(move || router.route(line, false));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if matches!(telemetry.output.try_lock(), Err(TryLockError::WouldBlock)) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "profile ingestion released the session gate before writing"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let (begun, receipt) = mpsc::channel();
    let next = telemetry.clone();
    let starter = std::thread::spawn(move || begun.send(next.begin("new").unwrap()).unwrap());
    assert!(matches!(receipt.try_recv(), Err(mpsc::TryRecvError::Empty)));
    drop(held);
    assert!(writer.join().unwrap());
    let current = receipt.recv_timeout(Duration::from_secs(5)).unwrap();
    starter.join().unwrap();
    assert!(!profiles.lock().unwrap().source("Client").unwrap().live);
    drop(run);
    assert!(current.router("Client").route("current".into(), false));
}
