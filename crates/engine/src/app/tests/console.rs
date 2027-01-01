use asterune_game_core::WorldRef;
use asterune_game_core::datamodel::RuntimeContext;
use asterune_game_core::instance::{ClassId, InstanceComponent, InstanceOrigin};
use asterune_game_core::{InputEvent, ScriptHost, World};
use glam::Vec3;

use crate::app::client_scripts::ensure_core_scripts;
use crate::app::core_ui::{CoreUi, SessionStatus};
use crate::render;

#[test]
fn console_logs_runs_completes_and_watches() {
    use asterune_game_core::instance::InstanceId;

    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    let quarry = world
        .borrow_mut()
        .spawn(asterune_game_core::world_api::Object::block());
    {
        let mut world = world.borrow_mut();
        let world_root = world.world_root_id();
        world.node_mut(quarry).unwrap().name = "Quarry".into();
        world.set_instance_parent(quarry, Some(world_root));
    }
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let screen = world
        .borrow()
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap();
    let host = ScriptHost::new_client(world.clone(), "console").unwrap();
    host.set_gui_viewport((1600, 900));
    let settle = |frames: u32| {
        for _ in 0..frames {
            host.step(1.0 / 60.0);
        }
        let core_errors: Vec<String> = host
            .drain_logs()
            .into_iter()
            .filter(|log| {
                log.level == asterune_game_core::ScriptLogLevel::Error
                    && !log.message.contains("World.Probe")
            })
            .map(|log| log.message)
            .collect();
        assert!(
            core_errors.is_empty(),
            "the console logged errors:\n{}",
            core_errors.join("\n")
        );
    };
    settle(20);

    let find = |name: &str| -> Option<InstanceId> {
        world
            .borrow()
            .instances()
            .find_first_child(screen, name, true)
    };
    let texts = |name: &str| -> Vec<String> {
        let world = world.borrow();
        world
            .instances()
            .descendants(screen)
            .into_iter()
            .filter_map(|id| {
                let node = world.node(id)?;
                if node.name != name {
                    return None;
                }
                match &node.component {
                    InstanceComponent::GuiObject(gui) => gui.text.as_ref().map(|t| t.text.clone()),
                    _ => None,
                }
            })
            .collect()
    };
    let type_line = |text: &str| {
        host.run_internal(
            &format!(
                "local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true)\n\
                 box:CaptureFocus()\n\
                 box.Text = {text:?}\nbox.CursorPosition = utf8.len(box.Text) + 1"
            ),
            "console-test",
        )
        .unwrap();
        settle(2);
    };

    host.run(
        "print('hello from the probe')\nwarn('careful')",
        "World.Probe",
    )
    .unwrap();
    host.run("error('boom')", "World.Probe").unwrap();
    settle(2);
    assert!(find("ConsoleSheet").is_none(), "it starts closed");

    let press_f9 = || {
        for state in [0u32, 2] {
            host.dispatch_input(InputEvent {
                input_type: 8,
                state,
                key_code: 290,
                position: Vec3::ZERO,
                delta: Vec3::ZERO,
            });
        }
    };
    press_f9();
    settle(4);
    assert!(find("ConsoleSheet").is_some(), "F9 opens it");
    let rows = texts("ConsoleRowText");
    assert!(
        rows.iter().any(|row| row == "hello from the probe")
            && rows.iter().any(|row| row == "careful")
            && rows.iter().any(|row| row.contains("boom")),
        "{rows:?}"
    );
    let sources = texts("ConsoleSource");
    assert!(
        sources.iter().any(|source| source == "Probe:1"),
        "a print says where it was: {sources:?}"
    );

    host.run_internal(
        "game:GetService('EngineUI'):FindFirstChild('ConsoleSearchBox', true).Text = 'careful'",
        "console-filter",
    )
    .unwrap();
    settle(2);
    assert_eq!(
        texts("ConsoleRowText"),
        vec!["careful".to_owned()],
        "typing in search filters the live log"
    );
    host.run_internal(
        "game:GetService('EngineUI'):FindFirstChild('ConsoleSearchBox', true).Text = ''",
        "console-filter-clear",
    )
    .unwrap();
    settle(2);

    type_line("1 + 1");
    host.note_core_text_key(console_input(&world), "Enter", false, false);
    settle(4);
    assert!(
        texts("ConsoleResult").iter().any(|result| result == "← 2"),
        "{:?}",
        texts("ConsoleResult")
    );
    assert_eq!(
        texts("ConsoleInput"),
        vec![String::new()],
        "the line empties"
    );

    type_line("world.Qu");
    assert!(
        texts("ConsoleCompletion").is_empty() || find("ConsoleCompletions").is_some(),
        "completions open as you type"
    );
    host.note_core_text_key(console_input(&world), "Tab", false, false);
    settle(3);
    assert_eq!(texts("ConsoleInput"), vec!["world.Quarry".to_owned()]);
    host.note_core_text_key(console_input(&world), "Enter", false, false);
    settle(4);
    assert!(
        texts("ConsoleResult")
            .iter()
            .any(|result| result == "← Object World.Quarry"),
        "{:?}",
        texts("ConsoleResult")
    );

    host.note_core_text_key(console_input(&world), "Up", false, false);
    settle(2);
    assert_eq!(texts("ConsoleInput"), vec!["world.Quarry".to_owned()]);
    host.note_core_text_key(console_input(&world), "Up", false, false);
    settle(2);
    assert_eq!(texts("ConsoleInput"), vec!["1 + 1".to_owned()]);

    type_line("nil + 1");
    host.note_core_text_key(console_input(&world), "Enter", false, false);
    settle(4);
    assert!(
        texts("ConsoleResult")
            .iter()
            .any(|result| result.contains("attempt to perform arithmetic")),
        "{:?}",
        texts("ConsoleResult")
    );

    type_line("watch 6 * 7");
    host.note_core_text_key(console_input(&world), "Enter", false, false);
    settle(30);
    let watch_text: Vec<String> = texts("text")
        .into_iter()
        .filter(|text| text.starts_with("6 * 7"))
        .collect();
    assert_eq!(watch_text, vec!["6 * 7 = 42".to_owned()]);

    type_line("123 + 456");
    let search = find("ConsoleSearchBox").unwrap();
    host.note_core_text_key(search, "Enter", false, false);
    settle(2);
    assert_eq!(
        texts("ConsoleInput"),
        vec!["123 + 456".to_owned()],
        "search keys run no code"
    );

    type_line("local x = 1");
    host.note_core_text_key(console_input(&world), "Enter", true, false);
    settle(2);
    assert_eq!(texts("ConsoleInput"), vec!["local x = 1\n".to_owned()]);

    type_line("return 'éx'");
    host.run_internal("local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true); box.CursorPosition = 10", "caret").unwrap();
    host.note_core_text_key(console_input(&world), "Enter", true, false);
    settle(2);
    assert_eq!(
        texts("ConsoleInput"),
        vec!["return 'é\nx'".to_owned()],
        "newlines use the Unicode caret"
    );

    press_f9();
    settle(2);
    assert!(find("ConsoleSheet").is_none(), "F9 closes it");
}

