use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use serde_json::json;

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

fn mount(tag: &str, capture: bool) -> (Rc<StudioHost>, ShellProbe) {
    let project = test_support::scratch_project(&format!("studio-{tag}"), "Arena");
    let host = StudioHost::new(project);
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

fn reported(fields: Value) -> Value {
    let mut state = json!({ "enabled": true, "panel": false, "overlays": [], "debugView": 0 });
    for (key, value) in fields.as_object().expect("an object") {
        state[key] = value.clone();
    }
    state
}

#[test]
fn run_carries_dev_tools_and_start_position() {
    let launch = StudioHost::devtools_launch(&json!({
        "devtools": { "enabled": true, "panel": true },
        "startAt": [1.0, 2.0, 3.0, 0.5],
    }))
    .unwrap()
    .expect("a launch");
    let launch: Value = serde_json::from_str(&launch).unwrap();
    assert_eq!(launch["panel"], true);
    assert_eq!(launch["startAt"], json!([1.0, 2.0, 3.0, 0.5]));
    assert_eq!(StudioHost::devtools_launch(&json!({})).unwrap(), None);
    assert!(StudioHost::devtools_launch(&json!({ "devtools": 3 })).is_err());
    assert!(StudioHost::devtools_launch(&json!({ "startAt": "camera" })).is_err());
    assert!(StudioHost::devtools_launch(&json!({ "startAt": [1, 2] })).is_err());
    assert!(StudioHost::devtools_launch(&json!({ "devtools": {"debugView": 8} })).is_err());
}

#[test]
fn dev_tools_need_running_game_to_change() {
    let host = StudioHost::new(test_support::scratch_project(
        "studio-devtools-idle",
        "Arena",
    ));
    let answer = host
        .invoke("process.devtools", &json!({}))
        .expect("asking is fine");
    assert_eq!(answer["running"], false);
    assert!(
        host.invoke("process.devtools", &json!({ "patch": { "stat": "unit" } }))
            .is_err(),
        "nothing to change"
    );
    host.force_playtest_running(true);
    host.force_devtools("Client", reported(json!({ "overlays": ["unit"] })));
    let answer = host
        .invoke("process.devtools", &json!({ "patch": { "debugView": 3 } }))
        .expect("a running game takes a change");
    assert_eq!(answer["devtools"]["Client"]["overlays"], json!(["unit"]));
    assert!(
        host.invoke("process.devtools", &json!({ "patch": {"debugView": 3.0} }))
            .is_ok()
    );
    assert!(
        host.invoke("process.devtools", &json!({ "patch": {"debugView": 3.5} }))
            .is_err()
    );
    assert!(
        host.invoke("process.devtools", &json!({ "patch": "unit" }))
            .is_err()
    );
}

#[test]
fn run_menu_lists_start_modes_and_options() {
    let (_host, mut probe) = mount("run-menu", false);
    assert!(probe.press("RunMenu", 4), "the Run button has a menu");
    for entry in [
        "play",
        "play-here",
        "play-plain",
        "multiplayer",
        "emulate",
        "options",
    ] {
        assert!(
            probe.exists(&format!("MenuEntry_{entry}")),
            "{entry} is offered"
        );
    }
    assert!(
        !probe.exists("MenuEntry_tools-stats"),
        "no game, no live tools"
    );
    assert!(probe.press("MenuEntry_options", 4));
    for option in ["devTools", "stats", "devPanel"] {
        assert!(
            probe.exists(&format!("MenuEntry_option-{option}")),
            "{option} is a run option"
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn run_menu_controls_active_devtools() {
    let (host, mut probe) = mount("run-menu-live", false);
    host.force_playtest_running(true);
    host.force_devtools("Client", reported(json!({ "overlays": ["unit"] })));
    probe.step(4);
    assert!(probe.press("RunMenu", 4));
    for entry in [
        "stop",
        "restart",
        "tools-stats",
        "tools-view",
        "tools-console",
        "tools-panel",
    ] {
        assert!(
            probe.exists(&format!("MenuEntry_{entry}")),
            "{entry} is offered"
        );
    }
    assert!(probe.press("MenuEntry_tools-stats", 4));
    assert!(
        probe.exists("MenuEntry_stat-unit") && probe.exists("MenuEntry_stat-net"),
        "every stat is offered"
    );
    assert!(probe.press("MenuEntry_stat-gpu", 4), "a stat sends a patch");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    host.force_devtools("Client", json!({ "enabled": false }));
    probe.step(4);
    assert!(probe.press("RunMenu", 4));
    assert!(probe.exists("MenuEntry_tools-enable"));
    assert!(!probe.exists("MenuEntry_tools-stats"));
}

#[test]
#[ignore]
fn run_menu_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Run menu captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe) = mount("run-menu-capture", true);
    let write = |probe: &mut ShellProbe, name: &str| {
        probe.capture();
        let Some(rgba) = probe.rgba.take() else {
            eprintln!("no GPU adapter; skipping {name}");
            return;
        };
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    probe.press("RunMenu", 6);
    probe.press("MenuEntry_options", 6);
    write(&mut probe, "studio-run-menu.png");
    probe.key("Escape", false, false, 4);

    host.force_playtest_running(true);
    host.force_devtools(
        "Client",
        reported(json!({ "overlays": ["unit", "unitgraph"], "debugView": 3 })),
    );
    probe.step(4);
    probe.press("RunMenu", 6);
    probe.press("MenuEntry_tools-view", 6);
    write(&mut probe, "studio-run-menu-live.png");
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE"]
fn astra_live_edit_resumes_session_after_restart() {
    astra_live_edit(false);
}

#[test]
#[ignore = "runs a real playtest and server; needs ASTERUNE_PLAY_EXE and ASTERUNE_SERVER_TEMPLATES"]
fn astra_server_live_edit_resumes_session_after_restart() {
    astra_live_edit(true);
}

fn astra_live_edit(server: bool) {
    use crate::document::ScriptProperty;
    use asterune_game_core::instance::ClassId;
    if asterune_env::PLAY_EXE.os().is_none() {
        eprintln!("set ASTERUNE_PLAY_EXE=<asterune-studio binary>");
        return;
    }
    let _process = asterune_engine::GpuLease::acquire();
    let source = |version: &str| {
        format!(
            "local runs = (world:GetAttribute(\"Runs\") or 0) + 1\n\
             world:SetAttribute(\"Runs\", runs)\n\
             print(\"started {version}, run \" .. runs)\n"
        )
    };
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-{}.json",
        asterune_platform::process_id()
    ))));
    crate::settings::set(crate::settings::PLAYTEST_RESTART_ON_EDIT, &json!(true)).unwrap();
    let mut project = super::editor::scratch(if server {
        "astra-live-edit-server"
    } else {
        "astra-live-edit"
    });
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(id, ScriptProperty::Source(source("v1")))
        .expect("give it a source");
    let host = StudioHost::new(project);
    host.invoke(
        "process.playtest",
        &json!({ "action": "start", "debug": false, "server": server, "clients": 1 }),
    )
    .expect("play");
    let mut said = Vec::<String>::new();
    let wait_for = |host: &Rc<StudioHost>, said: &mut Vec<String>, text: &str| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while std::time::Instant::now() < deadline {
            for event in asterune_engine::HostBridge::poll(host.as_ref()) {
                if let Some(line) = event.get("text").and_then(Value::as_str) {
                    said.push(line.to_owned());
                }
            }
            if said.iter().any(|line| line.contains(text)) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        false
    };
    assert!(
        wait_for(&host, &mut said, "started v1, run 1"),
        "the game started: {said:#?}"
    );
    host.project
        .borrow_mut()
        .document_mut()
        .set_script_property(id, ScriptProperty::Source(source("v2")))
        .expect("edit while it plays");
    assert!(
        wait_for(&host, &mut said, "started v2, run 2"),
        "the edited script ran in the kept world: {said:#?}"
    );
    assert!(
        wait_for(&host, &mut said, "Your script edit is in"),
        "Output says the edit is in: {said:#?}"
    );
    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .expect("stop");
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE"]
fn paused_playtest_supports_inspection_edits_and_stepping() {
    use crate::document::ScriptProperty;
    use asterune_game_core::instance::ClassId;
    if asterune_env::PLAY_EXE.os().is_none() {
        eprintln!("set ASTERUNE_PLAY_EXE=<asterune-studio binary>");
        return;
    }
    let _process = asterune_engine::GpuLease::acquire();
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-live-{}.json",
        asterune_platform::process_id()
    ))));
    let mut project = super::editor::scratch("live-inspect");
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(
            id,
            ScriptProperty::Source(
                "local ball = Object.block()\n\
                 ball.Name = \"Ball\"\n\
                 ball.Position = Vector3.new(40, 200, 40)\n\
                 ball.Parent = world\n\
                 print(\"ball dropped\")\n"
                    .to_owned(),
            ),
        )
        .expect("give it a source");
    let host = StudioHost::new(project);
    host.invoke(
        "process.playtest",
        &json!({ "action": "start", "debug": false, "clients": 1 }),
    )
    .expect("play");
    let drain = |host: &Rc<StudioHost>| {
        for _ in asterune_engine::HostBridge::poll(host.as_ref()) {}
    };
    let state = |host: &Rc<StudioHost>| -> Value {
        drain(host);
        let state = host.invoke("live.state", &json!({})).expect("live.state");
        state["processes"]
            .as_array()
            .and_then(|processes| processes.first().cloned())
            .unwrap_or(Value::Null)
    };
    let wait = |what: &str, mut ready: Box<dyn FnMut() -> bool + '_>| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while std::time::Instant::now() < deadline {
            if ready() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        panic!(
            "timed out waiting for {what}: {:#}",
            host.invoke("live.state", &json!({})).unwrap()
        );
    };
    wait(
        "the game to run some frames",
        Box::new(|| {
            let clock = state(&host);
            clock["frame"].as_u64().is_some_and(|frame| frame > 40)
                && clock["time"].as_f64().is_some_and(|time| time > 0.8)
        }),
    );
    host.invoke("live.command", &json!({ "command": { "op": "pause" } }))
        .expect("pause");
    wait(
        "a paused snapshot",
        Box::new(|| {
            let clock = state(&host);
            clock["paused"] == true && clock["mirror"].as_u64() == clock["frame"].as_u64()
        }),
    );
    let paused_at = state(&host)["frame"].as_u64().unwrap();
    let find = |host: &Rc<StudioHost>, name: &str| -> Option<u64> {
        let top = host.invoke("live.tree", &json!({})).expect("live.tree");
        let world = top["rows"]
            .as_array()?
            .iter()
            .find(|row| row["class"] == "World")?["id"]
            .as_u64()?;
        let open = host
            .invoke("live.tree", &json!({ "open": [world] }))
            .expect("live.tree opened");
        open["rows"]
            .as_array()?
            .iter()
            .find(|row| row["name"] == name)?["id"]
            .as_u64()
    };
    let ball = find(&host, "Ball").expect("the ball in the Live Explorer");
    let height = |host: &Rc<StudioHost>| -> f64 {
        let answer = host
            .invoke("live.properties", &json!({ "id": ball }))
            .expect("live.properties");
        answer["groups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|group| group["properties"].as_array().cloned().unwrap_or_default())
            .find(|row| row["label"] == "Position")
            .and_then(|row| row["value"][1].as_f64())
            .unwrap_or_else(|| panic!("a position row in {answer:#}"))
    };
    let fallen = height(&host);
    assert!(fallen < 199.0, "it fell before the pause: {fallen}");
    host.invoke(
        "live.set",
        &json!({ "id": ball, "name": "Name", "value": "Renamed" }),
    )
    .expect("live edit");
    wait(
        "the edit to come back",
        Box::new(|| find(&host, "Renamed") == Some(ball)),
    );
    let found = host
        .invoke("live.search", &json!({ "query": "renam" }))
        .expect("live.search");
    assert_eq!(found["rows"][0]["id"].as_u64(), Some(ball), "{found:#}");
    let sent = host
        .invoke(
            "live.set",
            &json!({ "id": ball, "name": "attribute:Heat", "value": 5 }),
        )
        .expect("an attribute");
    assert_eq!(sent["sent"], 1);
    let sent = host
        .invoke(
            "live.set",
            &json!({ "id": ball, "name": "Tags", "value": ["Hot"] }),
        )
        .expect("tags");
    assert_eq!(sent["sent"], 1);
    wait(
        "the attribute and tag to come back",
        Box::new(|| {
            drain(&host);
            let mut playtest = host.playtest.borrow_mut();
            let _ = playtest.live_state(None);
            playtest.live_mirror(None).is_some_and(|mirror| {
                let arena = mirror.document.arena();
                arena.attributes(ball).get("Heat")
                    == Some(&asterune_game_core::reflection::Variant::Float(5.0))
                    && arena.tags(ball) == ["Hot"]
            })
        }),
    );
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert_eq!(
        state(&host)["frame"].as_u64(),
        Some(paused_at),
        "held still"
    );
    host.invoke(
        "live.command",
        &json!({ "command": { "op": "step", "frames": 3 } }),
    )
    .expect("step");
    wait(
        "three frames on, and their snapshot",
        Box::new(|| {
            let clock = state(&host);
            clock["frame"].as_u64() == Some(paused_at + 3)
                && clock["mirror"].as_u64() == Some(paused_at + 3)
        }),
    );
    let stepped = height(&host);
    assert!(
        stepped < fallen,
        "the steps moved it: {stepped} vs {fallen}"
    );
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(
        state(&host)["frame"].as_u64(),
        Some(paused_at + 3),
        "held after the steps"
    );
    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .expect("stop");
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE"]
fn viewport_playtest_renders_and_receives_keys() {
    use crate::document::ScriptProperty;
    use asterune_engine::HostBridge as _;
    use asterune_game_core::embed::EmbedInput;
    use asterune_game_core::instance::ClassId;
    if asterune_env::PLAY_EXE.os().is_none() {
        eprintln!("set ASTERUNE_PLAY_EXE=<asterune-studio binary>");
        return;
    }
    let _process = asterune_engine::GpuLease::acquire();
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-embed-{}.json",
        asterune_platform::process_id()
    ))));
    let mut project = super::editor::scratch("embed-view");
    let client = {
        let document = project.document();
        document
            .arena()
            .find_first_child_of_class(document.root(), ClassId::Client, false)
            .expect("a Client service")
    };
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, Some(client))
        .expect("insert a client script");
    project
        .document_mut()
        .set_script_property(
            id,
            ScriptProperty::Source(
                "game:GetService(\"Input\").Began:Connect(function(input)\n\
                     print(\"heard \" .. input.KeyCode.Name)\n\
                 end)\n\
                 print(\"client listening\")\n"
                    .to_owned(),
            ),
        )
        .expect("give it a source");
    let host = StudioHost::new(project);
    host.invoke(
        "viewport.rect",
        &json!({ "x": 0, "y": 0, "width": 640, "height": 360, "scale": 1.0 }),
    )
    .unwrap();
    host.invoke(
        "process.playtest",
        &json!({ "action": "start", "debug": false, "clients": 1 }),
    )
    .expect("play");
    let said = std::cell::RefCell::new(Vec::<String>::new());
    let view = |host: &Rc<StudioHost>| -> Value {
        for event in host.poll() {
            if let Some(line) = event.get("text").and_then(Value::as_str) {
                said.borrow_mut().push(line.to_owned());
            }
        }
        let state = host
            .invoke("process.playtest", &json!({ "action": "state" }))
            .unwrap();
        state["views"]["views"][0].clone()
    };
    let wait = |what: &str, ready: &mut dyn FnMut() -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while std::time::Instant::now() < deadline {
            if ready() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!(
            "timed out waiting for {what}: {:#?} {:#?}",
            view(&host),
            said.borrow()
        );
    };
    wait("the first frame", &mut || view(&host)["ready"] == true);
    let first = view(&host);
    assert_eq!(
        (first["width"].as_u64(), first["height"].as_u64()),
        (Some(640), Some(360))
    );
    assert!(
        first["content"]
            .as_str()
            .unwrap()
            .starts_with("asterune://video/")
    );
    let content = first["content"].as_str().unwrap().to_owned();
    let (_, picture) = asterune_engine::video_frames::current(&content).expect("a live picture");
    assert_eq!((picture.width, picture.height), (640, 360));
    assert!(
        picture
            .pixels
            .chunks(4)
            .any(|pixel| pixel[..3] != [0, 0, 0]),
        "something drawn"
    );
    wait("the client script", &mut || {
        view(&host);
        said.borrow()
            .iter()
            .any(|line| line.contains("client listening"))
    });
    host.play_input(vec![
        EmbedInput::Focus { focused: true },
        EmbedInput::Key {
            code: "KeyR".into(),
            pressed: true,
            repeat: false,
            text: Some("r".into()),
        },
        EmbedInput::Key {
            code: "KeyR".into(),
            pressed: false,
            repeat: false,
            text: None,
        },
    ]);
    wait("the game to hear R", &mut || {
        view(&host);
        said.borrow().iter().any(|line| line.contains("heard R"))
    });
    let key = |code: &str| {
        vec![
            EmbedInput::Key {
                code: code.into(),
                pressed: true,
                repeat: false,
                text: None,
            },
            EmbedInput::Key {
                code: code.into(),
                pressed: false,
                repeat: false,
                text: None,
            },
        ]
    };
    host.invoke("live.command", &json!({ "command": { "op": "pause" } }))
        .expect("pause");
    host.play_input(key("KeyT"));
    wait("the hold", &mut || {
        view(&host);
        let state = host.invoke("live.state", &json!({})).unwrap();
        state["processes"][0]["paused"] == true
    });
    host.play_input(key("KeyT"));
    std::thread::sleep(std::time::Duration::from_millis(400));
    host.invoke("live.command", &json!({ "command": { "op": "resume" } }))
        .expect("resume");
    host.play_input(key("KeyY"));
    wait("the game to hear Y", &mut || {
        view(&host);
        said.borrow().iter().any(|line| line.contains("heard Y"))
    });
    assert!(
        !said.borrow().iter().any(|line| line.contains("heard T")),
        "a held game heard a key: {:#?}",
        said.borrow()
    );
    host.play_input(vec![EmbedInput::Resize {
        width: 400,
        height: 300,
        scale: 1.0,
    }]);
    wait("frames at the new size", &mut || {
        let view = view(&host);
        view["width"] == 400 && view["height"] == 300
    });
    host.play_input(vec![EmbedInput::Resize {
        width: 4800,
        height: 1200,
        scale: 1.0,
    }]);
    wait("frames fitted to the atlas", &mut || {
        let view = view(&host);
        let (width, height) = (
            view["width"].as_f64().unwrap_or_default(),
            view["height"].as_f64().unwrap_or_default(),
        );
        width > 400.0
            && width <= f64::from(asterune_game_core::embed::MAX_SIDE)
            && (width / height - 4.0).abs() < 0.01
    });
    wait("a steady frame rate", &mut || {
        view(&host)["fps"].as_f64().is_some_and(|fps| fps > 10.0)
    });
    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .expect("stop");
}

