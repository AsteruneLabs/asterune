use asterune_engine::shell;
use asterune_engine::shell::{ShellProbe, VIEWPORT_FRAME};
use asterune_game_core::WorldRef;
use asterune_game_core::instance::ClassId;

use super::*;
use crate::document::ScriptProperty;

#[test]
fn problem_counts_open_console() {
    let mut project = scratch_project("problems-chip");
    let script = project
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::ModuleScript, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(script, ScriptProperty::Source("local x = {".to_owned()))
        .expect("give it a source the compiler refuses");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let mut probe =
        shell::probe(&config(), host, (1600, 900), 12, false).expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    assert!(
        probe.rect("Count_errors").is_some(),
        "the chip is drawn even at zero: a cluster that appears when a count does \
         pushes its neighbours sideways"
    );
    assert!(
        probe.press("ProblemsChip", 20),
        "the whole chip is pressable"
    );
    let listed = probe.text_under("DockPanel_Problems");
    assert!(
        listed.iter().any(|line| line.contains("Expected '}'")
            || line.starts_with("Expected <font") && line.contains(">}</font>")),
        "and the Problems pane is open on what the language service said: {listed:?}"
    );
    assert!(
        listed.iter().any(|line| line.contains("ModuleScript")),
        "against the script it said it about: {listed:?}"
    );
}

#[test]
fn script_tab_edits_reach_document() {
    const SOURCE: &str = "local Config = {}\n-- a comment\nreturn Config\n";

    let mut project = scratch_project("editor");
    let script = project
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::ModuleScript, None)
        .expect("insert a script to open");
    project
        .document_mut()
        .set_script_property(script, ScriptProperty::Source(SOURCE.to_owned()))
        .expect("give it a source");
    project
        .document_mut()
        .rename(script, "Config")
        .expect("name it");
    project.document_mut().set_selection([script]);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        !probe.holds("CodeRoot"),
        "an Astra game has no Rust package tree"
    );
    assert!(!probe.holds("ScriptEditor"), "the place is what is open");

    probe.key("Enter", false, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(probe.holds("ScriptEditor"), "the editor opened");
    assert!(probe.holds("Gutter") && probe.holds("CodeSurface"));
    assert!(
        !probe.holds(VIEWPORT_FRAME),
        "and the 3D view's hole is gone, so its passes stop rather than draw \
         under an opaque editor"
    );

    let lines = probe
        .elements
        .iter()
        .filter(|(name, _)| name == "CodeLine")
        .count();
    assert!(lines >= 3, "one painted row per line: {lines}");
    assert_eq!(
        (probe.content("Caret_line"), probe.content("Caret_column")),
        (Some("1".to_owned()), Some("1".to_owned())),
        "tab strip caret position"
    );

    let settle = |probe: &mut ShellProbe| {
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_millis(200));
            probe.step(2);
        }
    };
    settle(&mut probe);
    assert!(
        probe.holds("EditorClean"),
        "the file checks out to start with"
    );
    probe.press_key("KeyA", true, false, false, None, 2);
    probe.type_text("local x = = 1", 2);
    settle(&mut probe);
    assert!(
        probe.holds("EditorProblems") && !probe.holds("EditorClean"),
        "a syntax error is reported as soon as typing pauses"
    );

    probe.press_key("KeyA", true, false, false, None, 2);
    probe.type_text("local Config = { rounds = 3 }", 2);
    probe.press_key("Escape", false, false, false, None, 2);
    probe.press_key("Enter", false, false, false, None, 2);
    probe.type_text("return Config", 2);
    probe.press_key("Escape", false, false, false, None, 2);
    probe.press_key("Enter", false, false, false, None, 2);
    assert!(probe.holds("DocumentUnsaved"), "unsaved document indicator");
    probe.key("KeyS", true, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    let saved = host
        .invoke("document.source", &json!({ "id": script }))
        .expect("the host answers the script");
    assert_eq!(
        saved["source"].as_str(),
        Some("local Config = { rounds = 3 }\nreturn Config\n"),
        "Ctrl+S wrote the buffer to the document"
    );
    assert!(
        probe.step_until(20.0, |probe| !probe.holds("DocumentUnsaved")),
        "saved document indicator cleared"
    );

    assert!(probe.press("Tab_workspace", 20));
    assert!(
        !probe.holds("CaretReadout"),
        "caret readout hidden on world tab"
    );

    host.invoke(
        "document.command",
        &json!({ "command": { "command": "undo" } }),
    )
    .expect("the document undoes");
    let restored = host
        .invoke("document.source", &json!({ "id": script }))
        .expect("the host answers the script");
    assert_eq!(restored["source"].as_str(), Some(SOURCE));
}