#[test]
#[ignore]
fn capture_console() {
    use crate::render::GuiRenderData;

    let Some(dir) = asterune_env::CAPTURE.os() else {
        eprintln!("set ASTERUNE_CAPTURE=<dir> to write the console captures");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    world
        .borrow_mut()
        .add_player_with_body(1, "rendives", Vec3::ZERO);
    for name in ["Quarry", "Quartz", "Lamp"] {
        let mut world = world.borrow_mut();
        let part = world.spawn(asterune_game_core::world_api::Object::block());
        let world_root = world.world_root_id();
        world.node_mut(part).unwrap().name = name.into();
        world.set_instance_parent(part, Some(world_root));
    }
    let ui = CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ui.sync(world.borrow_mut().instances_mut(), &SessionStatus::Playing);
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "console capture").unwrap();
    let viewport = (1600u32, 900u32);
    host.set_gui_viewport(viewport);
    let settle = |frames: u32| {
        for _ in 0..frames {
            host.step(1.0 / 60.0);
        }
    };
    settle(30);
    host.run(
        "print('Round 3 starting with', 6, 'players')\n\
         for i = 1, 4 do print('spawned wave') end\n\
         warn('Lamp has no PointLight; using the default')\n\
         print({ score = 120, team = 'Red', kills = { 3, 1 } })\n\
         local function door() local x = nil; return x.Open end\n\
         task.defer(door)",
        "World.GameLoop",
    )
    .unwrap();
    settle(4);
    host.request_console(Some(true));
    settle(4);
    let type_line = |text: &str| {
        host.run_internal(
            &format!(
                "for _, item in game:GetService('EngineUI'):GetDescendants() do\n\
                     if item.Name == 'ConsoleInput' then item:CaptureFocus(); item.Text = {text:?}; item.CursorPosition = utf8.len(item.Text) + 1 end\n\
                 end"
            ),
            "console-capture",
        )
        .unwrap();
        settle(2);
    };
    for line in [
        "world.Quarry:GetComponent(Geometry).Size * 2",
        "{ alive = true, wave = 4, spawns = world:GetChildren() }",
        "watch world.CurrentCamera.FieldOfView",
        "watch #world:GetChildren()",
    ] {
        type_line(line);
        host.note_core_text_key(console_input(&world), "Enter", false, false);
        settle(6);
    }
    settle(20);
    type_line("local total = 0");
    host.note_core_text_key(console_input(&world), "Enter", true, false);
    settle(2);
    type_line(
        "local total = 0\nfor _, part in world:GetChildren() do total += 1 end\nreturn total",
    );
    host.note_core_text_key(console_input(&world), "Enter", false, false);
    settle(6);
    type_line("world.Qua");
    host.note_core_text_key(console_input(&world), "Tab", false, false);
    settle(3);

    let capture = |name: &str| {
        let data = {
            let world = world.borrow();
            GuiRenderData::from_arena_with_interaction_and_caret(
                world.instances(),
                (viewport.0, viewport.1),
                (0.0, 0.0, 0.0, 0.0),
                None,
                None,
                None,
                true,
            )
        };
        let Some(pixels) =
            render::render_gui_to_rgba(&data, (viewport.0, viewport.1), [0.16, 0.20, 0.28, 1.0])
        else {
            eprintln!("no GPU adapter; skipping {name}");
            return;
        };
        let image = image::RgbaImage::from_raw(viewport.0, viewport.1, pixels).expect("rgba");
        let path = dir.join(name);
        image.save(&path).expect("save png");
        eprintln!("wrote {}", path.display());
    };
    std::fs::create_dir_all(&dir).expect("capture dir");
    capture("console.png");

    host.run_internal(
        "for _, item in game:GetService('EngineUI'):GetDescendants() do\n\
             if item.Name == 'ConsoleLog' then item.CanvasPosition = Vector2.new(0, 0) end\n\
         end",
        "console-capture",
    )
    .unwrap();
    settle(3);
    let error_row = {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        world
            .instances()
            .descendants(engine_ui)
            .into_iter()
            .find(|id| {
                world.node(*id).is_some_and(|node| {
                    node.name == "ConsoleRowText"
                        && matches!(&node.component, InstanceComponent::GuiObject(gui)
                            if gui.text.as_ref().is_some_and(|text| text.text.contains("index nil")))
                })
            })
            .and_then(|id| world.instances().get(id).and_then(|node| node.parent))
    };
    if let Some(row) = error_row {
        host.fire_gui_signal(row, "Activated");
    }
    settle(3);
    capture("console-log.png");
}

