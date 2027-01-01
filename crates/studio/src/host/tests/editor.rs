use asterune_engine::shell;
use asterune_engine::shell::{ShellConfig, ShellProbe};
use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;
use crate::studio_assets::STUDIO_MAIN;
use crate::test_support;

pub(super) const SAMPLE: &str = "--!strict\n\
-- A room, as the mode reads it.\n\
local Players = game:GetService(\"Players\")\n\
\n\
local Room = {}\n\
Room.__index = Room\n\
\n\
export type Room = typeof(setmetatable({} :: { name: string, cost: number }, Room))\n\
\n\
--- Makes a room with a name and what it costs to open.\n\
function Room.new(name: string, cost: number): Room\n\
\tlocal self = setmetatable({ name = name, cost = cost }, Room)\n\
\treturn self\n\
end\n\
\n\
function Room:open(player: Player)\n\
\tif self.cost > 10 then\n\
\t\twarn(`{player.Name} cannot open {self.name}`)\n\
\t\treturn false\n\
\tend\n\
\tfor _, part in world:GetChildren() do\n\
\t\tif part:IsA(\"Object\") then\n\
\t\t\tpart.Transparency = 0.5\n\
\t\tend\n\
\tend\n\
\treturn true\n\
end\n\
\n\
return Room\n";

