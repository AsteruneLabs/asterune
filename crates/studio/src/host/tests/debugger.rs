use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::ClassId;

use super::editor::{click, point, scratch};
use super::*;
use crate::document::ScriptProperty;
use crate::studio_assets::STUDIO_MAIN;

fn config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

fn project_with_script(tag: &str, source: &str) -> (StudioProject, u64) {
    let mut project = scratch(tag);
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(id, ScriptProperty::Source(source.to_owned()))
        .expect("give it a source");
    project.document_mut().rename(id, "Shop").expect("name it");
    (project, id)
}

#[test]
fn project_breakpoints_track_line_edits() {
    let (project, id) = project_with_script(
        "debug-keep",
        "local a = 1\nlocal b = 2\nlocal c = 3\nprint(a, b, c)\n",
    );
    let root = project.root().to_owned();
    let host = StudioHost::new(project);

    let on = host
        .invoke("debugger.toggle", &json!({ "id": id, "line": 2 }))
        .expect("toggle");
    assert_eq!(on, json!(true));
    host.invoke(
        "debugger.set",
        &json!({ "id": id, "line": 3, "condition": "c > 2", "hitCount": 2, "log": "" }),
    )
    .expect("set");
    let state = host.invoke("debugger.state", &Value::Null).expect("state");
    let rows = state["breakpoints"].as_array().expect("rows");
    assert_eq!(rows.len(), 2, "{state}");
    assert_eq!(rows[0]["id"], json!(id));
    assert_eq!(rows[0]["script"], json!("Shop"));
    assert_eq!(rows[1]["condition"], json!("c > 2"));
    assert_eq!(rows[1]["hitCount"], json!(2));
    assert!(rows[1]["log"].is_null(), "an empty message is no log point");

    host.invoke(
        "debugger.shift",
        &json!({ "id": id, "from": 1, "delta": 2 }),
    )
    .expect("shift");
    let lines: Vec<i64> = host.invoke("debugger.state", &Value::Null).unwrap()["breakpoints"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["line"].as_i64())
        .collect();
    assert_eq!(lines, vec![4, 5]);
    host.invoke(
        "debugger.shift",
        &json!({ "id": id, "from": 4, "delta": -1 }),
    )
    .expect("shift");
    let lines: Vec<i64> = host.invoke("debugger.state", &Value::Null).unwrap()["breakpoints"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["line"].as_i64())
        .collect();
    assert_eq!(lines, vec![4]);

    host.invoke("debugger.exceptions", &json!({ "mode": "all" }))
        .expect("exceptions");
    host.invoke(
        "debugger.watches",
        &json!({ "watches": ["shop.name", " "] }),
    )
    .expect("watches");
    let saved: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join(".asterune").join("debugger.json"))
            .expect("written down"),
    )
    .expect("json");
    assert_eq!(saved["exceptions"], json!("all"));
    assert_eq!(saved["watches"], json!(["shop.name"]));
    assert_eq!(
        saved["breakpoints"].as_object().map(|map| map.len()),
        Some(1)
    );

    let reopened = StudioHost::new(StudioProject::open(&root).expect("reopen"));
    let state = reopened
        .invoke("debugger.state", &Value::Null)
        .expect("state");
    assert_eq!(
        state["breakpoints"].as_array().map(Vec::len),
        Some(1),
        "{state}"
    );
    assert_eq!(state["exceptions"], json!("all"));
}

#[test]
fn debugger_panel_follows_run() {
    let (project, _) = project_with_script("debug-run-state", "print(1)\n");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 12, false).expect("mount the Studio");
    let says_running = |probe: &ShellProbe| {
        probe
            .text_under("DebuggerPanel")
            .iter()
            .any(|text| text.contains("Running"))
    };
    show_panel(&host, &mut probe, "Debugger");
    assert!(!says_running(&probe), "nothing plays");
    host.force_playtest_running(true);
    assert!(
        probe.step_until(5.0, says_running),
        "a run started: {:?}",
        probe.text_under("DebuggerPanel")
    );
    host.force_playtest_running(false);
    assert!(
        probe.step_until(5.0, |probe| !says_running(probe)),
        "the run ended without a pause: {:?}",
        probe.text_under("DebuggerPanel")
    );
}

#[test]
fn pause_identifies_studio_scripts() {
    let (mut project, id) = project_with_script("debug-pause", "print(1)\n");
    let uid = project.identity_of(id).expect("an identity");
    let host = StudioHost::new(project);
    host.force_playtest_running(true);
    host.playtest.borrow().pretend_debug_event(
        "Server",
        json!({
            "event": "paused",
            "reason": "breakpoint",
            "script": uid.to_string(),
            "line": 1,
            "frames": [
                { "index": 0, "name": "main chunk", "kind": "lua", "line": 1, "chunk": "Script.Shop", "script": uid.to_string() },
                { "index": 1, "name": "[C]", "kind": "c", "line": -1, "chunk": "[C]", "script": null },
            ],
        }),
    );
    let poll = host.invoke("debugger.poll", &Value::Null).expect("poll");
    assert_eq!(poll["events"][0]["event"], json!("paused"));
    let event = &poll["events"][0]["paused"];
    assert_eq!(event["process"], json!("Server"));
    assert_eq!(event["id"], json!(id), "the uid is Studio's script again");
    assert_eq!(event["frames"][0]["id"], json!(id));
    assert_eq!(event["frames"][0]["scriptName"], json!("Shop"));
    assert_eq!(event["frames"][1]["id"], Value::Null);
    let state = host.invoke("debugger.state", &Value::Null).expect("state");
    assert_eq!(state["paused"][0]["process"], json!("Server"));

    host.playtest
        .borrow()
        .pretend_debug_event("Server", json!({ "event": "continued" }));
    host.invoke("debugger.poll", &Value::Null).expect("poll");
    let state = host.invoke("debugger.state", &Value::Null).expect("state");
    assert_eq!(state["paused"], json!([]));
}

