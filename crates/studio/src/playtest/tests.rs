use std::fs;
use std::path::Path;
use std::process::Command;

use asterune_game_core::instance::ClassId;

use super::local::{free_local_port, free_status_port};
use super::*;
use crate::mcp::session;
use crate::profiler;
use crate::profiler::{Snapshot, Store};

mod lifecycle;
mod network;

#[test]
fn empty_topology_rejected() {
    let root = asterune_testkit::scratch_path("playtest-empty");
    let _ = fs::remove_dir_all(&root);
    let project = StudioProject::create(&root, "Tower").unwrap();
    let mut supervisor = PlaySupervisor::default();
    let refusal = supervisor
        .start_topology(
            &project,
            &OpenScenes::default(),
            PlayTopology {
                clients: 0,
                server: false,
                connect: None,
            },
        )
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("zero clients and no server"), "{refusal}");
    assert!(!supervisor.is_running());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_ends_with_last_process() {
    let mut supervisor = PlaySupervisor::default();
    supervisor
        .launch(&session::token(), |run, _| {
            for (label, code) in [("Client 1", 0), ("Client 2", 1)] {
                #[cfg(windows)]
                let command = {
                    let mut shell = Command::new("cmd");
                    shell.args(["/C", &format!("exit {code}")]);
                    shell
                };
                #[cfg(not(windows))]
                let command = {
                    let mut shell = Command::new("sh");
                    shell.args(["-c", &format!("exit {code}")]);
                    shell
                };
                run.spawn(command, label, "the fixture starts").unwrap();
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(supervisor.labels(), vec!["Client 1", "Client 2"]);
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while supervisor.is_running() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!supervisor.is_running(), "both fixtures should have left");
    let ended = supervisor.take_ended().expect("the run ended");
    assert!(
        !ended.success(),
        "the failure is the news, not the clean exit"
    );
    assert!(supervisor.take_ended().is_none(), "asked once");
}

#[test]
#[ignore]
fn real_playtest_stops_at_breakpoint() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|test| Some(test.parent()?.parent()?.join("asterune-studio")))
        .filter(|path| path.exists());
    let Some(exe) = exe else {
        eprintln!("build the asterune-studio binary first (cargo build)");
        return;
    };
    let root = asterune_testkit::scratch_path("debugged");
    let _ = fs::remove_dir_all(&root);
    let mut project = StudioProject::create(&root, "Debugged").unwrap();
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .unwrap();
    project
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source(
                "local total = 0\nfor i = 1, 5 do\n\ttotal += i\nend\nprint('total', total)\n"
                    .into(),
            ),
        )
        .unwrap();
    let uid = project
        .document()
        .arena()
        .unique_id(script)
        .expect("scripts have identities");
    let place = root.join("debugged.astx");
    fs::write(&place, project.document().to_astx().unwrap()).unwrap();

    let mut supervisor = PlaySupervisor::default();
    let token = session::token();
    let launch = serde_json::json!({
        "breakpoints": { uid.to_string(): [{ "line": 3, "condition": "i == 4" }] },
        "exceptions": "uncaught",
    });
    let mut command = Command::new(exe);
    command
        .arg("play-internal")
        .arg(&place)
        .arg("Debugged")
        .env(asterune_env::LOG_PIPE.name(), &token)
        .env(asterune_env::DEBUG.name(), launch.to_string())
        .env(asterune_env::EXIT_AFTER.name(), "240");
    supervisor
        .launch(&token, |run, _| {
            run.spawn(command, "Client", "the playtest starts")
        })
        .unwrap();

    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let mut paused = None;
    while paused.is_none() && std::time::Instant::now() < deadline {
        for (label, event) in supervisor.drain_debug() {
            if event["event"] == "paused" {
                paused = Some((label, event));
            }
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let lines: Vec<String> = supervisor
        .drain_output()
        .into_iter()
        .map(|line| line.text)
        .collect();
    let (label, paused) = paused.unwrap_or_else(|| panic!("the playtest never stopped: {lines:?}"));
    assert_eq!(label, "Client");
    assert_eq!(paused["line"], 3, "{paused}");
    assert_eq!(paused["script"], serde_json::json!(uid.to_string()));

    supervisor.send_debugger(
            Some("Client"),
            &serde_json::json!({ "op": "evaluate", "seq": 7, "frame": 0, "expression": "total * 10 + i" }),
        );
    let reply = supervisor
        .wait_reply("Client", 7, Duration::from_secs(5))
        .expect("the paused process answers");
    assert_eq!(
        reply["body"]["value"], "64",
        "total is 6 when i is 4: {reply}"
    );

    supervisor.send_debugger(Some("Client"), &serde_json::json!({ "op": "continue" }));
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut went_on = false;
    while !went_on && std::time::Instant::now() < deadline {
        went_on = supervisor
            .drain_debug()
            .iter()
            .any(|(_, event)| event["event"] == "continued");
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(went_on, "it went on");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut printed = Vec::new();
    while !printed.iter().any(|line: &String| line.contains("total"))
        && std::time::Instant::now() < deadline
    {
        printed.extend(supervisor.drain_output().into_iter().map(|line| line.text));
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        printed
            .iter()
            .any(|line| line.contains("total") && line.contains("15")),
        "{printed:?}"
    );
    let _ = supervisor.stop();
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn real_playtest_streams_profile() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|test| Some(test.parent()?.parent()?.join("asterune-studio")))
        .filter(|path| path.exists());
    let Some(exe) = exe else {
        eprintln!("build the asterune-studio binary first (cargo build)");
        return;
    };
    let root = asterune_testkit::scratch_path("profiled");
    let _ = fs::remove_dir_all(&root);
    let mut project = StudioProject::create(&root, "Profiled").unwrap();
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .unwrap();
    project
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source(
                r#"
                    local function churn(n)
                        local total = 0
                        for i = 1, n do
                            total += math.sin(i) * math.cos(i)
                        end
                        return total
                    end
                    game:GetService("Time").Update:Connect(function()
                        debug.profilebegin("Churn")
                        churn(40000)
                        debug.profileend()
                    end)
                    "#
                .into(),
            ),
        )
        .unwrap();
    let place = root.join("profiled.astx");
    fs::write(&place, project.document().to_astx().unwrap()).unwrap();

    let mut supervisor = PlaySupervisor::default();
    let token = session::token();
    let mut command = Command::new(exe);
    command
        .arg("play-internal")
        .arg(&place)
        .arg("Profiled")
        .env(asterune_env::LOG_PIPE.name(), &token)
        .env(
            asterune_env::PROFILE.name(),
            r#"{"streaming":true,"astra":true,"scopes":true,"intervalUs":100}"#,
        )
        .env(asterune_env::EXIT_AFTER.name(), "20");
    supervisor
        .launch(&token, |run, _| {
            run.spawn(command, "Client", "the playtest starts")
        })
        .unwrap();
    let store = supervisor.profiles();
    let frames = |store: &Arc<Mutex<Store>>| {
        store
            .lock()
            .unwrap()
            .source("Client")
            .map_or(0, crate::profiler::Source::frame_count)
    };
    let roots_request: Snapshot = serde_json::from_value(serde_json::json!({
        "source": "Client",
        "view": { "follow": true, "seconds": 60.0 },
        "detail": { "kind": "calltree" },
    }))
    .unwrap();
    let has_core_samples = || {
        let store = store.lock().unwrap();
        let snapshot = serde_json::to_value(profiler::snapshot(&store, &roots_request)).unwrap();
        snapshot["detail"]["view"]["rows"]
            .as_array()
            .is_some_and(|rows| {
                rows.iter()
                    .any(|row| row["depth"] == 0 && row["kind"] == "core")
            })
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(40);
    while (frames(&store) < 90 || !has_core_samples())
        && std::time::Instant::now() < deadline
        && supervisor.is_running()
    {
        std::thread::sleep(Duration::from_millis(50));
    }
    let lines: Vec<String> = supervisor
        .drain_output()
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(
        frames(&store) >= 90,
        "frames arrived: {} ({lines:?})",
        frames(&store)
    );

    let answer = {
        let store = store.lock().unwrap();
        let request: Snapshot = serde_json::from_value(serde_json::json!({
            "source": "Client",
            "view": { "follow": true, "seconds": 60.0 },
            "detail": { "kind": "calltree", "query": "churn" },
        }))
        .unwrap();
        serde_json::to_value(profiler::snapshot(&store, &request)).unwrap()
    };
    let summary = &answer["summary"];
    assert!(summary["fps"].as_f64().unwrap() > 1.0, "{summary}");
    assert!(
        summary["astraMs"].as_f64().unwrap() > 0.1,
        "Astra was sampled: {summary}"
    );
    let rows = answer["detail"]["view"]["rows"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["name"] == "churn" && row["match"] == true),
        "the busy function is in the call tree: {rows:#?}"
    );
    let scopes = {
        let store = store.lock().unwrap();
        let request: Snapshot = serde_json::from_value(serde_json::json!({
            "source": "Client",
            "view": { "follow": true, "seconds": 60.0 },
            "detail": { "kind": "scopes" },
        }))
        .unwrap();
        serde_json::to_value(profiler::snapshot(&store, &request)).unwrap()
    };
    assert_eq!(
        scopes["detail"]["view"]["rows"][0]["label"], "Churn",
        "{}",
        scopes["detail"]
    );
    let roots = {
        let store = store.lock().unwrap();
        serde_json::to_value(profiler::snapshot(&store, &roots_request)).unwrap()
    };
    let kinds: Vec<&str> = roots["detail"]["view"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["depth"] == 0)
        .map(|row| row["kind"].as_str().unwrap_or_default())
        .collect();
    assert!(
        kinds.iter().filter(|kind| **kind == "core").count() == 1,
        "the engine's own scripts sit under one root: {kinds:?}; roots: {}; output: {lines:?}",
        roots["detail"]
    );

    supervisor
        .send_profile_settings(r#"{"profiler":{"streaming":true,"astra":false,"scopes":true}}"#);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let mut switched = false;
    while std::time::Instant::now() < deadline {
        {
            let store = store.lock().unwrap();
            let source = store.source("Client").unwrap();
            let mut epochs = source.epoch_astra_flags();
            if epochs.len() >= 2 && epochs.next_back() == Some(false) {
                switched = true;
            }
        }
        if switched {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(switched, "the new settings reached the running game");
    supervisor.stop().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn real_server_streams_profile() {
    let server = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/asterune-server");
    if !server.exists() {
        eprintln!("build the dedicated server first (cargo build -p asterune-server)");
        return;
    }
    let root = asterune_testkit::scratch_path("profiled-server");
    let _ = fs::remove_dir_all(&root);
    let mut project = StudioProject::create(&root, "Served").unwrap();
    let script = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .unwrap();
    project
        .document_mut()
        .set_script_property(
            script,
            crate::ScriptProperty::Source(
                r#"
                    local function simulate(n)
                        local total = 0
                        for i = 1, n do
                            total += math.sqrt(i)
                        end
                        return total
                    end
                    game:GetService("Time").Update:Connect(function()
                        simulate(30000)
                    end)
                    "#
                .into(),
            ),
        )
        .unwrap();
    let place = root.join("served.astx");
    fs::write(&place, project.document().to_astx().unwrap()).unwrap();
    let listen = free_local_port().unwrap();
    let status = free_status_port().unwrap();
    let mut supervisor = PlaySupervisor::default();
    let token = session::token();
    let mut command = Command::new(server);
    command
        .arg("--game")
        .arg(&place)
        .arg("--listen")
        .arg(format!("127.0.0.1:{listen}"))
        .arg("--status")
        .arg(format!("127.0.0.1:{status}"))
        .arg("--name")
        .arg("Served")
        .current_dir(&root)
        .env(asterune_env::LOG_PIPE.name(), &token)
        .env(
            asterune_env::PROFILE.name(),
            r#"{"streaming":true,"astra":true,"intervalUs":100}"#,
        );
    supervisor
        .launch(&token, |run, _| {
            run.spawn(command, "Server", "the server starts")
        })
        .unwrap();
    let store = supervisor.profiles();
    let deadline = std::time::Instant::now() + Duration::from_secs(40);
    let frames = || {
        store
            .lock()
            .unwrap()
            .source("Server")
            .map_or(0, crate::profiler::Source::frame_count)
    };
    while frames() < 60 && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let lines: Vec<String> = supervisor
        .drain_output()
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(frames() >= 60, "ticks arrived: {} ({lines:?})", frames());
    let answer = {
        let store = store.lock().unwrap();
        let request: Snapshot = serde_json::from_value(serde_json::json!({
            "source": "Server",
            "view": { "follow": true, "seconds": 60.0 },
            "detail": { "kind": "calltree", "query": "simulate" },
        }))
        .unwrap();
        serde_json::to_value(profiler::snapshot(&store, &request)).unwrap()
    };
    let listed = answer["sources"][0].clone();
    assert_eq!(listed["role"], "Server");
    assert!(listed["tickHz"].as_f64().unwrap() > 1.0, "{listed}");
    assert!(
        answer["detail"]["view"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["name"] == "simulate"),
        "the server's Astra was sampled: {}",
        answer["detail"]
    );
    supervisor.stop().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_rust_package_reports_launch_error() {
    let root = asterune_testkit::scratch_path("playtest-rust-missing");
    let _ = fs::remove_dir_all(&root);
    let project = StudioProject::create(&root, "Rusty").unwrap();
    let mut manifest = crate::project::application::read(&root).unwrap();
    manifest.runtime = asterune_build::Runtime::rust(asterune_build::Preset::Full, "game");
    crate::project::application::write(&root, &manifest).unwrap();
    let mut supervisor = PlaySupervisor::default();
    let refusal = supervisor
        .start_topology(&project, &OpenScenes::default(), PlayTopology::PLAY)
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("runtime.gameplay is \"game\""),
        "{refusal}"
    );
    assert!(refusal.contains("Cargo.toml"), "{refusal}");
    assert!(!supervisor.is_running());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn astra_playtest_skips_native_build() {
    let root = asterune_testkit::scratch_path("playtest-luau-native");
    let _ = fs::remove_dir_all(&root);
    let project = StudioProject::create(&root, "Plain").unwrap();
    assert!(
        super::native::plan(&project, PlayTopology::PLAY)
            .unwrap()
            .is_none()
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn plays_rust_game() {
    let root = asterune_testkit::scratch_path("playtest-rust-game");
    let _ = fs::remove_dir_all(&root);
    StudioProject::create(&root, "Spin").unwrap();
    crate::project::application::make_rust(&root).unwrap();
    let project = StudioProject::open(&root).unwrap();
    let mut supervisor = PlaySupervisor::default();
    supervisor
        .start_topology(&project, &OpenScenes::default(), PlayTopology::PLAY)
        .unwrap();
    assert!(
        supervisor
            .native_diagnostics()
            .iter()
            .all(|d| d.level != asterune_build::native::Level::Error),
        "{:?}",
        supervisor.native_diagnostics()
    );
    std::thread::sleep(Duration::from_secs(6));
    assert!(supervisor.is_running(), "the game is still playing");
    let lines: Vec<String> = supervisor
        .drain_output()
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("Place 'Spin' loaded") || line.contains("loaded in")),
        "{lines:#?}"
    );
    supervisor.stop().unwrap();
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn rust_playtest_rejects_scripts_without_vm() {
    let root = asterune_testkit::scratch_path("playtest-rust-scripts");
    let _ = fs::remove_dir_all(&root);
    let mut project = StudioProject::create(&root, "Rusty").unwrap();
    let mut manifest = crate::project::application::read(&root).unwrap();
    manifest.runtime = asterune_build::Runtime::rust(asterune_build::Preset::Full, "game");
    crate::project::application::write(&root, &manifest).unwrap();
    let server = project
        .document()
        .arena()
        .iter()
        .find(|node| node.class == ClassId::Server)
        .unwrap()
        .id;
    project
        .document_mut()
        .insert_instance(ClassId::Script, Some(server))
        .unwrap();
    let mut supervisor = PlaySupervisor::default();
    let refusal = supervisor
        .start_topology(&project, &OpenScenes::default(), PlayTopology::PLAY)
        .unwrap_err()
        .to_string();
    assert!(
        refusal.contains("Script needs the astra module")
            && refusal.contains("Rust game has no VM"),
        "{refusal}"
    );
    let _ = fs::remove_dir_all(&root);
}