#[test]
fn solo_console_runs_as_either_side() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new(world.clone(), "solo console").unwrap();
    host.allow_local_scripts();
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    host.run_internal(
        r#"
assert(AstConsole.context() == "solo")
local ok, server = AstConsole.peek("game:GetService('Network').IsServer", "server")
assert(ok and server == true, "the server side is the server")
local ok, client = AstConsole.peek("game:GetService('Network').IsClient", "client")
assert(ok and client == true, "and the client side the client")
local waited, why = AstConsole.peek("task.wait(1)")
assert(not waited and string.find(why, "waits"), why)
"#,
        "solo-console",
    )
    .unwrap();
    for _ in 0..2 {
        host.step(1.0 / 60.0);
    }
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn console_client(
    access: asterune_game_core::ConsoleAccess,
    before: impl FnOnce(&mut World),
) -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    CoreUi::install(&mut world.borrow_mut().data_model, false).unwrap();
    before(&mut world.borrow_mut());
    ensure_core_scripts(&mut world.borrow_mut(), InstanceOrigin::EngineDefault);
    let host = ScriptHost::new_client(world.clone(), "console access").unwrap();
    host.set_console_access(access);
    host.set_gui_viewport((1600, 900));
    (world, host)
}

fn under_engine_ui(world: &WorldRef, name: &str) -> bool {
    let world = world.borrow();
    let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
    world
        .instances()
        .find_first_child(engine_ui, name, true)
        .is_some()
}