pub(super) fn scratch(tag: &str) -> StudioProject {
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

pub(super) fn open_script(
    tag: &str,
    source: &str,
    capture: bool,
) -> (Rc<StudioHost>, ShellProbe, u64) {
    let mut project = scratch(tag);
    let id = project
        .document_mut()
        .insert_instance(ClassId::ModuleScript, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(id, ScriptProperty::Source(source.to_owned()))
        .expect("give it a source");
    project.document_mut().rename(id, "Room").expect("name it");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    host.invoke("document.select", &json!({ "ids": [id] }))
        .expect("select the script");
    probe.step(6);
    probe.key("Enter", false, false, 20);
    (host, probe, id)
}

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

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn editor_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the editor captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _id) = open_script("editor-capture", SAMPLE, true);
    shoot(&mut probe, &dir, "editor-00-open.png");

    click(&mut probe, 17, 18);
    shoot(&mut probe, &dir, "editor-01-caret.png");
    probe.press_key("End", false, false, false, None, 2);
    probe.press_key("Enter", false, false, false, None, 2);
    probe.type_text("local plate = world.", 4);
    settle(&mut probe);
    shoot(&mut probe, &dir, "editor-02-completion.png");
    if let Some(row) = probe.rect("CompletionItem_3") {
        probe.mouse_move((row[0] + 80.0, row[1] + row[3] / 2.0), 2);
        shoot(&mut probe, &dir, "editor-02b-row-hover.png");
    }
    probe.press_key("Escape", false, false, false, None, 2);
    probe.type_text("Gravity", 2);
    probe.press_key("Enter", false, false, false, None, 2);
    probe.type_text("warn(plate, ", 4);
    shoot(&mut probe, &dir, "editor-03-signature.png");
    probe.press_key("Escape", false, false, false, None, 2);

    let (x, y) = point(&probe, 12, 18);
    probe.mouse_move((x, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.mouse_move((x + 1.0, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.step(4);
    shoot(&mut probe, &dir, "editor-04-hover.png");

    click(&mut probe, 12, 9);
    probe.press_key("KeyD", true, false, false, None, 2);
    probe.press_key("KeyD", true, false, false, None, 2);
    probe.press_key("KeyD", true, false, false, None, 2);
    shoot(&mut probe, &dir, "editor-05-carets.png");
    probe.press_key("Escape", false, false, false, None, 2);

    probe.press_key("KeyF", true, false, false, None, 6);
    shoot(&mut probe, &dir, "editor-06-find.png");
    probe.press_key("Escape", false, false, false, None, 4);
    click(&mut probe, 16, 24);
    probe.press_key("F2", false, false, false, None, 6);
    shoot(&mut probe, &dir, "editor-07-rename.png");
    probe.press_key("Escape", false, false, false, None, 4);
    click(&mut probe, 5, 8);
    probe.press_key("F12", false, true, false, None, 6);
    shoot(&mut probe, &dir, "editor-08-references.png");
    probe.press_key("Escape", false, false, false, None, 4);

    probe.press_key("End", true, false, false, None, 2);
    probe.type_text("\nlocal broken: number = \"text\" + missingThing", 2);
    settle(&mut probe);
    shoot(&mut probe, &dir, "editor-09-problems.png");

    probe.resize(1000, 560, 20);
    click(&mut probe, 5, 12);
    probe.press_key("End", false, false, false, None, 2);
    probe.press_key("Enter", false, false, false, None, 2);
    probe.type_text("Room.n", 4);
    settle(&mut probe);
    for _ in 0..3 {
        probe.step(2);
        probe.capture();
    }
    if let Some(rgba) = probe.rgba.take() {
        let sheet = image::RgbaImage::from_raw(1000, 560, rgba).expect("rgba");
        sheet
            .save(dir.join("editor-10-small.png"))
            .expect("save the capture");
    }
}

fn settle(probe: &mut ShellProbe) {
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        probe.step(2);
    }
}

pub(super) fn point(probe: &ShellProbe, line: usize, column: usize) -> (f32, f32) {
    let surface = probe.rect("CodeSurface").expect("the code surface");
    let cell = 7.8;
    (
        surface[0] + 10.0 + (column as f32 - 1.0) * cell + cell * 0.3,
        surface[1] + (line as f32 - 1.0) * 20.0 + 10.0,
    )
}

pub(super) fn click(probe: &mut ShellProbe, line: usize, column: usize) {
    let at = point(probe, line, column);
    probe.mouse_down(at, 1);
    probe.mouse_up(2);
    std::thread::sleep(std::time::Duration::from_millis(450));
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn scripting_extras_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let mut project = scratch("extras-capture");
    for (name, source) in [
        (
            "Inventory",
            "--!strict\nlocal Inventory = {}\nfunction Inventory.add(item: string, count: number)\n\treturn item .. count\nend\nlocal total: number = \"none\"\nreturn Inventory\n",
        ),
        (
            "Doors",
            "local doors = world:GetChildren()\nfor _, door in doors do\n\tdoor.Transparncy = 1\nend\nprint(undefinedThing)\n",
        ),
    ] {
        let id = project
            .document_mut()
            .insert_instance(ClassId::ModuleScript, None)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(id, ScriptProperty::Source(source.to_owned()))
            .expect("give it a source");
        project.document_mut().rename(id, name).expect("name it");
    }
    let id = project
        .document_mut()
        .insert_instance(ClassId::ModuleScript, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(id, ScriptProperty::Source(SAMPLE.to_owned()))
        .expect("give it a source");
    project.document_mut().rename(id, "Room").expect("name it");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    host.invoke("document.select", &json!({ "ids": [id] }))
        .expect("select the script");
    probe.step(6);
    probe.key("Enter", false, false, 20);
    settle(&mut probe);

    assert!(
        probe.press("ProblemsChip", 20),
        "the title bar opens Problems"
    );
    settle(&mut probe);
    shoot(&mut probe, &dir, "extras-00-problems.png");

    click(&mut probe, 12, 5);
    probe.press_key("KeyO", true, true, false, None, 6);
    probe.type_text("open", 6);
    shoot(&mut probe, &dir, "extras-01-symbols.png");
    probe.press_key("Escape", false, false, false, None, 6);

    host.invoke(
        "settings.set",
        &json!({ "scope": "studio", "name": "script.whitespace", "value": true }),
    )
    .ok();
    assert!(
        probe.press("SettingsButton", 20),
        "the settings window opens"
    );
    let _ = probe.press("Rail_scripting", 20);
    let _ = probe.press("Switch_script.whitespace", 20);
    shoot(&mut probe, &dir, "extras-02-settings.png");
    probe.press_key("Escape", false, false, false, None, 10);
    shoot(&mut probe, &dir, "extras-03-whitespace.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
#[ignore = "writes captures; run with ASTERUNE_CAPTURE=<dir>"]
fn problems_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let _process = asterune_engine::GpuLease::acquire();
    let mut project = scratch("problems-capture");
    for (name, class, source) in [
        (
            "Inventory",
            ClassId::ModuleScript,
            "--!strict\nlocal Inventory = {}\n\nfunction Inventory.add(item: string, count: number)\n\treturn item .. count\nend\n\nlocal total: number = \"none\"\nlocal slots = Inventory.add(\"sword\")\nlocal holder = world:FindFirstChild(\"Holder\")\nprint(holder.Name, slots, total)\nreturn Inventory\n",
        ),
        (
            "Doors",
            ClassId::Script,
            "local doors = world:GetChildren()\nfor _, door in doors do\n\tdoor.Transparency = 1\nend\nlocal unusedCount = #doors\nprint(undefinedThing)\n",
        ),
        (
            "Spawner",
            ClassId::Script,
            "--!strict\nlocal part = Instance.new(\"Prat\")\nlocal model = Instance.new(\"Model\")\nmodel.Nmae = \"Crate\"\nlocal material = Enum.Material.Stone\nprint(part, material)\nlocal function spawn(x: number, y: number)\n\treturn x + y\nend\nspawn(1, 2, 3)\nif x then\n",
        ),
    ] {
        let id = project
            .document_mut()
            .insert_instance(class, None)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(id, ScriptProperty::Source(source.to_owned()))
            .expect("give it a source");
        project.document_mut().rename(id, name).expect("name it");
    }
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    assert!(
        probe.logs.is_empty(),
        "logged while mounting: {:?}",
        probe.logs
    );
    settle(&mut probe);
    assert!(
        probe.press("ProblemsChip", 20),
        "the title bar opens Problems"
    );
    let splitter = probe.rect("ConsoleSplitter").expect("the console splitter");
    let at = (
        splitter[0] + splitter[2] / 2.0,
        splitter[1] + splitter[3] / 2.0,
    );
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 170.0), 10);
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-00-open.png");

    let row = probe.rect("ProblemRow").expect("a problem row");
    probe.mouse_down((row[0] + 60.0, row[1] + 12.0 + row[3]), 1);
    probe.mouse_up(4);
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-01-chosen.png");

    assert!(
        probe.press("ProblemsGroupBy", 20),
        "grouping switches to rules"
    );
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-02-by-rule.png");
    assert!(probe.press("ProblemsGroupBy", 20));

    assert!(probe.press("ProblemsShow_hint", 20), "hints show");
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-03-hints.png");

    assert!(probe.press("ProblemsScope", 20), "only the open script");
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-04-open-script.png");
    assert!(probe.press("ProblemsScope", 20));

    if let Some(splitter) = probe.rect("RightSplitter") {
        let at = (
            splitter[0] + splitter[2] / 2.0,
            splitter[1] + splitter[3] / 2.0,
        );
        probe.drag("RightSplitter", at, (at.0 - 520.0, at.1), 10);
    }
    settle(&mut probe);
    shoot(&mut probe, &dir, "problems-05-narrow.png");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn inspector_shows_chosen_problem() {
    let mut project = scratch("problem-inspector");
    let id = project
        .document_mut()
        .insert_instance(ClassId::Script, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(
            id,
            ScriptProperty::Source(
                "--!strict\nlocal total: number = \"none\"\nprint(total)\n".to_owned(),
            ),
        )
        .expect("give it a source");
    project.document_mut().rename(id, "Score").expect("name it");
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let capture = asterune_env::CAPTURE.os().is_some();
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    settle(&mut probe);
    assert!(
        probe.press("ProblemsChip", 20),
        "the title bar opens Problems"
    );
    settle(&mut probe);
    assert!(
        !probe.holds("ProblemsInspector"),
        "the pane keeps no inspector of its own"
    );
    assert!(probe.press("ProblemRow", 8), "a problem chosen");
    settle(&mut probe);
    assert!(
        probe.holds("ProblemsInspector") && probe.holds("InspectorExcerpt"),
        "the Inspector shows the problem with its code"
    );
    assert!(
        !probe.holds("InspectorHead"),
        "the Inspector's header names the rule, not a head of its own"
    );
    assert_eq!(
        probe.content("SubjectClass").as_deref(),
        Some("Error · type-mismatch · Score")
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        shoot(
            &mut probe,
            &std::path::PathBuf::from(dir),
            "inspector-problem.png",
        );
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn script_buffers_have_independent_undo() {
    let (host, mut probe, id) = open_script("buffer-undo", "local a = 1\n", false);
    assert!(
        probe.holds("CodeSurface"),
        "the script is open in the editor"
    );
    let source = |host: &StudioHost| -> String {
        host.invoke("document.source", &json!({ "id": id }))
            .unwrap()["source"]
            .as_str()
            .unwrap_or("")
            .to_owned()
    };
    let revision = || host.project.borrow().document().revision();

    let before = revision();
    probe.type_text("--typed", 4);
    probe.key("KeyZ", true, false, 6);
    probe.key("KeyS", true, false, 10);
    assert_eq!(
        source(&host),
        "local a = 1\n",
        "the typing is gone from the buffer"
    );
    assert_eq!(revision(), before, "and the place's history never saw it");

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "insert", "class": "Folder" } }),
    )
    .expect("a folder goes in");
    let folders = |host: &StudioHost| {
        host.project
            .borrow()
            .document()
            .arena()
            .iter()
            .filter(|node| node.class == ClassId::Folder)
            .count()
    };
    let with_folder = folders(&host);
    probe.step(4);
    assert!(
        probe.press(&format!("Tab_script-{id}"), 6),
        "back to the script"
    );
    probe.type_text("-- kept", 4);
    assert!(probe.press("Tab_workspace", 6), "to the place");
    probe.key("KeyZ", true, false, 8);
    assert_eq!(
        folders(&host),
        with_folder - 1,
        "the place's edit is taken back"
    );
    assert!(probe.press(&format!("Tab_script-{id}"), 6));
    probe.key("KeyS", true, false, 10);
    assert!(
        source(&host).contains("-- kept"),
        "and the typing is still in the buffer: {}",
        source(&host)
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn editor_feature_keeps_requests_and_sessions_consistent() {
    use asterune_game_core::{ScriptHost, ScriptLogLevel, World, WorldRef};

    fn run_checked(host: &ScriptHost, source: &str, name: &str) -> bool {
        host.run_internal(source, name)
            .expect("execute the editor spec");
        let mut finished = false;
        for log in host.drain_logs() {
            assert_ne!(log.level, ScriptLogLevel::Error, "{}", log.message);
            finished |= log.message.contains("editor cases passed");
        }
        finished
    }

    let mut world = World::new();
    crate::studio_assets::install_modules(&mut world);

    let host = ScriptHost::new_studio(WorldRef::new(world), "editor spec").unwrap();
    assert!(!run_checked(
        &host,
        include_str!("editor_feature.astra"),
        "editor_feature"
    ));
    host.step(1.0 / 30.0);
    assert!(run_checked(&host, "", "editor_feature completion"));
}

#[test]
#[ignore = "manual typing benchmark"]
fn editor_typing_bench() {
    let lines: usize = std::env::var("EDITOR_TYPING_LINES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(2000);
    let mut source = String::new();
    for index in 0..lines {
        source.push_str(&format!(
            "local value{index} = math.floor({index} * 3 + 1) -- a line of the script\n"
        ));
    }
    source.push_str("return value0\n");
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _id) = open_script("typing-bench", &source, true);
    for _ in 0..60 {
        probe.step(1);
        probe.submit_frame().unwrap();
    }
    click(&mut probe, 10, 1);
    let ms = |since: std::time::Instant| since.elapsed().as_secs_f64() * 1000.0;
    let mut keys = Vec::new();
    let mut between = Vec::new();
    let text = "local typed = value12 + math.max(value3, 4)\n";
    let repeats: usize = std::env::var("EDITOR_TYPING_REPEAT")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(4);
    for _ in 0..repeats {
        for character in text.chars() {
            let start = std::time::Instant::now();
            probe.type_text(&character.to_string(), 0);
            probe.step(1);
            probe.submit_frame().unwrap();
            keys.push(ms(start));
            for _ in 0..2 {
                let start = std::time::Instant::now();
                probe.step(1);
                probe.submit_frame().unwrap();
                between.push(ms(start));
            }
        }
    }
    let report = |name: &str, mut samples: Vec<f64>| {
        samples.sort_by(f64::total_cmp);
        let mean = samples.iter().sum::<f64>() / samples.len() as f64;
        eprintln!(
            "TYPING {name} n={} mean={mean:.2} p50={:.2} p95={:.2} max={:.2}",
            samples.len(),
            samples[samples.len() / 2],
            samples[(samples.len() * 95 / 100).min(samples.len() - 1)],
            samples.last().unwrap()
        );
    };
    report("keystroke", keys);
    report("between", between);
}

#[test]
fn wheel_scrolls_code() {
    let _process = asterune_engine::GpuLease::acquire();
    let source: String = (1..=200)
        .map(|n| format!("local line{n:03} = {n}\n"))
        .collect();
    let (_host, mut probe, _id) = open_script("editor-wheel", &source, false);
    let shows = |probe: &ShellProbe, needle: &str| {
        probe
            .text_under("EditorLines")
            .iter()
            .any(|text| text.contains(needle))
    };
    assert!(shows(&probe, "line001"), "the top of the script is in view");
    let (x, y) = point(&probe, 5, 5);
    probe.scroll_at((x, y), -10.0, 4);
    assert!(
        !shows(&probe, "line001") && shows(&probe, "line031"),
        "ten notches down scroll thirty lines"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn plain(markup: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in markup.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

#[test]
fn editor_processes_all_keys_in_frame() {
    let _process = asterune_engine::GpuLease::acquire();
    let (host, mut probe, id) = open_script("editor-burst", "local a = 1\n", false);
    click(&mut probe, 1, 12);
    probe.press_key("End", false, false, false, None, 2);
    probe.type_text("\nx = 1 + 2\ny = x", 0);
    probe.step(4);
    probe.key("KeyS", true, false, 10);
    let source = host
        .invoke("document.source", &json!({ "id": id }))
        .unwrap()["source"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    assert_eq!(source, "local a = 1\nx = 1 + 2\ny = x\n");
}

#[test]
fn wheel_scrolls_suggestions() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _id) = open_script("editor-list-wheel", "local a = 1\n", false);
    click(&mut probe, 1, 12);
    probe.press_key("End", false, false, false, None, 2);
    probe.press_key("Enter", false, false, false, None, 2);
    probe.type_text("world.", 4);
    settle(&mut probe);
    let shown = |probe: &ShellProbe| -> Vec<usize> {
        let mut rows: Vec<usize> = probe
            .names_with_prefix("CompletionItem_")
            .iter()
            .filter_map(|name| name["CompletionItem_".len()..].parse().ok())
            .collect();
        rows.sort_unstable();
        rows
    };
    assert_eq!(
        shown(&probe),
        (1..=10).collect::<Vec<_>>(),
        "ten rows show at once"
    );
    let list = probe.rect("CompletionList").expect("the list is open");
    probe.scroll_at((list[0] + 60.0, list[1] + 40.0), -1.0, 4);
    assert_eq!(
        shown(&probe),
        (4..=13).collect::<Vec<_>>(),
        "one notch is three rows"
    );
    assert!(
        probe
            .text_under("CompletionFooter")
            .iter()
            .any(|text| text.starts_with("1 of")),
        "the first suggestion is still the one chosen: {:?}",
        probe.text_under("CompletionFooter")
    );
    assert!(
        probe
            .text_under("EditorLines")
            .iter()
            .any(|text| plain(text).contains("local a = 1")),
        "the code stayed where it was"
    );
    probe.scroll_at((list[0] + 60.0, list[1] + 40.0), 1.0, 4);
    assert_eq!(shown(&probe), (1..=10).collect::<Vec<_>>());

    probe.press_key("Escape", false, false, false, None, 2);
    probe.press_key("Backspace", false, false, false, None, 2);
    probe.type_text(":", 4);
    settle(&mut probe);
    let rows: Vec<Vec<String>> = probe
        .names_with_prefix("CompletionItem_")
        .iter()
        .map(|row| {
            probe
                .text_under(row)
                .iter()
                .map(|text| plain(text))
                .collect()
        })
        .collect();
    let clone = rows
        .iter()
        .find(|texts| texts.iter().any(|text| text == "Clone()"))
        .unwrap_or_else(|| panic!("a method reads as a call: {rows:?}"));
    assert!(
        clone.iter().any(|text| text == "→ Instance"),
        "and says what it returns: {clone:?}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn hover_card_waits_for_pointer() {
    let _process = asterune_engine::GpuLease::acquire();
    let (_host, mut probe, _id) = open_script("editor-hover-travel", SAMPLE, false);
    let (x, y) = point(&probe, 11, 20);
    probe.mouse_move((x, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.mouse_move((x + 1.0, y), 2);
    std::thread::sleep(std::time::Duration::from_millis(650));
    probe.step(4);
    settle(&mut probe);
    let card = probe.rect("HoverCard").expect("the name's card shows");
    let target = (card[0] + 30.0, card[1] + card[3] / 2.0);
    for step in 1..=4 {
        let t = step as f32 / 4.0;
        probe.mouse_move((x + (target.0 - x) * t, y + (target.1 - y) * t), 1);
    }
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(4);
    assert!(
        probe.rect("HoverCard").is_some(),
        "the card is still there under the pointer"
    );
    probe.mouse_move((card[0] + card[2] + 40.0, card[1] + 300.0), 2);
    std::thread::sleep(std::time::Duration::from_millis(600));
    probe.step(4);
    assert!(
        probe.rect("HoverCard").is_none(),
        "the pointer left: the card went"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn completion_docs_fit_small_window() {
    let _process = asterune_engine::GpuLease::acquire();
    let sentence = "What this does, at length, so that the card has to wrap it many times over. ";
    let source = format!(
        "--- {}\n--- {}\nlocal function wellDocumented() end\n{}",
        sentence.repeat(6),
        sentence.repeat(6),
        "\n".repeat(40)
    );
    let (_host, mut probe, _id) = open_script("editor-small-docs", &source, false);
    for (height, must_show) in [(820, true), (560, false)] {
        probe.resize(1000, height, 20);
        let surface = probe.rect("CodeSurface").expect("the code surface");
        let last = (surface[3] / 20.0) as usize - 1;
        for line in [5, last] {
            click(&mut probe, line, 1);
            probe.type_text("wellDoc", 4);
            settle(&mut probe);
            let list = probe.rect("CompletionList").expect("the list is open");
            assert!(
                list[0] >= surface[0] - 80.0
                    && list[1] >= 0.0
                    && list[1] + list[3] <= height as f32,
                "{height}px, line {line}: list {list:?}"
            );
            match probe.rect("CompletionDocs") {
                Some(docs) => assert!(
                    docs[0] >= 0.0
                        && docs[0] + docs[2] <= 1000.0
                        && docs[1] >= 0.0
                        && docs[1] + docs[3] <= height as f32,
                    "{height}px, line {line}: the documentation {docs:?} is inside the window"
                ),
                None => assert!(
                    !must_show,
                    "{height}px, line {line}: the card has room to show"
                ),
            }
            probe.press_key("Escape", false, false, false, None, 2);
            for _ in 0.."wellDoc".len() {
                probe.press_key("Backspace", false, false, false, None, 1);
            }
        }
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}
