use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use asterune_bridge::host::{Host, HostConfig};
use asterune_bridge::launch::Launch;
use asterune_bridge::peer::{Client, ClientConfig, Command, Event, RunLink};
use asterune_bridge::wire::{self, DeviceInfo, Line, Message, Stats, Stream};
use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};

use super::*;
use crate::playtest::{DeviceTarget, PlayLevel, PlaySupervisor};
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

fn scratch_project(tag: &str) -> StudioProject {
    test_support::scratch_project(&format!("studio-{tag}"), "Pocket")
}

fn scratch(tag: &str) -> std::path::PathBuf {
    asterune_testkit::scratch(&format!("studio-devices-{tag}"))
}

fn wait<T>(what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if let Some(value) = ready() {
            return value;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("timed out waiting for {what}");
}

fn paired_phone(host: &Host, dir: &std::path::Path) -> Client {
    let phone = Client::start(ClientConfig {
        files: dir.join("phone"),
        device: DeviceInfo {
            id: "pixel-test".into(),
            name: "Pixel Test".into(),
            platform: "android".into(),
            ..DeviceInfo::default()
        },
        discover: false,
        beacon_port: 0,
    })
    .unwrap();
    let code = host.open_pairing();
    phone.command(Command::Connect {
        address: host.address().to_string(),
        via: None,
        code: Some(code),
    });
    wait("the phone to pair", || {
        host.devices()
            .iter()
            .any(|device| device.connected && device.paired)
            .then_some(())
    });
    phone
}

#[test]
fn device_run_inherits_project_trust() {
    let dir = scratch("trust");
    crate::session::pin_state_for_test(Some(dir.join("state")));
    let mut config = HostConfig::local("studio-trust", "Studio", dir.join("pairings.json"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    let host = Arc::new(Host::start(config).unwrap());
    let phone = paired_phone(&host, &dir);
    let project = StudioProject::create(dir.join("Orbs"), "Orbs").unwrap();
    for trusted in [false, true] {
        if trusted {
            crate::code::trust::trust(project.root()).unwrap();
        }
        let mut playtest = PlaySupervisor::default();
        playtest
            .start_device(
                &project,
                &crate::OpenScenes::default(),
                DeviceTarget {
                    host: Arc::clone(&host),
                    device: "pixel-test".into(),
                    label: "Pixel Test".into(),
                    orientation: "landscape".into(),
                },
            )
            .unwrap();
        let launch = wait("the launch", || {
            match phone.next_event(Duration::from_millis(50)) {
                Some(Event::Launch { launch, .. }) => Some(launch),
                _ => None,
            }
        });
        let launch = Launch::read(std::path::Path::new(&launch)).unwrap();
        assert_eq!(launch.untrusted, !trusted);
    }
    crate::session::pin_state_for_test(None);
}

#[test]
fn device_run_reporting_matches_local_playtest() {
    let dir = scratch("run");
    let mut config = HostConfig::local("studio-test", "Studio", dir.join("pairings.json"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    let host = Arc::new(Host::start(config).unwrap());
    let phone = paired_phone(&host, &dir);

    let mut project = scratch_project("device-run");
    let part = project
        .document_mut()
        .insert_object(asterune_game_core::instance::object::Recipe::Block, None)
        .expect("something to play");
    project.document_mut().rename(part, "Pocket Wall").unwrap();
    let assets = crate::library::root(&project);
    std::fs::create_dir_all(assets.join("nested")).unwrap();
    std::fs::create_dir_all(assets.join(".cache")).unwrap();
    std::fs::write(assets.join("nested/raw.data"), b"device content").unwrap();
    std::fs::write(assets.join(".cache/private"), b"hidden").unwrap();
    std::fs::write(assets.join(".index.json"), b"hidden index").unwrap();

    let mut playtest = PlaySupervisor::default();
    playtest.set_profile_settings(Some(r#"{"streaming":true}"#.into()));
    playtest.set_devtools_launch(Some(r#"{"enabled":true,"debugView":3.0}"#.into()));
    playtest
        .start_device(
            &project,
            &crate::OpenScenes::default(),
            DeviceTarget {
                host: Arc::clone(&host),
                device: "pixel-test".into(),
                label: "Pixel Test".into(),
                orientation: "landscape".into(),
            },
        )
        .expect("the run is offered");
    assert!(playtest.is_running(), "a device run is the playtest");
    assert_eq!(playtest.labels(), vec!["Pixel Test"]);

    let launch = wait("the launch", || {
        match phone.next_event(Duration::from_millis(50)) {
            Some(Event::Launch { launch, .. }) => Some(launch),
            _ => None,
        }
    });
    let launch = Launch::read(std::path::Path::new(&launch)).unwrap();
    let assets = launch
        .assets
        .as_ref()
        .expect("the phone got its asset library");
    assert_eq!(
        std::fs::read(assets.join("nested/raw.data")).unwrap(),
        b"device content"
    );
    assert!(!assets.join(".cache").exists());
    assert!(!assets.join(".index.json").exists());
    let bytes = std::fs::read(&launch.game).unwrap();
    let place = match asterune_game_core::game::load_bundle(&bytes) {
        Ok(bundle) => bundle.start().bytes().unwrap(),
        Err(_) => bytes.into(),
    };
    assert!(
        !asterune_game_core::serialize::is_local_astx(&place),
        "a phone cannot read the project's blobs"
    );
    let played = crate::StudioDocument::from_astx(&place).expect("the phone got a place");
    assert!(played.arena().iter().any(|node| node.name == "Pocket Wall"));
    let token = launch
        .env
        .get(asterune_env::LOG_PIPE.name())
        .expect("the run carries the log pipe's token")
        .clone();
    assert_eq!(
        launch
            .env
            .get(asterune_env::DEV_TOOLS.name())
            .map(String::as_str),
        Some(r#"{"enabled":true,"debugView":3.0}"#),
        "device runs carry their own dev tools launch"
    );
    assert_eq!(
        launch
            .env
            .get(asterune_env::PROFILE.name())
            .map(String::as_str),
        Some(r#"{"streaming":true}"#),
        "and the Profiler's settings, so it profiles from its first frame"
    );

    let (game, mut from_studio) = RunLink::connect(launch.studio.as_ref().unwrap()).unwrap();
    let prefix = asterune_engine::log_pipe_prefix(&token);
    game.send(
        &Message::Lines {
            lines: vec![
                Line {
                    stream: Stream::Err,
                    text: "engine: GPU Adreno 750 (Vulkan)".into(),
                },
                Line {
                    stream: Stream::Out,
                    text: format!(
                        "{prefix}{}",
                        serde_json::json!({ "level": "warning", "message": "low battery" })
                    ),
                },
            ],
        },
        &[],
    )
    .unwrap();
    let mut lines = Vec::new();
    wait("the device's lines", || {
        lines.extend(playtest.drain_output());
        (lines.len() >= 2).then_some(())
    });
    assert!(
        lines.iter().all(|line| line.source == "Pixel Test"),
        "{lines:?}"
    );
    assert_eq!(lines[0].text, "engine: GPU Adreno 750 (Vulkan)");
    assert_eq!(lines[1].text, "low battery");
    assert_eq!(lines[1].level, PlayLevel::Warning);

    playtest.send_profile_settings(r#"{"profiler":{"streaming":false}}"#);
    let control = wire::read_frame(&mut from_studio).unwrap().unwrap();
    match control.message {
        Message::Control { line } => {
            assert!(
                line.starts_with(&prefix),
                "prefixed like a local process's stdin: {line}"
            );
            assert!(line.ends_with(r#"{"profiler":{"streaming":false}}"#));
        }
        other => panic!("expected a control line, got {other:?}"),
    }

    game.send(&Message::Ended { reason: None }, &[]).unwrap();
    wait("the run to end", || (!playtest.is_running()).then_some(()));
    assert!(playtest.take_ended().expect("it ended").success());
    drop(phone);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn device_stop_notifies_phone() {
    let dir = scratch("stop");
    let mut config = HostConfig::local("studio-test", "Studio", dir.join("pairings.json"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    let host = Arc::new(Host::start(config).unwrap());
    let phone = paired_phone(&host, &dir);
    let project = scratch_project("device-stop");
    let mut playtest = PlaySupervisor::default();
    let run = playtest
        .start_device(
            &project,
            &crate::OpenScenes::default(),
            DeviceTarget {
                host: Arc::clone(&host),
                device: "pixel-test".into(),
                label: "Pixel Test".into(),
                orientation: "portrait".into(),
            },
        )
        .unwrap();
    wait("the launch", || {
        match phone.next_event(Duration::from_millis(50)) {
            Some(Event::Launch { orientation, .. }) => {
                assert_eq!(orientation, "portrait");
                Some(())
            }
            _ => None,
        }
    });
    assert!(playtest.stop().unwrap(), "there was a run to stop");
    wait("the phone to be told", || {
        match phone.next_event(Duration::from_millis(50)) {
            Some(Event::Stop { run: stopped }) if stopped == run => Some(()),
            _ => None,
        }
    });
    assert!(!playtest.is_running());
    drop(phone);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn devices_pane_reads_listening_pairing_and_devices() {
    // SAFETY: every test here that reaches `devices.*` wants a free port.
    unsafe { std::env::set_var(asterune_env::BRIDGE_PORT.name(), "0") };
    let host = StudioHost::new(scratch_project("devices-state"));
    let state = host
        .invoke("devices.state", &serde_json::json!({}))
        .unwrap();
    let listening = &state["listening"];
    assert!(
        listening["address"]
            .as_str()
            .unwrap()
            .starts_with("127.0.0.1:"),
        "{state}"
    );
    assert_eq!(listening["network"], false, "only this machine until asked");
    assert_eq!(state["devices"], serde_json::json!([]));
    assert!(state["pairing"].is_null());

    let paired = host.invoke("devices.pair", &serde_json::json!({})).unwrap();
    let code = paired["code"].as_str().unwrap();
    assert_eq!(code.len(), 6);
    assert_eq!(paired["state"]["pairing"]["code"], code);
    assert!(paired["state"]["pairing"]["secondsLeft"].as_u64().unwrap() > 500);
    let cancelled = host
        .invoke("devices.cancelPairing", &serde_json::json!({}))
        .unwrap();
    assert!(cancelled["pairing"].is_null());

    let refused = host
        .invoke("devices.run", &serde_json::json!({ "device": "nobody" }))
        .unwrap_err();
    assert!(refused.message.contains("not paired"), "{refused}");
    assert!(
        host.invoke("devices.forget", &serde_json::json!({}))
            .is_err()
    );
}

fn shell_config() -> ShellConfig {
    ShellConfig {
        title: "Studio test".into(),
        size: (1600, 900),
        packages: crate::studio_assets::PACKAGES,
        entry: STUDIO_MAIN,
    }
}

#[test]
#[ignore]
fn devices_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Devices captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    // SAFETY: tests that reach `devices.*` all want a free port.
    unsafe { std::env::set_var(asterune_env::BRIDGE_PORT.name(), "0") };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("devices-capture"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&shell_config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    let shoot = |probe: &mut ShellProbe, name: &str| {
        std::thread::sleep(Duration::from_millis(600));
        for _ in 0..4 {
            probe.step(2);
            probe.capture();
            std::thread::sleep(Duration::from_millis(30));
        }
        probe.capture();
        if let Some(rgba) = probe.rgba.take() {
            let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
            let path = dir.join(name);
            sheet.save(&path).expect("save the capture");
            eprintln!("wrote {}", path.display());
        }
    };
    show_panel(&host, &mut probe, "Devices");
    probe.step(20);
    if let Some(splitter) = probe.rect("ConsoleSplitter") {
        let at = (
            splitter[0] + splitter[2] / 2.0,
            splitter[1] + splitter[3] / 2.0,
        );
        probe.drag("ConsoleSplitter", at, (at.0, at.1 - 150.0), 10);
    }
    probe.step(10);
    shoot(&mut probe, "devices-00-computer.png");
    assert!(probe.press("DeviceTarget_emulate:phone", 10));
    shoot(&mut probe, "devices-01-phone.png");
    assert!(probe.press("DeviceTarget_emulate:phone-portrait", 10));
    shoot(&mut probe, "devices-01-portrait.png");
    assert!(probe.press("DeviceTarget_emulate:none", 10));

    assert!(probe.press("DevicesPair", 10));
    assert!(probe.holds("PairingCard"), "Settings shows the code");
    shoot(&mut probe, "devices-02-settings-pairing.png");

    let state = host
        .invoke("devices.state", &serde_json::json!({}))
        .unwrap();
    let address = state["listening"]["address"].as_str().unwrap().to_owned();
    let code = state["pairing"]["code"].as_str().unwrap().to_owned();
    let files = scratch("capture-phone");
    let phone = Client::start(ClientConfig {
        files: files.join("phone"),
        device: DeviceInfo {
            id: "pixel-9".into(),
            name: "Pixel 9 Pro".into(),
            manufacturer: "Google".into(),
            model: "Pixel 9 Pro".into(),
            platform: "android".into(),
            os: "Android 17".into(),
            api_level: 37,
            abi: "arm64-v8a".into(),
            app_version: "26.1.0-beta.1".into(),
            screen_width: 2856,
            screen_height: 1280,
            density: 3.5,
            memory_mb: 16384,
            ..DeviceInfo::default()
        },
        discover: false,
        beacon_port: 0,
    })
    .unwrap();
    phone.command(Command::Connect {
        address,
        via: None,
        code: Some(code),
    });
    wait("the phone to connect", || {
        let state = host
            .invoke("devices.state", &serde_json::json!({}))
            .unwrap();
        state["devices"][0]["connected"].as_bool().filter(|on| *on)
    });
    phone.command(Command::Stats {
        stats: Stats {
            battery: Some(76.0),
            charging: Some(false),
            thermal: Some("light".into()),
            ..Default::default()
        },
    });
    probe.step(10);
    assert!(!probe.holds("PairingCard"), "the code is spent");
    shoot(&mut probe, "devices-03-settings-paired.png");

    assert!(
        probe.press("Action_device.pixel-9_1", 10),
        "{:?}",
        probe.logs
    );
    assert!(!probe.holds("SettingsRail"), "Settings closed for the pane");
    probe.step(10);
    shoot(&mut probe, "devices-04-connected.png");

    assert!(probe.press("DeviceRun", 10));
    let launch = wait("the launch", || {
        match phone.next_event(Duration::from_millis(50)) {
            Some(Event::Launch { launch, .. }) => Some(launch),
            _ => None,
        }
    });
    let launch = Launch::read(std::path::Path::new(&launch)).unwrap();
    let (game, _from_studio) = RunLink::connect(launch.studio.as_ref().unwrap()).unwrap();
    for frame in 0..40 {
        let fps =
            58.0 + (frame as f32 * 0.7).sin() * 3.0 - if frame % 17 == 0 { 22.0 } else { 0.0 };
        game.send(
            &Message::Stats {
                stats: Stats {
                    fps: Some(fps),
                    frame_ms: Some(1000.0 / fps),
                    memory_mb: Some(412.0),
                    ..Default::default()
                },
            },
            &[],
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(15));
        probe.step(1);
    }
    game.send(
        &Message::Lines {
            lines: vec![Line {
                stream: Stream::Err,
                text: "engine: GPU Mali-G715 (Vulkan)".into(),
            }],
        },
        &[],
    )
    .unwrap();
    let mut picture = image::RgbaImage::new(640, 288);
    for (x, y, pixel) in picture.enumerate_pixels_mut() {
        let sky = y < 150;
        *pixel = if sky {
            image::Rgba([(60 + y / 3) as u8, (110 + y / 4) as u8, 200, 255])
        } else {
            image::Rgba([60, (140 + (x % 40) / 8) as u8, 70, 255])
        };
    }
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    game.send(
        &Message::ScreenshotTaken {
            id: 1,
            width: 640,
            height: 288,
        },
        png.get_ref(),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    probe.step(10);
    shoot(&mut probe, "devices-05-running.png");
    if let Some(cell) = probe.rect("DeviceTarget_emulate:phone") {
        probe.hover(
            "DeviceTarget_emulate:phone",
            (cell[0] + cell[2] * 0.5, cell[1] + cell[3] * 0.5),
            20,
        );
        shoot(&mut probe, "devices-06-hint.png");
        probe.unhover("DeviceTarget_emulate:phone", 10);
    }
    probe.resize(2560, 1100, 30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        image::RgbaImage::from_raw(2560, 1100, rgba)
            .expect("rgba")
            .save(dir.join("devices-07-wide.png"))
            .expect("save the capture");
    }
    game.send(&Message::Ended { reason: None }, &[]).unwrap();
    drop(phone);
    let _ = std::fs::remove_dir_all(files);
}

#[test]
fn devices_panel_picks_shapes_and_manages_in_settings() {
    // SAFETY: every test here that reaches `devices.*` wants a free port.
    unsafe { std::env::set_var(asterune_env::BRIDGE_PORT.name(), "0") };
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("device-test-pane"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&shell_config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    let emulation = |host: &StudioHost| {
        host.invoke(
            "process.playtest",
            &serde_json::json!({ "action": "state" }),
        )
        .unwrap()["emulation"]
            .clone()
    };
    show_panel(&host, &mut probe, "Devices");
    probe.step(20);
    assert!(
        probe.holds("DeviceTarget_emulate:none"),
        "this computer is a target"
    );
    assert!(probe.press("DeviceTarget_emulate:tablet", 10));
    assert_eq!(
        emulation(&host),
        serde_json::json!("tablet"),
        "picking a shape is what Play plays as"
    );
    assert!(probe.holds("ShapeHero"));
    assert!(probe.press("DeviceTarget_emulate:none", 10));
    assert!(
        emulation(&host).is_null(),
        "and back to the window as it is"
    );

    assert!(probe.press("DevicesManage", 10));
    assert!(
        probe.holds("Switch_devices.network"),
        "Manage opens Settings → Devices: {:?}",
        probe.logs
    );
    assert!(probe.press("DevicesPair", 10));
    let state = host
        .invoke("devices.state", &serde_json::json!({}))
        .unwrap();
    assert!(
        state["pairing"]["code"].is_string(),
        "the page opened a code"
    );
    assert!(probe.holds("PairDigit_6"));
    assert!(probe.press("PairingCancel", 10));
    let state = host
        .invoke("devices.state", &serde_json::json!({}))
        .unwrap();
    assert!(state["pairing"].is_null());
    assert!(probe.press("Switch_devices.network", 10));
    let state = host
        .invoke("devices.state", &serde_json::json!({}))
        .unwrap();
    assert_eq!(
        state["listening"]["network"], true,
        "the network switch reaches the host"
    );
    assert!(probe.press("Switch_devices.network", 10));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn device_selection_reports_run_result() {
    super::tasks::run_feature_spec(include_str!("devices_feature.astra"), "devices_feature");
}