fn shoot_now(probe: &mut ShellProbe, dir: &std::path::Path, name: &str) {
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
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE and ASTERUNE_CAPTURE"]
fn play_in_viewport_capture() {
    use crate::document::ScriptProperty;
    use asterune_game_core::instance::ClassId;
    let (Some(dir), Some(_)) = (asterune_env::CAPTURE.os(), asterune_env::PLAY_EXE.os()) else {
        eprintln!("set ASTERUNE_PLAY_EXE and ASTERUNE_CAPTURE");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _process = asterune_engine::GpuLease::acquire();
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-capture-{}.json",
        asterune_platform::process_id()
    ))));
    let mut project = test_support::scratch_project("studio-play-capture", "Arena");
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(
            id,
            ScriptProperty::Source(
                "local colors = { Color.fromRGB(255, 99, 132), Color.fromRGB(54, 162, 235), Color.fromRGB(255, 206, 86), Color.fromRGB(75, 192, 192), Color.fromRGB(153, 102, 255) }\n\
                 for i = 1, 40 do\n\
                     Object.ball {\n\
                         Name = \"Ball\" .. i, Parent = world, Size = Vector3.new(2, 2, 2),\n\
                         Color = colors[i % #colors + 1], Material = Enum.Material.GlossyPlastic,\n\
                         Position = Vector3.new((i % 8) * 3 - 12, 8 + i * 1.5, math.floor(i / 8) * 3 + 6),\n\
                     }\n\
                 end\n"
                    .to_owned(),
            ),
        )
        .expect("give it a source");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    probe.step(10);
    shoot_now(&mut probe, &dir, "edit-00-editor-view.png");
    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-player", 8),
        "Player View"
    );
    shoot_now(&mut probe, &dir, "edit-01-player-view.png");
    assert!(
        probe.press("Camera_Camera", 6) && probe.press("MenuEntry_camera-player", 8),
        "the editor's view again"
    );
    let rect = probe.rect("EngineViewport").expect("the viewport");
    host.invoke(
        "viewport.rect",
        &json!({ "x": rect[0], "y": rect[1], "width": rect[2], "height": rect[3], "scale": 1.0 }),
    )
    .unwrap();
    host.invoke(
        "process.playtest",
        &json!({ "action": "start", "debug": false, "clients": 1 }),
    )
    .expect("play");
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
    let clock = |host: &StudioHost| -> Value {
        host.invoke("live.state", &json!({})).unwrap()["processes"][0].clone()
    };
    if probe.step_until(20.0, |probe| probe.rect("EnginePlayView").is_some())
        && probe.rect("PlayStarting").is_some()
    {
        shoot(&mut probe, "play-starting.png");
    }
    assert!(
        probe.step_until(60.0, |probe| probe.rect("EnginePlayView").is_some()
            && clock(&host)["frame"]
                .as_u64()
                .is_some_and(|frame| frame > 90)),
        "the game in the viewport: {:?}",
        probe.logs
    );
    let frame = probe.rect("EnginePlayView").unwrap();
    asterune_engine::HostBridge::play_input(
        host.as_ref(),
        vec![asterune_game_core::embed::EmbedInput::Resize {
            width: frame[2] as u32,
            height: frame[3] as u32,
            scale: 1.0,
        }],
    );
    assert!(probe.step_until(20.0, |_| {
        let views = host
            .invoke("process.playtest", &json!({ "action": "state" }))
            .unwrap();
        views["views"]["views"][0]["width"].as_u64() == Some(frame[2] as u64)
    }));
    probe.step(10);
    shoot(&mut probe, "play-00-live.png");
    assert!(probe.press("Tab_Test", 8), "the Test tab");
    assert!(probe.press("RunMenu", 8), "the Run button's menu");
    shoot(&mut probe, "play-05-run-menu.png");
    probe.key("Escape", false, false, 6);
    assert!(probe.press("PlayPause", 4));
    assert!(probe.step_until(10.0, |probe| {
        clock(&host)["paused"] == true
            && probe
                .text_under("PlayStatus")
                .iter()
                .any(|text| text == "Paused")
    }));
    shoot(&mut probe, "play-01-paused.png");
    {
        let view = probe.rect("EnginePlayView").expect("the play view");
        let content = host
            .invoke("process.playtest", &json!({ "action": "state" }))
            .unwrap()["views"]["views"][0]["content"]
            .as_str()
            .expect("the view's picture")
            .to_owned();
        let newest = || {
            asterune_engine::video_frames::current(&content)
                .expect("a frame")
                .1
        };
        let before = newest();
        assert_eq!(
            (before.width, before.height),
            (view[2] as u32, view[3] as u32),
            "the game draws at the view's size"
        );
        probe.step(2);
        probe.capture();
        let shown = probe.rgba.take().expect("a capture");
        let after = newest();
        let (left, top) = (view[0].round() as usize, view[1].round() as usize);
        let (width, height) = (before.width as usize, before.height as usize);
        let near = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1);
        let (mut same, mut total) = (0usize, 0usize);
        for y in height / 5..height * 4 / 5 {
            for x in width / 10..width * 9 / 10 {
                let theirs = &before.pixels[(y * width + x) * 4..][..3];
                if after.pixels.len() != before.pixels.len()
                    || !near(theirs, &after.pixels[(y * width + x) * 4..][..3])
                {
                    continue;
                }
                let ours = &shown[((top + y) * 1600 + left + x) * 4..][..3];
                total += 1;
                same += usize::from(near(theirs, ours));
            }
        }
        assert!(
            total * 2 > (height * 3 / 5) * (width * 4 / 5),
            "most of a held world is still"
        );
        assert!(
            same * 1000 >= total * 998,
            "the shown game ({view:?}) matches its frame in {same} of {total} still pixels"
        );
    }
    assert!(probe.press("PlaySpeed", 6), "the speed chip");
    assert!(
        probe.rect("MenuEntry_speed-0.5").is_some(),
        "the speed menu"
    );
    shoot(&mut probe, "play-04-speed-menu.png");
    assert!(probe.press("MenuEntry_speed-0.5", 6), "half speed");
    assert!(probe.step_until(10.0, |_| clock(&host)["speed"].as_f64() == Some(0.5)));
    let held_at = clock(&host)["frame"].as_u64().expect("a frame");
    assert!(probe.press("PlayStep", 4), "the step button");
    assert!(probe.step_until(10.0, |_| clock(&host)["frame"].as_u64()
        == Some(held_at + 1)));
    probe.step(6);
    assert_eq!(
        clock(&host)["frame"].as_u64(),
        Some(held_at + 1),
        "held after a step"
    );
    assert_eq!(clock(&host)["paused"], true);
    shoot(&mut probe, "play-02-stepped.png");
    assert!(
        probe.step_until(10.0, |probe| probe.rect("LiveTree").is_some()),
        "the live Explorer"
    );
    assert!(probe.press("PlayInspect", 8));
    assert!(
        probe.step_until(10.0, |probe| probe.rect("LiveTree").is_none()
            && probe.rect("ExplorerModeSwitch").is_some()
            && probe.rect("ExplorerSearchRow").is_some()),
        "the place's Explorer, with the switch"
    );
    shoot(&mut probe, "play-08-place-mode.png");
    assert!(probe.press("ExplorerModeLive", 8), "the switch's Live");
    assert!(probe.step_until(10.0, |probe| probe.rect("LiveTree").is_some()));
    probe.step(20);
    let world = host.invoke("live.tree", &json!({})).unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["class"] == "World")
        .map(|row| row["id"].as_u64().unwrap())
        .expect("the World row");
    assert!(
        probe.press(&format!("LiveTwisty_{world}"), 6),
        "open the World"
    );
    probe.step(6);
    let ball = host
        .invoke("live.tree", &json!({ "open": [world] }))
        .unwrap()["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            row["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("Ball"))
        })
        .map(|row| row["id"].as_u64().unwrap())
        .find(|id| probe.rect(&format!("LiveRow_{id}")).is_some())
        .unwrap_or_else(|| {
            let rows = host
                .invoke("live.tree", &json!({ "open": [world] }))
                .unwrap();
            let names: Vec<String> = rows["rows"]
                .as_array()
                .unwrap()
                .iter()
                .take(12)
                .map(|row| {
                    format!(
                        "{} {}",
                        row["name"],
                        probe.rect(&format!("LiveRow_{}", row["id"])).is_some()
                    )
                })
                .collect();
            panic!("a ball in view in the live Explorer: {names:#?}")
        });
    assert!(probe.press(&format!("LiveRow_{ball}"), 6), "choose a ball");
    probe.step(10);
    shoot(&mut probe, "play-03-live-mode.png");
    for (width, height, name) in [
        (1100, 800, "play-06-medium.png"),
        (820, 700, "play-07-narrow.png"),
    ] {
        probe.resize(width, height, 30);
        let bar = probe.rect("PlayBar").expect("the bar");
        let transport = probe.rect("PlayTransport").expect("the transport");
        let status = probe.rect("PlayStatus").expect("the state");
        let stop = probe.rect("PlayStop").expect("Stop");
        assert!(
            status[0] + status[2] <= transport[0] && transport[0] + transport[2] <= stop[0],
            "a {}px bar: state {status:?}, transport {transport:?}, stop {stop:?}",
            bar[2]
        );
        assert!(
            stop[0] + stop[2] <= bar[0] + bar[2] + 0.5,
            "Stop inside the bar"
        );
        probe.step(4);
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            image::RgbaImage::from_raw(width, height, rgba)
                .unwrap()
                .save(dir.join(name))
                .unwrap();
        }
    }
    assert!(
        probe.logs.is_empty(),
        "the interface logged: {:#?}",
        probe.logs
    );
    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .unwrap();
}