#[test]
fn project_search_opens_script_at_line() {
    let mut project = scratch_project("find");
    let script = project
        .document_mut()
        .insert_instance(asterune_game_core::instance::ClassId::ModuleScript, None)
        .expect("insert a script");
    project
        .document_mut()
        .set_script_property(
            script,
            ScriptProperty::Source(concat(&[
                "local Mode = {}",
                "",
                "function Mode.start(map)",
                "\treturn map",
                "end",
                "",
                "return Mode",
            ])),
        )
        .expect("give it a source");
    project
        .document_mut()
        .rename(script, "Mode")
        .expect("name it");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);

    let found = host
        .invoke("document.findInScripts", &json!({ "query": "Mode.start" }))
        .expect("the host searches scripts");
    let rows = found["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), 1, "one line contains it: {found}");
    assert_eq!(rows[0]["script"], json!("Mode"));
    assert_eq!(rows[0]["line"], json!(3), "one-based, as the gutter counts");
    assert_eq!(
        rows[0]["text"],
        json!("function Mode.start(map)"),
        "trimmed, because a hit forty spaces in is forty spaces of nothing"
    );

    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds("CommandPalette"), "the bar is closed");

    assert!(
        probe.press("ProjectSearch", 20),
        "the title bar opens the command bar"
    );
    assert!(probe.holds("CommandPalette"), "the bar opened");
    assert!(
        probe.asked_for_focus("PaletteBox"),
        "and its box takes the caret straight away"
    );
    assert!(probe.set_text("PaletteBox", "#Mode.start", 20));
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("PaletteItem_1"),
        "# searches the text of every script"
    );
    assert!(
        probe
            .text_under("PaletteItem_1")
            .iter()
            .any(|text| text.contains("Mode:3")),
        "the hit names its script and line: {:?}",
        probe.text_under("PaletteItem_1")
    );

    assert!(
        probe.press("PaletteItem_1", 20),
        "and pressing it goes there"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(!probe.holds("CommandPalette"), "the bar closed behind it");
    assert!(probe.holds("ScriptEditor"), "the script opened");
    assert!(
        probe.holds("Gutter"),
        "with its gutter, which is what says where you landed"
    );
    assert_eq!(
        probe.content("Caret_line"),
        Some("3".to_owned()),
        "on the line of the hit"
    );

    probe.key("KeyF", true, false, 20);
    assert!(probe.holds("EditorFind"), "Ctrl+F in a script finds in it");
    assert!(!probe.holds("CommandPalette"));
    probe.press_key("Escape", false, false, false, None, 6);
    assert!(!probe.holds("EditorFind"), "and Escape puts it away");
    assert!(probe.press("Tab_workspace", 20));
    probe.key("KeyF", true, false, 20);
    assert!(
        probe.holds("CommandPalette"),
        "Ctrl+F opens the bar on text"
    );
    assert!(probe.set_text("PaletteBox", "mode.start", 20));
    probe.key("ArrowDown", false, false, 5);
    probe.key("ControlLeft", true, false, 1);
    let _ = probe.type_key("Enter", true, false, 20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    assert!(
        probe.holds("FindPanel"),
        "Ctrl+Enter shows every match in the Find pane"
    );
    assert!(probe.holds("FindHit"), "with the hit in it");
    assert!(probe.holds("GroupName"), "under its script");
    assert!(probe.set_text("FindBox", "nothing like this", 2));
    std::thread::sleep(std::time::Duration::from_millis(200));
    probe.step(10);
    assert!(
        probe.holds("FindEmpty"),
        "a search that finds nothing says so"
    );
    assert!(probe.press("FindSearchOption_regex", 10));
    assert!(probe.set_text("FindBox", "Mode%.(", 2));
    std::thread::sleep(std::time::Duration::from_millis(200));
    probe.step(10);
    assert!(
        probe
            .text_under("FindEmpty")
            .iter()
            .any(|text| text.contains("Invalid pattern")),
        "a broken pattern says why: {:?}",
        probe.text_under("FindEmpty")
    );
    assert!(probe.set_text("FindBox", r"Mode\.st\w+", 2));
    std::thread::sleep(std::time::Duration::from_millis(200));
    probe.step(10);
    assert!(probe.holds("FindHit"), "and a good one finds the line");
    assert!(
        probe
            .text_under("FindHit")
            .iter()
            .any(|text| text.contains("<b>Mode.start</b>")),
        "with the match lit: {:?}",
        probe.text_under("FindHit")
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn problems_lists_compile_errors() {
    let mut project = scratch_project("problems");
    for (name, source) in [("Good", "return {}"), ("Broken", "local x = {")] {
        let script = project
            .document_mut()
            .insert_instance(asterune_game_core::instance::ClassId::ModuleScript, None)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(script, ScriptProperty::Source(source.to_owned()))
            .expect("give it a source");
        project
            .document_mut()
            .rename(script, name)
            .expect("name it");
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);

    let problems = host
        .invoke("document.problems", &Value::Null)
        .expect("the host compiles them");
    let rows = problems.as_array().expect("rows");
    assert_eq!(rows.len(), 1, "one script is broken: {problems}");
    assert_eq!(rows[0]["script"], json!("Broken"));
    assert!(
        rows[0]["text"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
}

#[test]
fn output_pane_follows_tail() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("console"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    for index in 0..60 {
        host.push_output_from(&format!("line {index}"), "output", "Play");
    }
    host.push_output_from(
        "[string \"Script.Round\"]:42: attempt to index nil with 'Team'\nstack traceback:\n\t[string \"Script.Round\"]:42",
        "error",
        "Play",
    );
    host.push_output("Playtest stopped");
    probe.step(20);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let content = probe
        .content("OutputText")
        .expect("the log is one text box");
    let lines: Vec<&str> = content.lines().collect();
    assert_eq!(
        lines.len(),
        64,
        "sixty prints, three lines of error, one of Studio: {content}"
    );
    assert_eq!(lines[0], "line 0");
    assert!(
        lines[60].starts_with("ERROR: [string \"Script.Round\"]:42"),
        "the error is labelled: {}",
        lines[60]
    );
    assert!(
        lines[62].starts_with("       "),
        "and its traceback indented under it"
    );
    assert!(!probe.holds("Line1"), "no element per line");

    assert_eq!(probe.text_under("OutputShow_output"), vec!["60".to_owned()]);
    assert_eq!(probe.text_under("OutputShow_error"), vec!["1".to_owned()]);
    assert_eq!(probe.text_under("OutputShow_studio"), vec!["1".to_owned()]);

    let content = probe.rect("OutputContent").expect("the content mounted");
    let text = probe.rect("OutputText").expect("the box mounted");
    let pitch = 18.0;
    let end = text[1] + lines.len() as f32 * pitch;
    assert!(
        end <= content[1] + content[3] + 1.0 && end >= content[1] + content[3] - pitch * 2.0,
        "the newest line is at the bottom of the content: {end} vs {}",
        content[1] + content[3]
    );

    assert!(probe.press("OutputShow_output", 10));
    let content = probe.content("OutputText").unwrap();
    assert_eq!(content.lines().count(), 4, "{content}");
    assert_eq!(probe.text_under("OutputShow_output"), vec!["60".to_owned()]);
    assert!(probe.press("OutputShow_output", 10));

    assert!(probe.set_text("OutputFilterBox", "attempt", 10));
    let content = probe.content("OutputText").unwrap();
    assert_eq!(content.lines().count(), 3, "{content}");

    assert!(probe.set_text("OutputFilterBox", "", 10));
    assert!(probe.press("OutputClear", 10));
    assert_eq!(probe.content("OutputText").unwrap_or_default(), "");
    assert!(probe.holds("OutputEmpty"));
}

#[test]
#[ignore]
fn output_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Output captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("output-capture"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 120, true)
        .expect("mount the Studio interface");
    std::fs::create_dir_all(&dir).expect("capture dir");
    let write = |name: &str, rgba: Vec<u8>| {
        let sheet = image::RgbaImage::from_raw(1600, 900, rgba).expect("rgba");
        let path = dir.join(name);
        sheet.save(&path).expect("save the capture");
        eprintln!("wrote {}", path.display());
    };
    probe.drag("ConsoleSplitter", (800.0, 620.0), (800.0, 470.0), 10);

    host.push_output("Asterune Studio — Scratch opened");
    host.push_output_from("Sync: 4 scripts in step with the world", "info", "Sync");
    host.push_output("Playtest started — Scratch from Lobby");
    host.push_output_from("Loading 14 assets", "output", "Play");
    host.push_output_from("Spawned Player1 at (0, 10, 0)", "output", "Play");
    for _ in 0..3 {
        host.push_output_from(
            "Character: no rig for R6 accessory \"Hat\"",
            "warning",
            "Play",
        );
    }
    host.push_output_from(
        "[string \"Script.Round\"]:42: attempt to index nil with 'Team'\nstack traceback:\n\t[string \"Script.Round\"]:42 function startRound\n\t[string \"Script.Round\"]:88",
        "error",
        "Play",
    );
    host.push_output_from(
        "{ score = 12, team = \"Red\", players = { \"Player1\", \"Player2\" } }",
        "output",
        "Play",
    );
    host.push_output_from("Round over", "output", "Play");
    host.push_output("Playtest stopped");
    probe.step(20);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-output.png", rgba);
    }

    assert!(probe.press("OutputTimestamps", 10));
    assert!(probe.press("OutputCollapse", 10));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-output-collapsed.png", rgba);
    }

    assert!(probe.set_text("OutputFilterBox", "round", 10));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-output-filtered.png", rgba);
    }
    assert!(probe.set_text("OutputFilterBox", "", 10));
    assert!(probe.press("OutputTimestamps", 10));
    assert!(probe.press("OutputCollapse", 10));

    let content = probe.content("OutputText").unwrap_or_default();
    let at = |needle: &str| content[..content.find(needle).unwrap_or(0)].chars().count();
    assert!(probe.select("OutputText", at("Spawned") + 8, at("no rig") + 6, 2));
    probe.focus(Some("OutputText"));
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-output-selected.png", rgba);
    }
    probe.focus(None);

    for index in 0..400 {
        host.push_output_from(
            &format!("frame {index}: physics step 4.2 ms, 312 contacts"),
            "output",
            "Play",
        );
    }
    probe.step(10);
    probe.hover("OutputText", (800.0, 700.0), 2);
    for _ in 0..12 {
        probe.wheel("OutputText", 1.0, 1);
    }
    host.push_output_from("A new line while scrolled away", "output", "Play");
    probe.step(10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-output-scrolled.png", rgba);
    }

    assert!(probe.press("Tab_Problems", 10));
    probe.step(10);
    probe.capture();
    if let Some(rgba) = probe.rgba.take() {
        write("studio-problems-clear.png", rgba);
    }
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn output_log_input() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("console-input"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    for index in 0..80 {
        host.push_output_from(&format!("line {index:02}"), "output", "Play");
    }
    probe.step(10);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);

    let pitch = 18.0;
    let cell = 12.0 * 0.6;
    let at = |probe: &ShellProbe, line: usize, column: usize| {
        let text = probe.rect("OutputText").expect("the log mounted");
        (
            text[0] + column as f32 * cell + 1.0,
            text[1] + line as f32 * pitch + pitch * 0.5,
        )
    };

    probe.mouse_down(at(&probe, 77, 0), 2);
    assert_eq!(
        probe.focused_box().as_deref(),
        Some("OutputText"),
        "the press focused the log"
    );
    probe.mouse_move(at(&probe, 79, 4), 2);
    probe.mouse_up(2);
    assert!(
        probe.type_key("KeyC", true, false, 2),
        "the log takes its own copy"
    );
    assert_eq!(probe.clipboard().as_deref(), Some("line 77\nline 78\nline"));

    assert!(
        !probe.type_key("KeyS", true, false, 2),
        "Ctrl+S is not the log's"
    );
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while host.invoke("tasks.list", &json!({})).unwrap()["live"]
        .as_array()
        .is_some_and(|live| !live.is_empty())
    {
        assert!(std::time::Instant::now() < until, "the save never finished");
        probe.step(1);
    }
    probe.step(4);

    let word = at(&probe, 78, 6);
    probe.mouse_down(word, 1);
    probe.mouse_up(1);
    probe.mouse_down(word, 1);
    probe.mouse_up(1);
    probe.type_key("KeyC", true, false, 2);
    assert_eq!(probe.clipboard().as_deref(), Some("78"));

    let before = probe.rect("OutputText").unwrap()[1];
    let content = probe.rect("OutputContent").unwrap();
    probe.scroll_at(
        (content[0] + content[2] * 0.5, content[1] + content[3] * 0.5),
        1.0,
        4,
    );
    let after = probe.rect("OutputText").unwrap()[1];
    assert_eq!(after - before, 3.0 * pitch, "one notch is three lines");
    assert!(
        probe.holds("OutputLatest"),
        "and the log offers the way back"
    );
    let latest = probe.rect("OutputLatest").unwrap();
    probe.mouse_down(
        (latest[0] + latest[2] * 0.5, latest[1] + latest[3] * 0.5),
        1,
    );
    probe.mouse_up(4);
    assert_eq!(
        probe.rect("OutputText").unwrap()[1],
        before,
        "back at the end"
    );
    assert!(!probe.holds("OutputLatest"));

    probe.scroll_at(
        (content[0] + content[2] * 0.5, content[1] + content[3] * 0.5),
        4.0,
        4,
    );
    let parked = probe.rect("OutputText").unwrap()[1];
    probe.mouse_down((content[0] + 40.0, content[1] + pitch), 2);
    probe.mouse_move((content[0] + 40.0, content[1] + content[3] + 30.0), 30);
    let dragged = probe.rect("OutputText").unwrap()[1];
    assert!(
        dragged < parked - pitch,
        "the log scrolled after the pointer: {parked} -> {dragged}"
    );
    probe.mouse_up(2);
    probe.type_key("KeyC", true, false, 2);
    let copied = probe.clipboard().unwrap_or_default();
    assert!(
        copied.lines().count() > 8,
        "and the selection grew with it: {copied:?}"
    );
    let latest = probe
        .rect("OutputLatest")
        .map(|rect| (rect[0] + rect[2] * 0.5, rect[1] + rect[3] * 0.5));
    if let Some(latest) = latest {
        probe.mouse_down(latest, 1);
        probe.mouse_up(4);
    }

    host.push_output_from(
        "[string \"Script.Round\"]:42: attempt to call nil",
        "error",
        "Play",
    );
    probe.step(4);
    let link = probe.rect("OutputLink").expect("the address is a link");
    probe.mouse_down((link[0] + link[2] * 0.5, link[1] + link[3] * 0.5), 1);
    probe.mouse_up(4);
    assert!(
        probe
            .content("OutputText")
            .unwrap()
            .ends_with("Script Script.Round not found in this scene"),
        "a link to a script the scene does not have says so"
    );

    probe.mouse_down(at(&probe, 70, 1), 1);
    probe.mouse_up(1);
    probe.type_key("Escape", false, false, 2);
    assert_eq!(probe.focused_box(), None);
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn output_collapses_repeats() {
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(scratch_project("console-fold"));
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    for _ in 0..5 {
        host.push_output_from("tick", "warning", "Play");
    }
    probe.step(10);
    let content = probe.content("OutputText").unwrap();
    assert_eq!(content.lines().count(), 5, "{content}");
    assert!(probe.press("OutputCollapse", 10));
    assert_eq!(probe.content("OutputText").unwrap(), "WARNING: (5) tick");
    assert!(probe.press("OutputTimestamps", 10));
    let stamped = probe.content("OutputText").unwrap();
    assert!(
        stamped.len() == "00:00:00 WARNING: (5) tick".len()
            && stamped.ends_with(" WARNING: (5) tick"),
        "{stamped}"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn console_has_schedule_tab() {
    let project = scratch_project("schedule-tab");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
    show_panel(&host, &mut probe, "Profiler");
    assert!(
        probe.press("Tab_Profiler", 20),
        "the console offers the Profiler"
    );
    assert!(
        probe.press("ProfilerView_systems", 20),
        "whose rail offers Systems"
    );
    assert!(probe.holds("SchedulePanel"), "which opens the panel");
    assert!(
        probe.holds("ScheduleEmpty"),
        "whose empty state says to run the place"
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

fn schedule_with_a_conflict_and_a_cycle() -> serde_json::Value {
    use asterune_game_core::instance::{ClassId, InstanceComponent, ScriptComponent};
    let world = WorldRef::new(asterune_game_core::World::new());
    let host = asterune_game_core::ScriptHost::new(world.clone(), "schedule").unwrap();
    let add = |class: ClassId, parent: ClassId, name: &str, source: &str| {
        let mut world = world.borrow_mut();
        let parent = world.data_model.get_service(parent).unwrap();
        let arena = world.instances_mut();
        let id = arena.allocate(
            class,
            name,
            InstanceComponent::Script(ScriptComponent {
                source: source.to_owned(),
                disabled: false,
                ..Default::default()
            }),
        );
        arena.set_parent(id, Some(parent)).unwrap();
    };
    add(
        ClassId::ComponentDefinition,
        ClassId::Shared,
        "Vitality",
        "return Component.define({ Current = Component.number(100, { min = 0 }) })",
    );
    let damage = r#"
        local q = Query.new(require(game.Shared.Vitality))
        return System.define({}, function()
            for _, health in q do health.Current -= 10 end
        end)
    "#;
    add(ClassId::System, ClassId::Server, "Poison", damage);
    add(ClassId::System, ClassId::Server, "Fire", damage);
    let waits = |other: &str| {
        format!("return System.define({{ after = {{ script.Parent.{other} }} }}, function() end)")
    };
    add(ClassId::System, ClassId::Server, "Chicken", &waits("Egg"));
    add(ClassId::System, ClassId::Server, "Egg", &waits("Chicken"));
    host.run(
        "Instance.new('Object', world).Name = 'Zombie' \
         world.Zombie:AddComponent(require(game.Shared.Vitality))",
        "setup",
    )
    .unwrap();
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    serde_json::to_value(host.schedule_report()).unwrap()
}

#[test]
fn schedule_view_reports_conflict_and_cycle() {
    let project = scratch_project("schedule-view");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.force_playtest_running(true);
    host.force_playtest_schedule("Server", schedule_with_a_conflict_and_a_cycle());
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Profiler");
    assert!(
        probe.press("Tab_Profiler", 20),
        "the console offers the Profiler"
    );
    assert!(
        probe.press("ProfilerView_systems", 20),
        "whose rail offers Systems"
    );
    for _ in 0..40 {
        if probe.holds("ScheduleList") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        probe.step(2);
    }
    assert!(probe.holds("ScheduleList"), "the schedule arrived");
    let texts = probe.text_under("ScheduleList");
    let has = |needle: &str| texts.iter().any(|text| text.contains(needle));
    assert!(
        has(
            "Update: conflicting writes by Server.Poison, Server.Fire to \
             Vitality.Current on World.Zombie. Kept Server.Fire's value"
        ),
        "the conflict names both writers, the field and the instance: {texts:#?}"
    );
    assert!(
        has("in a cycle: Server.Chicken → Server.Egg → \
             Server.Chicken"),
        "the cycle names its Systems: {texts:#?}"
    );
    assert!(has("Server.Poison"), "each System's path: {texts:#?}");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn entities_view_reports_owners_archetypes_and_systems() {
    use asterune_game_core::instance::object::{EntitySpawner, Geometry};
    let world = WorldRef::new(asterune_game_core::World::new());
    let script = asterune_game_core::ScriptHost::new(world.clone(), "entities").unwrap();
    {
        let mut world = world.borrow_mut();
        world.spawn(
            asterune_game_core::world_api::Object::empty()
                .named("Cubes")
                .with(Geometry::block(glam::Vec3::splat(20.0)))
                .with(EntitySpawner {
                    count: 2500,
                    speed: 1.0,
                    ..Default::default()
                }),
        );
    }
    script.step(1.0 / 60.0);
    script.step(1.0 / 60.0);
    let report = serde_json::to_value(script.schedule_report()).unwrap();
    assert_eq!(report["Entities"]["Entities"], serde_json::json!(2500));

    let project = scratch_project("entities-view");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.force_playtest_running(true);
    host.force_playtest_schedule("Server", report);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, false)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Profiler");
    assert!(
        probe.press("Tab_Profiler", 20),
        "the console offers the Profiler"
    );
    assert!(
        probe.press("ProfilerView_entities", 20),
        "whose rail offers Entities"
    );
    for _ in 0..40 {
        if probe.holds("EntitiesList") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        probe.step(2);
    }
    assert!(probe.holds("EntitiesList"), "the entity world arrived");
    let texts = probe.text_under("EntitiesList");
    let has = |needle: &str| texts.iter().any(|text| text.contains(needle));
    assert!(has("Cubes"), "the owner is listed: {texts:?}");
    assert!(
        has("2,500 entities") || has("2500 entities"),
        "with its count: {texts:?}"
    );
    assert!(
        has("Transform + Mesh + Velocity"),
        "the archetype: {texts:?}"
    );
    assert!(has("motion"), "the entity systems: {texts:?}");
    assert!(
        texts.len() < 100,
        "rows per owner, archetype and component, not per entity: {}",
        texts.len()
    );
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn network_panel_inspects_requests_and_sockets() {
    use asterune_game_core::providers::http_inspector::{event_record, op_record};
    use asterune_game_core::session::{
        HttpEvent, HttpEventKind, HttpOp, HttpRequestMessage, HttpResponse, SocketMessage,
        WebSocketOpenMessage,
    };
    let project = scratch_project("network-panel");
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    host.force_playtest_running(true);
    host.force_playtest_http(
        "Server",
        op_record(&HttpOp::Request(HttpRequestMessage {
            call_id: 1,
            method: "POST".into(),
            url: "https://scores.example/top".into(),
            body: Some("{\"score\":42}".into()),
            ..Default::default()
        })),
    );
    host.force_playtest_http(
        "Server",
        event_record(&HttpEvent::new(
            1,
            HttpEventKind::Answered(Ok(HttpResponse {
                status_code: 201,
                status_message: "Created".into(),
                headers: vec![("content-type".into(), "application/json".into())],
                body: "{\"rank\":3}".into(),
            })),
        )),
    );
    host.force_playtest_http(
        "Server",
        op_record(&HttpOp::Connect(WebSocketOpenMessage {
            call_id: 2,
            url: "wss://chat.example/room".into(),
            ..Default::default()
        })),
    );
    for event in [
        HttpEventKind::Opened {
            protocol: Some("chat".into()),
        },
        HttpEventKind::Message(SocketMessage::Text("welcome".into())),
    ] {
        host.force_playtest_http("Server", event_record(&HttpEvent::new(2, event)));
    }
    host.force_playtest_http(
        "Server",
        op_record(&HttpOp::Request(HttpRequestMessage {
            call_id: 3,
            method: "GET".into(),
            url: "https://down.example/".into(),
            ..Default::default()
        })),
    );
    host.force_playtest_http(
        "Server",
        event_record(&HttpEvent::new(
            3,
            HttpEventKind::Answered(Err("could not connect".into())),
        )),
    );
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let capture = asterune_env::CAPTURE.os().is_some();
    let mut probe = shell::probe(&config(), bridge, (1600, 900), 12, capture)
        .expect("mount the Studio interface");
    show_panel(&host, &mut probe, "Network");
    for _ in 0..40 {
        if probe.holds("NetworkList") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        probe.step(2);
    }
    assert!(probe.holds("NetworkList"), "the calls arrived");
    let list = probe.text_under("NetworkList").join(" | ");
    for needle in [
        "201",
        "POST",
        "https://scores.example/top",
        "WS",
        "wss://chat.example/room",
        "Failed",
    ] {
        assert!(list.contains(needle), "{needle} in {list}");
    }
    assert_eq!(probe.content("NetworkCount").as_deref(), Some("3 calls"));
    assert!(probe.press("NetworkCall_0", 6));
    assert!(
        probe.holds("NetworkDetail"),
        "the chosen call opens beside the list"
    );
    assert_eq!(
        probe.content("NetworkResponseBodyText").as_deref(),
        Some("{\"rank\":3}")
    );
    let detail = probe.text_under("NetworkDetail").join(" | ");
    assert!(
        detail.contains("201 Created") && detail.contains("{\"score\":42}"),
        "{detail}"
    );
    assert!(probe.press("NetworkCall_1", 6));
    let detail = probe.text_under("NetworkDetail").join(" | ");
    assert!(
        detail.contains("welcome") && detail.contains("chat"),
        "{detail}"
    );
    if let Some(dir) = asterune_env::CAPTURE.os() {
        for _ in 0..3 {
            probe.step(2);
            probe.capture();
        }
        if let Some(rgba) = probe.rgba.take() {
            let dir = std::path::PathBuf::from(dir);
            std::fs::create_dir_all(&dir).unwrap();
            image::RgbaImage::from_raw(1600, 900, rgba)
                .unwrap()
                .save(dir.join("network.png"))
                .unwrap();
        }
    }
    assert!(probe.set_text("NetworkFilterBox", "scores", 6));
    std::thread::sleep(std::time::Duration::from_millis(150));
    probe.step(4);
    assert_eq!(probe.content("NetworkCount").as_deref(), Some("1 of 3"));
    assert!(probe.press("NetworkClear", 6));
    std::thread::sleep(std::time::Duration::from_millis(300));
    probe.step(4);
    assert!(probe.holds("NetworkEmpty"), "cleared");
    assert!(probe.logs.is_empty(), "logged: {:?}", probe.logs);
}

#[test]
fn find_feature_searches_and_refreshes_typed_results() {
    super::tasks::run_feature_spec(include_str!("find_feature.astra"), "find_feature");
}

#[test]
fn problems_feature_selects_and_fixes_current_diagnostics() {
    super::tasks::run_feature_spec(include_str!("problems_feature.astra"), "problems_feature");
}

#[test]
fn output_feature_filters_and_clears_bounded_log() {
    super::tasks::run_feature_spec(include_str!("output_feature.astra"), "output_feature");
}

#[test]
#[ignore = "writes captures"]
fn find_capture() {
    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the Find captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("capture dir");
    let mut project = scratch_project("find-capture");
    let mut home = None;
    for (name, class, source) in [
        (
            "Combat",
            ClassId::ModuleScript,
            "local Combat = {}\n\nfunction Combat.damage(target, amount)\n\tlocal health = target.Health\n\ttarget.Health = math.max(health - amount, 0)\n\treturn target.Health\nend\n\nreturn Combat\n",
        ),
        (
            "Potions",
            ClassId::Script,
            "local HEAL = 25\n\nlocal function drink(player)\n\tplayer.Health += HEAL\n\tprint(\"Health is now\", player.Health)\nend\n",
        ),
        (
            "HealthBar",
            ClassId::Script,
            "local bar = script.Parent\nlocal player = Players.LocalPlayer\nbar.Size = UDim2.fromScale(player.Health / player.MaxHealth, 1)\n",
        ),
    ] {
        let id = project
            .document_mut()
            .insert_instance(class, home)
            .expect("insert a script");
        project
            .document_mut()
            .set_script_property(id, ScriptProperty::Source(source.to_owned()))
            .expect("give it a source");
        project.document_mut().rename(id, name).expect("name it");
        home = home.or(Some(id));
    }
    let _process = asterune_engine::GpuLease::acquire();
    let host = StudioHost::new(project);
    let bridge: Rc<dyn asterune_engine::HostBridge> = Rc::clone(&host) as _;
    let mut probe =
        shell::probe(&config(), bridge, (1600, 900), 120, true).expect("mount the Studio");
    let shoot = |probe: &mut ShellProbe, name: &str| {
        for _ in 0..4 {
            probe.step(3);
            probe.capture();
        }
        let rgba = probe.rgba.take().expect("a capture");
        image::RgbaImage::from_raw(1600, 900, rgba)
            .expect("rgba")
            .save(dir.join(name))
            .expect("save the capture");
    };
    show_panel(&host, &mut probe, "Find");
    let splitter = probe.rect("ConsoleSplitter").expect("the splitter");
    let at = (splitter[0] + splitter[2] / 2.0, splitter[1] + 1.0);
    probe.drag("ConsoleSplitter", at, (at.0, at.1 - 120.0), 10);
    shoot(&mut probe, "find-00-empty.png");
    let search = |probe: &mut ShellProbe, text: &str| {
        assert!(probe.set_text("FindBox", text, 2));
        std::thread::sleep(std::time::Duration::from_millis(250));
        probe.step(10);
    };
    search(&mut probe, "health");
    probe.unhover("FindBox", 5);
    shoot(&mut probe, "find-01-results.png");
    assert!(probe.press("FindSearchOption_caseSensitive", 10));
    assert!(probe.press("FindHit", 10), "open the first line");
    shoot(&mut probe, "find-02-opened.png");
    show_panel(&host, &mut probe, "Find");
    assert!(probe.press("FindSearchOption_regex", 10));
    search(&mut probe, "Health(");
    shoot(&mut probe, "find-03-invalid.png");
}
