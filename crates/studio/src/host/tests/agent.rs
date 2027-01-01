use asterune_engine::shell;
use asterune_engine::shell::ShellProbe;

use super::*;

fn line_colour(probe: &mut ShellProbe) -> u8 {
    let mut most = 0;
    for _ in 0..6 {
        probe.step(8);
        let Some([x, y, w, _]) = probe.rect("ActivityLine") else {
            return 0;
        };
        probe.capture();
        let rgba = probe.rgba.take().expect("a frame");
        let row = y.round() as usize;
        let (left, right) = (x.round() as usize, ((x + w).round() as usize).min(1600));
        for column in left..right {
            let at = (row * 1600 + column) * 4;
            let pixel = &rgba[at..at + 3];
            most = most.max(pixel.iter().max().unwrap() - pixel.iter().min().unwrap());
        }
    }
    most
}

fn agent_scenes_pins(host: &StudioHost) {
    let client = Some("claude-code");
    host.answer_agent("get_scene", &json!({ "limit": 1 }), client)
        .expect("the scene");
    assert!(
        host.answer_agent("read_code", &json!({ "path": "game/src/lane.rs" }), client)
            .is_err()
    );
    let pins = json!({ "label": "Place the pins", "operations": [{ "op": "create", "class": "Object", "recipe": "Block" }] });
    host.answer_agent("edit_scene", &pins, client)
        .expect("an edit");
    host.force_agent_activity(Some(json!({
        "enabled": true, "inFlight": 1, "served": 3,
        "agents": [{ "name": "Claude Code", "sinceMillis": 0, "tasks": 0 }]
    })));
}

#[test]
fn agent_work_sweeps_hairline_and_lists_steps() {
    let root = scratch_game("activity");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the agent activity test");
        let _ = std::fs::remove_dir_all(&root);
        return;
    }

    probe.step(10);
    assert!(
        !probe.shown("InboxChipLabel"),
        "an idle button is a plain bell"
    );
    let bare = line_colour(&mut probe);
    assert!(bare < 30, "and there is no hairline: {bare}");

    agent_scenes_pins(&host);
    probe.step(30);
    assert_eq!(
        probe.content("InboxChipLabel").as_deref(),
        Some("Claude Code"),
        "the button names the agent's run as it names any running task"
    );
    let line = line_colour(&mut probe);
    assert!(line > 60, "a glint sweeps the hairline: {line}");

    assert!(probe.press("InboxChip", 20), "the button opens the inbox");
    assert_eq!(
        probe.content("InboxStage").as_deref(),
        Some("Place the pins"),
        "the run's entry says what it is doing now"
    );
    let listed = probe
        .elements
        .iter()
        .filter(|(name, _)| name == "InboxStepText")
        .count();
    assert_eq!(listed, 2, "and lists the steps before it");
    let pins = host
        .agent_steps()
        .last()
        .map(|step| step.subjects.clone())
        .unwrap_or_default();
    let made = host
        .project
        .borrow()
        .document()
        .arena()
        .iter()
        .find(|node| node.name == "Block")
        .map(|node| node.id)
        .expect("the agent's block");
    assert_eq!(
        pins,
        vec![format!("instance:{made}")],
        "the edit's step names what it made"
    );
    let [x, y, w, h] = probe.rect("InboxLive_agent-1").expect("the run's row");
    probe.hover("InboxLive_agent-1", (x + w * 0.5, y + h * 0.5), 6);
    let show = probe
        .elements
        .iter()
        .map(|(name, _)| name.clone())
        .find(|name| name.starts_with("InboxAction_"))
        .expect("the run links what it changed");
    assert!(probe.press(&show, 20));
    assert_eq!(
        probe.content("SubjectName").as_deref(),
        Some("Block"),
        "pressed, what the agent made is in the Inspector"
    );
    assert_eq!(
        probe.content("InboxStage").as_deref(),
        Some("Place the pins"),
        "and the run stays listed"
    );
    assert!(probe.press("InboxChip", 20), "and closes it again");

    host.force_agent_activity(Some(json!({
        "enabled": true, "inFlight": 0, "sinceMillis": 20000, "served": 3,
        "agents": [{ "name": "Claude Code", "sinceMillis": 20000, "tasks": 0 }]
    })));
    probe.step(60);
    assert_eq!(
        probe.content("InboxChipLabel").as_deref(),
        Some("Done"),
        "the button says the run is done, as it does when a task ends"
    );
    probe.step(200);
    assert!(
        !probe.shown("InboxChipLabel"),
        "then folds back into the bell"
    );
    let gone = line_colour(&mut probe);
    assert!(gone < 30, "and the hairline goes: {gone}");

    host.force_playtest_running(true);
    probe.step(40);
    let playing = line_colour(&mut probe);
    assert!(
        playing < 30,
        "a playtest is Run's to show, not the hairline's: {playing}"
    );
    host.force_playtest_running(false);

    host.force_agent_activity(None);
    probe.step(30);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn activity_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the capture");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let root = scratch_heavy_game("activity", 16000);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(StudioProject::open(&root).expect("a game opens"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    if probe.rgba.is_none() {
        eprintln!("no GPU adapter; skipping the activity capture");
        let _ = std::fs::remove_dir_all(&root);
        return;
    }
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };

    probe.step(10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-activity-idle.png", rgba);
    }

    agent_scenes_pins(&host);
    probe.step(90);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-activity-ai.png", rgba);
    }
    probe.step(20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-activity-ai-2.png", rgba);
    }
    assert!(probe.press("InboxChip", 30));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-activity-ai-inbox.png", rgba);
    }
    assert!(probe.press("InboxChip", 20));
    host.force_agent_activity(None);

    probe.step(60);
    assert!(super::scenes::open_scenes(&mut probe));
    assert!(probe.press("Scene_vault", 1));
    probe.step(30);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-activity-load.png", rgba);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let _ = std::fs::remove_dir_all(&root);
}