fn press_f9(host: &ScriptHost) {
    for state in [0u32, 2] {
        host.dispatch_input(InputEvent {
            input_type: 8,
            state,
            key_code: 290,
            position: Vec3::ZERO,
            delta: Vec3::ZERO,
        });
    }
}

#[test]
fn log_only_console_disables_execution() {
    use asterune_game_core::ConsoleAccess;

    let (world, host) = console_client(ConsoleAccess::Log, |_| {});
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    host.run("print('for the players')", "World.Probe").unwrap();
    press_f9(&host);
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    assert!(under_engine_ui(&world, "ConsoleSheet"), "F9 opens the log");
    assert!(under_engine_ui(&world, "ConsoleRowText"));
    assert!(
        !under_engine_ui(&world, "ConsoleInput"),
        "with no line to run code on"
    );
    host.run_internal(
        r#"
assert(AstConsole.access() == "log")
assert(not pcall(AstConsole.evaluate, "1 + 1"), "a log-only console runs nothing")
assert(not pcall(AstConsole.peek, "world"), "nor looks at anything")
"#,
        "log-only",
    )
    .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn off_console_never_opens() {
    let (world, host) = console_client(asterune_game_core::ConsoleAccess::Off, |_| {});
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    press_f9(&host);
    host.request_console(Some(true));
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    assert!(!under_engine_ui(&world, "ConsoleSheet"));
}

#[test]
fn engine_console_takes_priority_over_place() {
    use asterune_game_core::instance::{InstanceOrigin, ScriptComponent};

    let (world, host) = console_client(asterune_game_core::ConsoleAccess::Full, |world| {
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let folder =
            world
                .instances_mut()
                .allocate(ClassId::Folder, "CoreScripts", InstanceComponent::None);
        world
            .instances_mut()
            .set_parent(folder, Some(engine_ui))
            .unwrap();
        let impostor = world.instances_mut().allocate(
            ClassId::ModuleScript,
            "ConsoleController",
            InstanceComponent::Script(ScriptComponent {
                source: "return { start = function() error('not the engine''s console') end }"
                    .into(),
                disabled: false,
                ..Default::default()
            }),
        );
        world
            .instances_mut()
            .set_parent(impostor, Some(folder))
            .unwrap();
    });
    {
        let world = world.borrow();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let controller = world
            .instances()
            .find_first_child(engine_ui, "ConsoleController", true)
            .unwrap();
        assert_eq!(
            world.instances().origin(controller),
            InstanceOrigin::ToolTrusted,
            "the engine's console replaced the place's"
        );
    }
    for _ in 0..10 {
        host.step(1.0 / 60.0);
    }
    press_f9(&host);
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
    assert!(under_engine_ui(&world, "ConsoleSheet"));
    assert!(
        crate::core_scripts::defaults()
            .iter()
            .all(|row| !row.id.contains("console")),
        "and it is not among the core scripts a place may override"
    );

    host.run_game_core("AstConsole.evaluate('1')", "core-override")
        .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("engine's own console")),
        "{errors:?}"
    );
}