#[test]
#[ignore = "runs a real playtest; needs ASTERUNE_PLAY_EXE"]
fn play_in_viewport_benchmark() {
    use crate::document::ScriptProperty;
    use asterune_game_core::instance::ClassId;
    if asterune_env::PLAY_EXE.os().is_none() {
        eprintln!("set ASTERUNE_PLAY_EXE");
        return;
    }
    let (width, height) = asterune_env::PLAY_BENCH_SIZE
        .string()
        .and_then(|size| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
        })
        .unwrap_or((1600, 900));
    let seconds: f32 = asterune_env::PLAY_BENCH_SECONDS
        .string()
        .and_then(|s| s.parse().ok())
        .unwrap_or(6.0);
    let hz: f64 = asterune_env::PLAY_BENCH_HZ
        .string()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60.0);
    let _process = asterune_engine::GpuLease::acquire();
    crate::settings::pin_for_test(Some(asterune_platform::fs::temp_dir().join(format!(
        "asterune-prefs-bench-{}.json",
        asterune_platform::process_id()
    ))));
    let mut project = test_support::scratch_project("studio-play-bench", "Arena");
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(
            id,
            ScriptProperty::Source(
                "for i = 1, 200 do\n\
                     Object.ball {\n\
                         Parent = world, Size = Vector3.new(2, 2, 2),\n\
                         Color = Color.fromHSV((i % 12) / 12, 0.7, 0.9),\n\
                         Position = Vector3.new((i % 10) * 3 - 15, 8 + i * 0.5, math.floor(i / 10) * 3 - 20),\n\
                     }\n\
                 end\n"
                    .to_owned(),
            ),
        )
        .expect("give it a source");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    probe.step(10);
    host.invoke(
        "viewport.rect",
        &json!({ "x": 0, "y": 0, "width": width, "height": height, "scale": 1.0 }),
    )
    .unwrap();
    host.invoke(
        "process.playtest",
        &json!({ "action": "start", "debug": false, "clients": 1 }),
    )
    .expect("play");
    asterune_engine::HostBridge::play_pace(
        host.as_ref(),
        Some(std::time::Duration::from_secs_f64(1.0 / hz)),
    );
    let view = |host: &StudioHost| -> Value {
        host.invoke("process.playtest", &json!({ "action": "state" }))
            .unwrap()["views"]["views"][0]
            .clone()
    };
    assert!(
        probe.step_until(90.0, |_| view(&host)["ready"] == true),
        "the game's first frame: {:?}",
        probe.logs
    );
    let warm = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < warm {
        probe.step(1);
        let _ = probe.submit_frame();
    }
    let mut steps = Vec::new();
    let mut draws = Vec::new();
    let mut ages = Vec::new();
    let mut made = Vec::new();
    let mut waited = Vec::new();
    let mut shown = 0u64;
    let stats = |host: &StudioHost| host.playtest.borrow().view_stats();
    let mut last = stats(&host)["serial"].as_u64().unwrap_or(0);
    let start = std::time::Instant::now();
    let interval = std::time::Duration::from_secs_f64(1.0 / hz);
    let mut next = start;
    while start.elapsed().as_secs_f32() < seconds {
        next += interval;
        if let Some(wait) = next.checked_duration_since(std::time::Instant::now()) {
            std::thread::sleep(wait);
        } else {
            next = std::time::Instant::now();
        }
        let began = std::time::Instant::now();
        probe.step(1);
        let stepped = std::time::Instant::now();
        let _ = probe.submit_frame();
        let drawn = std::time::Instant::now();
        steps.push((stepped - began).as_secs_f64() * 1000.0);
        draws.push((drawn - stepped).as_secs_f64() * 1000.0);
        let now = stats(&host);
        let serial = now["serial"].as_u64().unwrap_or(0);
        if serial != last {
            last = serial;
            shown += 1;
            if let Some(age) = now["ageMs"].as_f64() {
                ages.push(age);
                made.push(now["madeMs"].as_f64().unwrap_or(0.0));
                waited.push(now["waitedMs"].as_f64().unwrap_or(0.0));
            }
        }
    }
    let elapsed = start.elapsed().as_secs_f64();
    let summary = |name: &str, values: &mut Vec<f64>| {
        if values.is_empty() {
            eprintln!("{name:>24}: -");
            return;
        }
        values.sort_by(f64::total_cmp);
        let at = |q: f64| values[((values.len() - 1) as f64 * q) as usize];
        let mean = values.iter().sum::<f64>() / values.len() as f64;
        eprintln!(
            "{name:>24}: mean {mean:6.2}  p50 {:6.2}  p95 {:6.2}  max {:6.2}",
            at(0.5),
            at(0.95),
            at(1.0)
        );
    };
    eprintln!("play in viewport, {width}x{height}, Studio at {hz} Hz, {elapsed:.1} s");
    eprintln!(
        "{:>24}: {:.1}",
        "game frames shown / s",
        shown as f64 / elapsed
    );
    eprintln!(
        "{:>24}: {:.1}",
        "studio frames / s",
        steps.len() as f64 / elapsed
    );
    summary("studio step ms", &mut steps);
    summary("studio draw ms", &mut draws);
    summary("frame age on take ms", &mut ages);
    summary("  of which made ms", &mut made);
    summary("  of which waiting ms", &mut waited);
    let passes = probe.gpu_passes();
    if !passes.is_empty() {
        let total: f32 = passes.iter().map(|(_, ms)| ms).sum();
        let costliest: Vec<String> = passes
            .iter()
            .take(6)
            .map(|(name, ms)| format!("{name} {ms:.2}"))
            .collect();
        eprintln!(
            "{:>24}: {total:.2} ({})",
            "studio gpu ms",
            costliest.join(", ")
        );
    }
    host.invoke("process.playtest", &json!({ "action": "stop" }))
        .expect("stop");
}

#[test]
fn live_mode_follows_inspected_running_game() {
    super::tasks::run_feature_spec(include_str!("live_feature.astra"), "live_feature");
}

#[test]
fn movement_debugger_displays_watched_motion() {
    super::tasks::run_feature_spec(
        include_str!("live_movement_feature.astra"),
        "live_movement_feature",
    );
}

#[test]
fn camera_debugger_solos_scrubs_and_shows_brain() {
    super::tasks::run_feature_spec(
        include_str!("live_camera_feature.astra"),
        "live_camera_feature",
    );
}

#[test]
fn live_row_order_survives_selection_change() {
    super::tasks::run_feature_spec(
        include_str!("live_properties_feature.astra"),
        "live_properties_feature",
    );
}

#[test]
fn playtest_commands_read_targets_before_running() {
    super::tasks::run_feature_spec(include_str!("playtest_feature.astra"), "playtest_feature");
}