const SHOP: &str = "--!strict
-- A shop that restocks every round.
type Shop = { name: string, stock: { [string]: number } }

local shop: Shop = { name = \"Armory\", stock = { sword = 3, shield = 1 } }

local function restock(item: string, amount: number): number
\tlocal before = shop.stock[item] or 0
\tlocal after = before + amount
\tshop.stock[item] = after
\treturn after
end

for round = 1, 3 do
\tlocal total = restock(\"sword\", round)
\tprint(`round {round}: {total} swords`)
end
";

fn shoot(probe: &mut ShellProbe, dir: &std::path::Path, name: &str) {
    for _ in 0..3 {
        probe.step(2);
        probe.capture();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    }
}

fn until(
    probe: &mut ShellProbe,
    seconds: f32,
    mut holds: impl FnMut(&mut ShellProbe) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs_f32(seconds);
    while std::time::Instant::now() < deadline {
        probe.step(1);
        if holds(probe) {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }
    false
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE and ASTERUNE_CAPTURE"]
fn debugger_capture() {
    let (Some(dir), Some(_exe)) = (asterune_env::CAPTURE.os(), asterune_env::PLAY_EXE.os()) else {
        eprintln!("set ASTERUNE_PLAY_EXE=<asterune-studio binary> and ASTERUNE_CAPTURE=<dir>");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (project, id) = project_with_script("debug-capture", SHOP);
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true).expect("mount");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    host.invoke("document.select", &json!({ "ids": [id] }))
        .expect("select the script");
    probe.step(6);
    probe.key("Enter", false, false, 20);

    click(&mut probe, 9, 3);
    probe.press_key("F9", false, false, false, None, 4);
    host.invoke(
        "debugger.set",
        &json!({ "id": id, "line": 16, "log": "round {round} has {total}" }),
    )
    .expect("a log point");
    probe.step(4);
    shoot(&mut probe, &dir, "debug-00-breakpoints.png");

    probe.press_key("F5", false, false, false, None, 2);
    let stopped = until(&mut probe, 60.0, |probe| {
        probe
            .text_under("DebugStatus")
            .iter()
            .any(|text| text.contains("Paused"))
    });
    assert!(
        stopped,
        "the playtest stopped at the breakpoint: {:?}",
        probe.logs
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    probe.step(10);
    shoot(&mut probe, &dir, "debug-01-paused.png");

    let (x, y) = point(&probe, 9, 21);
    probe.mouse_move((x, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.mouse_move((x + 1.0, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.step(6);
    shoot(&mut probe, &dir, "debug-02-hover.png");
    probe.mouse_move((x, y + 300.0), 2);

    let _ = probe.press("Scope_Upvalues", 6);
    probe.step(6);
    shoot(&mut probe, &dir, "debug-03-variables.png");

    probe.press_key("F10", false, false, false, None, 2);
    until(&mut probe, 10.0, |probe| {
        probe
            .text_under("DebugStatus")
            .iter()
            .any(|text| text.contains("Paused"))
    });
    probe.press_key("F10", false, false, false, None, 2);
    until(&mut probe, 10.0, |probe| {
        probe
            .text_under("DebugStatus")
            .iter()
            .any(|text| text.contains("Paused"))
    });
    probe.step(6);
    let _ = probe.press("Tab_watch", 4);
    host.invoke(
        "debugger.watches",
        &json!({ "watches": ["shop.stock.sword", "after - before", "#shop.name"] }),
    )
    .expect("watches");
    probe.step(4);
    shoot(&mut probe, &dir, "debug-04-stepped.png");

    let _ = probe.press("Frame_1", 6);
    probe.step(6);
    shoot(&mut probe, &dir, "debug-05-frame.png");

    probe.press_key("F5", false, false, false, None, 2);
    std::thread::sleep(std::time::Duration::from_millis(500));
    until(&mut probe, 10.0, |probe| {
        probe
            .text_under("DebugStatus")
            .iter()
            .any(|text| text.contains("Paused"))
    });
    probe.step(10);
    shoot(&mut probe, &dir, "debug-06-again.png");

    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .expect("stop");
    probe.step(10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn debugger_follows_pauses_and_steps_only_while_paused() {
    super::tasks::run_feature_spec(include_str!("debugger_feature.astra"), "debugger_feature");
}