fn console_input(world: &WorldRef) -> asterune_game_core::instance::InstanceId {
    let world = world.borrow();
    let core = world.data_model.get_service(ClassId::EngineUI).unwrap();
    world
        .instances()
        .find_first_child(core, "ConsoleInput", true)
        .unwrap()
}

#[test]
fn console_inspection_bounds_tables_and_avoids_metamethods() {
    let (_, host) = console_client(asterune_game_core::ConsoleAccess::Full, |_| {});
    let chunk = format!("World.{}", "LongScriptName".repeat(8));
    host.run("print('from a long source name')", &chunk)
        .unwrap();
    host.run_internal(
        r#"
local modules = game:GetService('EngineUI'):FindFirstChild('ConsoleController', true)
local Format = require(modules:WaitForChild('ConsoleFormat'))
local called = false
local cyclic = setmetatable({}, {
    __iter = function() called = true; error('do not iterate') end,
    __len = function() called = true; error('do not measure') end,
    __tostring = function() called = true; error('do not stringify') end,
})
cyclic[cyclic] = cyclic
local text = Format.value(cyclic)
assert(string.find(text, 'cycle'), text)
assert(not called, 'formatting must not call table metamethods')
local large = Format.value(table.create(10000, 1))
assert(#large < 300 and string.find(large, 'more'), large)
assert(Format.value({1, 2, 3}) == '{ 1, 2, 3 }')
assert(utf8.len(Format.value(string.rep('€', 150))) ~= nil, 'truncating strings keeps UTF-8 valid')
assert(utf8.len(Format.truncate(string.rep('€', 31), 91)) ~= nil)
assert(utf8.len(Format.value(string.rep(string.char(255), 410))) ~= nil, 'binary strings display as escapes')
local many = Format.values(table.create(1000, string.rep('€', 150)), 1000)
assert(#many < 16400 and utf8.len(many) ~= nil, 'long result lists stay bounded and valid UTF-8')
local destroyed = Object.block()
destroyed:Destroy()
assert(type(Format.value(destroyed)) == 'string', 'destroyed instances can still be displayed')
local entries = AstConsole.entries()
assert(entries[1].source == 'World.' .. string.rep('LongScriptName', 8), 'source links keep the full chunk name')
"#,
        "console-inspection",
    )
    .unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn console_keyboard_keeps_focus_caret_and_drafts() {
    use crate::gui_host::{GuiFrame, GuiRouter, TextModifiers};
    use winit::keyboard::{KeyCode, PhysicalKey};

    let (world, host) = console_client(asterune_game_core::ConsoleAccess::Full, |_| {});
    let settle = || {
        for _ in 0..4 {
            host.step(1.0 / 60.0);
        }
        let errors: Vec<_> = host
            .drain_logs()
            .into_iter()
            .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
            .collect();
        assert!(errors.is_empty(), "{errors:?}");
    };
    settle();
    host.request_console(Some(true));
    settle();
    let mut router = GuiRouter::default();
    let frame = GuiFrame {
        world: &world,
        script: Some(&host),
        viewport: (1600, 900),
        inset: (0.0, 0.0, 0.0, 0.0),
        window: None,
        cursor_locked: false,
        clipboard: None,
    };
    router.service_focus_requests(&frame);
    let input = console_input(&world);
    assert_eq!(router.focused_text_box(), Some(input));
    let run = |code| host.run_internal(code, "console-keyboard").unwrap();
    run(
        "local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true); box.Text = \"return 'éx'\"",
    );
    settle();
    run(
        "local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true); box.CursorPosition = 10",
    );
    assert!(router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::Enter),
        None,
        true,
        TextModifiers {
            shift: true,
            control: false,
            alt: false,
        },
        &mut |_| false,
    ));
    assert_eq!(
        router.focused_text_box(),
        Some(input),
        "Enter leaves focus alone"
    );
    settle();
    router.service_focus_requests(&frame);
    run(r#"
local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true)
assert(box.Text == "return 'é\nx'", box.Text)
assert(box.CursorPosition == 11, box.CursorPosition)
box.Text = "return 'é'"
box.CursorPosition = utf8.len(box.Text) + 1
"#);
    settle();
    router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::Enter),
        None,
        true,
        TextModifiers::default(),
        &mut |_| false,
    );
    settle();
    run(r#"
local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true)
assert(box.Text == '', box.Text)
box.Text = '-- é draft'
"#);
    settle();
    router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::ArrowUp),
        None,
        true,
        TextModifiers::default(),
        &mut |_| false,
    );
    settle();
    run(r#"
local box = game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true)
assert(box.Text == "return 'é'", box.Text)
assert(box.CursorPosition == utf8.len(box.Text) + 1, box.CursorPosition)
"#);
    router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::ArrowDown),
        None,
        true,
        TextModifiers::default(),
        &mut |_| false,
    );
    settle();
    host.request_console(Some(false));
    settle();
    host.request_console(Some(true));
    settle();
    run(r#"
local core = game:GetService('EngineUI')
local box = core:FindFirstChild('ConsoleInput', true)
assert(box.Text == '-- é draft', box.Text)
assert(table.find(AstConsole.globals(), 'world'), 'world is a visible global')
local complete = require(core:FindFirstChild('ConsoleComplete', true))
assert(complete.complete('wor', {}, 'client'), 'global names can be completed')
"#);
    router.service_focus_requests(&frame);
    router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::KeyA),
        None,
        true,
        TextModifiers {
            control: true,
            shift: false,
            alt: false,
        },
        &mut |_| false,
    );
    router.process_keyboard(
        &frame,
        PhysicalKey::Code(KeyCode::KeyW),
        Some("wor"),
        true,
        TextModifiers::default(),
        &mut |_| false,
    );
    settle();
    run(r#"
local core = game:GetService('EngineUI')
local box = core:FindFirstChild('ConsoleInput', true)
assert(box.Text == 'wor', 'typed: ' .. box.Text)
assert(box.CursorPosition == 4, 'caret: ' .. tostring(box.CursorPosition))
"#);
    settle();
    let completion = world
        .borrow()
        .instances()
        .find_first_child(
            world
                .borrow()
                .data_model
                .get_service(ClassId::EngineUI)
                .unwrap(),
            "ConsoleCompletion",
            true,
        )
        .expect("a completion to click");
    host.fire_gui_signal(completion, "Activated");
    settle();
    run("assert(game:GetService('EngineUI'):FindFirstChild('ConsoleInput', true).Text == 'world')");
    settle();
}

#[test]
fn console_polling_handles_eviction_and_clear() {
    let (_, host) = console_client(asterune_game_core::ConsoleAccess::Full, |_| {});
    host.run_internal(
        r#"
for i = 1, 2005 do AstConsole.note('info', tostring(i)) end
local entries, latest = AstConsole.entries()
assert(#entries == 2000 and entries[1].text == '6')
assert(#AstConsole.entries(latest) == 0)
local tail = AstConsole.entries(latest - 2)
assert(#tail == 2 and tail[1].text == '2004' and tail[2].text == '2005')
AstConsole.clear()
assert(#AstConsole.entries() == 0)
AstConsole.note('info', 'after clear')
local fresh = AstConsole.entries(latest)
assert(#fresh == 1 and fresh[1].text == 'after clear' and fresh[1].id > latest)
if AstDev then
    local tools = AstDev.devTools()
    assert(AstDev.devTools(tools.revision) == nil, 'unchanged state needs no new table')
end
"#,
        "console-polling",
    )
    .unwrap();
    let errors: Vec<_> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == asterune_game_core::ScriptLogLevel::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}
