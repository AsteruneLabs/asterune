use std::path::PathBuf;
use std::sync::Arc;

use super::{assert_no_script_errors, run_checked};
use crate::WorldRef;
use crate::capabilities::{Capabilities, Capability, ShippedScripts, script_hash};
use crate::instance::{ClassId, InstanceComponent, InstanceOrigin, ScriptComponent};
use crate::providers::system::SystemCall;
use crate::providers::{MemoryFiles, Providers, ScriptedSystem, Side};
use crate::reflection::Variant;
use crate::scripting::host::setup::ScriptHost;
use crate::world::{WindowRequest, World};

fn host_with(files: MemoryFiles, machine: ScriptedSystem) -> (WorldRef, ScriptHost) {
    let mut world = World::new();
    world.use_system_providers(Arc::new(files), Arc::new(machine));
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Files").unwrap();
    (world, host)
}

fn settle(host: &ScriptHost) {
    let mut providers = Providers::none();
    for _ in 0..40 {
        {
            let mut world = host.ctx.world.borrow_mut();
            world.finish_system_jobs();
        }
        host.settle_service_requests(&mut providers, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
}

#[track_caller]
fn attribute(world: &WorldRef, name: &str) -> String {
    let world = world.borrow();
    let node = world.node(world.world_root_id()).unwrap();
    match node.attributes.get(name) {
        Some(Variant::String(text)) => text.clone(),
        other => panic!("{name} was not recorded: {other:?}"),
    }
}

fn add_server_script(world: &WorldRef, source: &str) {
    let mut world = world.borrow_mut();
    let server = world.data_model.get_service(ClassId::Server).unwrap();
    let id = world.instances_mut().allocate(
        ClassId::Script,
        "Probe",
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(server)).unwrap();
}

#[test]
fn saves_write_read_list_from_astra() {
    let files = MemoryFiles::new();
    let (_, host) = host_with(files.clone(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local Files = game:GetService("Files")
        Files.Saves:Write("slots/1.json", "first")
        Files.Saves:Append("slots/1.json", "+more")
        assert(Files.Saves:Read("slots/1.json") == "first+more")
        local slot = Files.Saves / "slots" / "1.json"
        assert(slot.Name == "1.json" and slot.Path == "Saves/slots/1.json")
        assert(slot:Read() == "first+more")
        assert(slot.Parent.Path == "Saves/slots")
        local listed = Files.Saves:List("slots")
        assert(#listed == 1 and listed[1].Name == "1.json" and listed[1].Size == 10)
        assert(Files.Saves:Exists("slots/1.json") and Files.Saves:IsFolder("slots"))
        assert(not Files.Saves:Exists("slots/2.json"))
        Files.Saves:Move("slots/1.json", "slots/2.json")
        assert(Files.Saves:Remove("slots/1.json") == false)
        "#,
        "saves",
    );
    assert_eq!(files.get("Saves/slots/2.json").unwrap(), b"first+more");
    assert!(files.get("Saves/slots/1.json").is_none());
}

#[test]
fn saves_json_round_trips() {
    let files = MemoryFiles::new();
    let (_, host) = host_with(files.clone(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local Saves = game:GetService("Files").Saves
        Saves:WriteJson("profile.json", { level = 3, name = "Ada" })
        local back = Saves:ReadJson("profile.json")
        assert(back.level == 3 and back.name == "Ada")
        "#,
        "json",
    );
    let written: serde_json::Value =
        serde_json::from_slice(&files.get("Saves/profile.json").unwrap()).unwrap();
    assert_eq!(written, serde_json::json!({ "level": 3, "name": "Ada" }));
}

#[test]
fn path_leaving_root_refused() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local ok, err = pcall(function()
            return game:GetService("Files").Saves:Read("../../etc/passwd")
        end)
        world:SetAttribute("err", if ok then "read" else tostring(err))
        "#,
        "escape",
    );
    assert!(
        attribute(&world, "err").contains("leaves"),
        "{}",
        attribute(&world, "err")
    );
}

#[test]
fn saves_refused_without_capability() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    world.borrow_mut().set_capabilities(
        Capabilities::default().without(Capability::Saves),
        ShippedScripts::All,
    );
    run_checked(
        &host,
        r#"
        local ok, err = pcall(function()
            game:GetService("Files").Saves:Write("a.txt", "x")
        end)
        world:SetAttribute("err", if ok then "wrote" else tostring(err))
        "#,
        "no-saves",
    );
    assert!(
        attribute(&world, "err").contains(
            "FilePath:Write: the game does not allow Saves (Project Settings → Capabilities)"
        ),
        "{}",
        attribute(&world, "err")
    );
}

#[test]
fn game_core_skips_capabilities() {
    let files = MemoryFiles::new();
    let (world, host) = host_with(files.clone(), ScriptedSystem::new());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::none(), ShippedScripts::All);
    host.run_game_core(
        r#"game:GetService("Files").Saves:Write("core.txt", "x")"#,
        "core",
    )
    .unwrap();
    assert_no_script_errors(&host, "core");
    assert_eq!(files.get("Saves/core.txt").unwrap(), b"x");
}

#[test]
fn read_async_resumes_with_contents() {
    let files = MemoryFiles::new().with("Saves/big.bin", "contents");
    let (world, host) = host_with(files, ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        task.spawn(function()
            local Saves = game:GetService("Files").Saves
            local text = Saves:ReadAsync("big.bin")
            Saves:WriteAsync("copy.bin", text)
            local listed = Saves:ListAsync()
            world:SetAttribute("got", text .. ":" .. #listed)
            local ok, err = pcall(function() return Saves:ReadAsync("missing.bin") end)
            world:SetAttribute("missing", if ok then "read" else tostring(err))
        end)
        "#,
        "async",
    );
    settle(&host);
    assert_eq!(attribute(&world, "got"), "contents:2");
    assert!(
        attribute(&world, "missing").contains("missing.bin"),
        "{}",
        attribute(&world, "missing")
    );
}

#[test]
fn file_handle_reads_lines_and_seeks() {
    let files = MemoryFiles::new().with("Saves/log.txt", "one\r\ntwo\nthree");
    let (world, host) = host_with(files, ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local file = game:GetService("Files").Saves:Open("log.txt")
        local lines = {}
        for line in file:Lines() do
            table.insert(lines, line)
        end
        file:Seek(5)
        local rest = file:Read(3)
        assert(file:Read() == "\nthree" and file:Read(1) == nil)
        file:Close()
        world:SetAttribute("lines", table.concat(lines, ",") .. "|" .. rest)
        local writer = game:GetService("Files").Saves:Open("out.txt", "w")
        writer:Write("abc")
        writer:Close()
        assert(game:GetService("Files").Saves:Read("out.txt") == "abc")
        "#,
        "handle",
    );
    assert_eq!(attribute(&world, "lines"), "one,two,three|two");
}

#[test]
fn server_sent_script_refused_shipped_tier() {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    world.borrow_mut().set_capabilities(
        Capabilities::default(),
        ShippedScripts::Hashes(Arc::new(Default::default())),
    );
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(function()
            return game:GetService("Files").Home:Read("notes.txt")
        end)
        world:SetAttribute("home", if ok then err else tostring(err))
        local saved = pcall(function()
            game:GetService("Files").Saves:Write("fine.txt", "x")
        end)
        world:SetAttribute("saves", tostring(saved))
        "#,
    );
    host.step(1.0 / 60.0);
    let home = attribute(&world, "home");
    assert!(home.contains("is not code the game shipped"), "{home}");
    assert_eq!(attribute(&world, "saves"), "true", "game tier stays open");
}

fn interface_script_reads_home(
    origin: InstanceOrigin,
    capabilities: Capabilities,
    shipped: ShippedScripts,
) -> String {
    let read = r#"game:GetService("Files").Home:Read("notes.txt")"#;
    interface_script_answer(origin, capabilities, shipped, read)
}

fn interface_script_answer(
    origin: InstanceOrigin,
    capabilities: Capabilities,
    shipped: ShippedScripts,
    call: &str,
) -> String {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    host.allow_local_scripts();
    {
        let mut world = world.borrow_mut();
        world.set_capabilities(capabilities, shipped);
        let interface = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let instances = world.instances_mut();
        let id = instances.allocate(
            ClassId::Script,
            "Overlay",
            InstanceComponent::Script(ScriptComponent {
                source: format!(
                    r#"
                    local ok, result = pcall(function()
                        return {call}
                    end)
                    world:SetAttribute("home", if ok then result else tostring(result))
                    "#
                ),
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        instances.set_origin(id, origin).unwrap();
        instances.set_parent(id, Some(interface)).unwrap();
    }
    host.step(1.0 / 60.0);
    attribute(&world, "home")
}

#[test]
fn authored_interface_script_refused_missing_capability() {
    let home = interface_script_reads_home(
        InstanceOrigin::Authored,
        Capabilities::none(),
        ShippedScripts::All,
    );
    assert!(home.contains("does not allow RawFiles"), "{home}");
}

#[test]
fn scriptless_interface_coroutine_lacks_engine_privileges() {
    let read = "game:GetService(\"Files\").Home:Read(\"notes.txt\")";
    let bare = "coroutine.wrap(game:GetService(\"Files\").Home.Read)(game:GetService(\"Files\").Home, \"notes.txt\")";
    for (capabilities, shipped) in [
        (Capabilities::none(), ShippedScripts::All),
        (Capabilities::all(), ShippedScripts::hashes([])),
    ] {
        for call in [read, bare] {
            let home = interface_script_answer(
                InstanceOrigin::Authored,
                capabilities.clone(),
                shipped.clone(),
                call,
            );
            assert!(home.contains("Files"), "{call}: {home}");
        }
    }
}

#[test]
fn script_name_cannot_override_identity() {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::all(), ShippedScripts::Untrusted);
    for (index, name) in ["a\0b", "", "=", "@", "[C]", "\n"].iter().enumerate() {
        let mut world = world.borrow_mut();
        let server = world.data_model.get_service(ClassId::Server).unwrap();
        let instances = world.instances_mut();
        let id = instances.allocate(
            ClassId::Script,
            *name,
            InstanceComponent::Script(ScriptComponent {
                source: format!(
                    r#"
                    local ok, said = pcall(function()
                        return game:GetService("Files").Home:Read("notes.txt")
                    end)
                    world:SetAttribute("home{index}", if ok then said else tostring(said))
                    "#
                ),
                ..Default::default()
            }),
        );
        instances.set_parent(id, Some(server)).unwrap();
    }
    host.step(1.0 / 60.0);
    let world = world.borrow();
    let attributes = &world.node(world.world_root_id()).unwrap().attributes;
    for index in 0..6 {
        let said = attributes.get(&format!("home{index}"));
        assert!(
            !matches!(said, Some(Variant::String(text)) if text == "secret"),
            "{index}"
        );
    }
}

#[test]
fn untrusted_host_chunk_refused_shipped_tier() {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::all(), ShippedScripts::Untrusted);
    let source = r#"
        local ok, said = pcall(function()
            return game:GetService("Files").Home:Read("notes.txt")
        end)
        world:SetAttribute("home", if ok then said else tostring(said))
    "#;
    run_checked(&host, source, "Server.Main");
    let home = attribute(&world, "home");
    assert!(home.contains("Trust this project"), "{home}");
}

#[test]
fn unshipped_interface_script_refused_shipped_tier() {
    let home = interface_script_reads_home(
        InstanceOrigin::Authored,
        Capabilities::all(),
        ShippedScripts::hashes([]),
    );
    assert!(home.contains("is not code the game shipped"), "{home}");
}

#[test]
fn engine_interface_script_needs_no_capability() {
    let home = interface_script_reads_home(
        InstanceOrigin::EngineDefault,
        Capabilities::none(),
        ShippedScripts::hashes([]),
    );
    assert_eq!(home, "secret");
}

#[test]
fn untrusted_project_refused_shipped_tier() {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::all(), ShippedScripts::Untrusted);
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(function()
            return game:GetService("Files").Home:Read("notes.txt")
        end)
        world:SetAttribute("home", if ok then err else tostring(err))
        local saved = pcall(function()
            game:GetService("Files").Saves:Write("fine.txt", "x")
        end)
        world:SetAttribute("saves", tostring(saved))
        "#,
    );
    host.step(1.0 / 60.0);
    let home = attribute(&world, "home");
    assert!(home.contains("Trust this project"), "{home}");
    assert_eq!(attribute(&world, "saves"), "true", "game tier stays open");
}

#[test]
fn shipped_script_allowed_shipped_tier() {
    let files = MemoryFiles::new().with("Home/notes.txt", "secret");
    let (world, host) = host_with(files, ScriptedSystem::new());
    let source = r#"
        local ok, err = pcall(function()
            return game:GetService("Files").Home:Read("notes.txt")
        end)
        world:SetAttribute("home", if ok then err else tostring(err))
    "#;
    let hashes = [script_hash(source.as_bytes())].into_iter().collect();
    world.borrow_mut().set_capabilities(
        Capabilities::default(),
        ShippedScripts::Hashes(Arc::new(hashes)),
    );
    add_server_script(&world, source);
    host.step(1.0 / 60.0);
    assert_eq!(attribute(&world, "home"), "secret");
}

#[test]
fn absolute_path_needs_raw_files() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    world.borrow_mut().set_capabilities(
        Capabilities::default().without(Capability::RawFiles),
        ShippedScripts::All,
    );
    run_checked(
        &host,
        r#"
        local ok, err = pcall(function()
            return game:GetService("Files"):Path("/etc/hostname"):Read()
        end)
        world:SetAttribute("err", if ok then "read" else tostring(err))
        "#,
        "absolute",
    );
    assert!(
        attribute(&world, "err").contains("does not allow RawFiles"),
        "{}",
        attribute(&world, "err")
    );
}

#[test]
fn picked_file_readable_without_raw_files() {
    let picked = PathBuf::from("/home/someone/level.lvl");
    let files = MemoryFiles::new().with(&picked.display().to_string(), "LEVEL");
    let machine = ScriptedSystem::new().picking(vec![picked]);
    let (world, host) = host_with(files, machine.clone());
    world.borrow_mut().set_capabilities(
        Capabilities::default().without(Capability::RawFiles),
        ShippedScripts::All,
    );
    run_checked(
        &host,
        r#"
        task.spawn(function()
            local chosen = game:GetService("Files"):PickOpenAsync({ Filters = { "Levels|*.lvl" } })
            world:SetAttribute("picked", chosen[1].Name .. "=" .. chosen[1]:Read())
            world:SetAttribute("parent", tostring(chosen[1].Parent))
        end)
        "#,
        "pick",
    );
    settle(&host);
    assert_eq!(attribute(&world, "picked"), "level.lvl=LEVEL");
    assert_eq!(
        attribute(&world, "parent"),
        "nil",
        "a picked file's folder is not granted"
    );
    let calls = machine.calls();
    let [SystemCall::PickOpen(request)] = calls.as_slice() else {
        panic!("one pick: {calls:?}");
    };
    assert_eq!(request.filters[0].extensions, ["lvl"]);
}

#[test]
fn os_clipboard_quit_and_process() {
    let machine = ScriptedSystem::new()
        .with_clipboard("pasted")
        .running(0, "hello\n");
    let (world, host) = host_with(MemoryFiles::new(), machine.clone());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::all(), ShippedScripts::All);
    run_checked(
        &host,
        r#"
        local OS = game:GetService("OS")
        OS:SetClipboard("copied")
        task.spawn(function()
            local pasted = OS:GetClipboardAsync()
            local result = OS:RunAsync("echo", { "hello" })
            world:SetAttribute("os", pasted .. "|" .. result.Stdout .. "|" .. tostring(result.Success))
            OS:Quit()
        end)
        "#,
        "os",
    );
    settle(&host);
    assert_eq!(
        attribute(&world, "os"),
        "copied|hello\n|true",
        "the game's own copy is read back"
    );
    assert_eq!(machine.clipboard_text(), "copied");
    assert!(world.borrow().quit_requested());
}

#[test]
fn clipboard_read_refused_by_default() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local ok, err = pcall(function() return game:GetService("OS"):GetClipboardAsync() end)
        world:SetAttribute("err", if ok then "read" else tostring(err))
        "#,
        "clipboard",
    );
    assert!(
        attribute(&world, "err").contains("does not allow ClipboardRead"),
        "{}",
        attribute(&world, "err")
    );
}

#[test]
fn window_writes_queue_requests() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        local Window = game:GetService("Window")
        Window.Title = "My Game"
        Window.WindowMode = Enum.WindowMode.Borderless
        Window.Size = Vector2.new(1280, 720)
        assert(Window.Title == "My Game" and Window.WindowMode == Enum.WindowMode.Borderless)
        assert(Window.Size == Vector2.new(1280, 720))
        "#,
        "window",
    );
    assert_eq!(
        world.borrow_mut().drain_window_requests(),
        [
            WindowRequest::Title("My Game".into()),
            WindowRequest::Mode(crate::world_api::WindowMode::Borderless),
            WindowRequest::Size([1280, 720]),
        ]
    );
}

#[test]
fn window_write_refused_without_capability() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    world
        .borrow_mut()
        .set_capabilities(Capabilities::none(), ShippedScripts::All);
    run_checked(
        &host,
        r#"
        local ok, err = pcall(function() game:GetService("Window").Title = "x" end)
        world:SetAttribute("err", if ok then "set" else tostring(err))
        "#,
        "window-refused",
    );
    assert!(
        attribute(&world, "err").contains("Window.Title: the game does not allow Window"),
        "{}",
        attribute(&world, "err")
    );
    assert!(world.borrow_mut().drain_window_requests().is_empty());
}

#[test]
fn close_handler_keeps_window_open() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        game:GetService("Window").CloseRequested:Connect(function()
            world:SetAttribute("asked", "yes")
        end)
        "#,
        "close",
    );
    settle(&host);
    assert!(
        !world.borrow_mut().window_close_requested(),
        "a listener holds the close"
    );
    settle(&host);
    assert_eq!(attribute(&world, "asked"), "yes");
    assert!(
        world.borrow().window_state().close_asked_at.is_none(),
        "the handler answered"
    );
    assert!(!world.borrow().quit_requested());
}

#[test]
fn quit_runs_close_handlers_then_quits() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        game:GetService("Window").CloseRequested:Connect(function()
            world:SetAttribute("saved", "yes")
        end)
        "#,
        "quit-close",
    );
    settle(&host);
    run_checked(&host, r#"game:GetService("OS"):Quit()"#, "quit");
    assert!(
        !world.borrow().quit_requested(),
        "the handler hears it first"
    );
    settle(&host);
    assert_eq!(attribute(&world, "saved"), "yes");
    assert!(world.borrow().quit_requested(), "a quit is not kept open");
}

#[test]
fn erroring_close_handler_quits() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        game:GetService("Window").CloseRequested:Connect(function()
            error("broken")
        end)
        "#,
        "close-error",
    );
    settle(&host);
    assert!(!world.borrow_mut().window_close_requested());
    settle(&host);
    host.drain_logs();
    assert!(world.borrow().quit_requested());
}

#[test]
fn window_resized_fires_signal() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    run_checked(
        &host,
        r#"
        game:GetService("Window").Resized:Connect(function(size)
            world:SetAttribute("size", tostring(size.X) .. "x" .. tostring(size.Y))
        end)
        "#,
        "resized",
    );
    world.borrow_mut().window_resized([640, 480], 1.0);
    settle(&host);
    assert_eq!(attribute(&world, "size"), "640x480");
}

#[test]
fn file_watch_fires_on_write() {
    let (world, host) = host_with(MemoryFiles::new(), ScriptedSystem::new());
    let clock = crate::providers::FixedClock::at(100.0);
    world.borrow_mut().use_time_and_entropy(
        Arc::new(clock.clone()),
        Arc::new(crate::providers::FixedEntropy::new(1)),
    );
    run_checked(
        &host,
        r#"
        local Saves = game:GetService("Files").Saves
        _G.watch = Saves:Watch("config.json", function(path, exists)
            world:SetAttribute("changed", path .. ":" .. tostring(exists))
        end)
        Saves:Write("config.json", "{}")
        "#,
        "watch",
    );
    for _ in 0..3 {
        clock.advance(1.0);
        settle(&host);
    }
    assert_eq!(attribute(&world, "changed"), "Saves/config.json:true");
}

fn run_client_script(world: &WorldRef, host: &ScriptHost, source: &str) {
    run_checked(
        host,
        r#"game:GetService("Http").HttpEnabled = true"#,
        "http-on",
    );
    {
        let mut w = world.borrow_mut();
        let client = w.data_model.get_service(ClassId::Client).unwrap();
        let script = w.instances_mut().allocate(
            ClassId::Script,
            "Probe",
            InstanceComponent::Script(ScriptComponent {
                source: source.to_owned(),
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        w.instances_mut().set_parent(script, Some(client)).unwrap();
    }
    host.allow_local_scripts();
    world
        .borrow_mut()
        .add_player_with_body(21, "player1", glam::Vec3::ZERO);
    host.fire_player_added(21);
    for _ in 0..4 {
        host.step(1.0 / 60.0);
    }
}

const STREAMS: &str = r#"
    for name, url in { listed = "https://api.example.com/scores", other = "https://other.test/x" } do
        local ok, err = pcall(function()
            return game:GetService("Http"):Stream({ Url = url })
        end)
        world:SetAttribute(name, if ok then "ok" else tostring(err))
    end
"#;

fn queued_requests(world: &WorldRef) -> Vec<(String, bool)> {
    let mut queued: Vec<_> = world
        .borrow_mut()
        .drain_http_ops()
        .into_iter()
        .filter_map(|op| match op {
            crate::session::HttpOp::Request(request) => {
                Some((request.url, request.allowed_hosts_only))
            }
            _ => None,
        })
        .collect();
    queued.sort();
    queued
}

#[test]
fn client_http_refused_without_capability() {
    let (world, host) = super::host();
    world
        .borrow_mut()
        .set_capabilities(Capabilities::default(), ShippedScripts::All);
    run_client_script(&world, &host, STREAMS);
    let refused = attribute(&world, "other");
    assert!(refused.contains("does not allow ClientHttp"), "{refused}");
    assert!(queued_requests(&world).is_empty());
}

#[test]
fn client_request_allowed_with_capability() {
    let (world, host) = super::host();
    world.borrow_mut().set_capabilities(
        Capabilities::default().with(Capability::ClientHttp),
        ShippedScripts::All,
    );
    run_client_script(&world, &host, STREAMS);
    assert_eq!(attribute(&world, "listed"), "ok");
    assert_eq!(attribute(&world, "other"), "ok");
    assert_eq!(
        queued_requests(&world),
        [
            ("https://api.example.com/scores".to_owned(), false),
            ("https://other.test/x".to_owned(), false),
        ]
    );
}

#[test]
fn unshipped_client_script_restricted_to_allowed_hosts() {
    let (world, host) = super::host();
    world.borrow_mut().set_capabilities(
        Capabilities::none()
            .with(Capability::ClientHttp)
            .with_hosts(["*.example.com"]),
        ShippedScripts::hashes([]),
    );
    run_client_script(&world, &host, STREAMS);
    assert_eq!(attribute(&world, "listed"), "ok");
    let refused = attribute(&world, "other");
    assert!(
        refused.contains("other.test is not one of the game's allowed hosts"),
        "{refused}"
    );
    assert_eq!(
        queued_requests(&world),
        [("https://api.example.com/scores".to_owned(), true)]
    );
}

#[test]
fn shipped_client_script_calls_any_host() {
    let (world, host) = super::host();
    world.borrow_mut().set_capabilities(
        Capabilities::none()
            .with(Capability::ClientHttp)
            .with_hosts(["*.example.com"]),
        ShippedScripts::hashes([script_hash(STREAMS.as_bytes())]),
    );
    run_client_script(&world, &host, STREAMS);
    assert_eq!(attribute(&world, "other"), "ok");
    assert_eq!(
        queued_requests(&world),
        [
            ("https://api.example.com/scores".to_owned(), false),
            ("https://other.test/x".to_owned(), false),
        ]
    );
}

#[test]
fn graphics_write_requests_player_setting() {
    use crate::session::{CoreSettingRequest, CoreSettingValue};
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
        local graphics = game:GetService("Graphics")
        graphics.VSync = false
        graphics.FrameCap = 0
        graphics.RenderScale = 0.75
        graphics.QualityLevel = Enum.GraphicsQuality.Low
        graphics.AntiAliasing = Enum.AntiAliasing.FXAA
        graphics:SetSetting("rayTracing", "off")
        graphics.Shadows = "off"
        graphics.MsaaSamples = 4
        graphics.VSyncMode = "mailbox"
        graphics.Upscaler = "spatial"
        assert(not pcall(function() graphics.Glow = "bright" end), "glow is auto, on or off")
        assert(not pcall(function() graphics.MsaaSamples = 3 end), "3 samples are not a choice")
        assert(not pcall(function() graphics:SetSetting("volume", 1) end), "volume is not graphics")
        assert(not pcall(function() graphics.FrameCap = 5 end), "a cap under 10 is refused")
        "#,
        "graphics-writes",
    );
    let text = |name: &str, value: &str| CoreSettingRequest {
        name: name.into(),
        value: CoreSettingValue::Text(value.into()),
    };
    assert_eq!(
        world.borrow_mut().take_core_settings(),
        [
            CoreSettingRequest {
                name: "vsync".into(),
                value: CoreSettingValue::Bool(false)
            },
            text("frameCap", "none"),
            text("renderScale", "75"),
            text("quality", "low"),
            text("antiAliasing", "fxaa"),
            text("rayTracing", "off"),
            text("shadows", "off"),
            text("msaaSamples", "4"),
            text("vsyncMode", "mailbox"),
            text("upscaler", "spatial"),
        ]
    );
    world.borrow_mut().set_client_settings(serde_json::json!({
        "vsync": false, "frameCap": "60", "renderScale": "auto", "rayTracing": "off", "volume": 0.5,
        "glow": "on", "msaaSamples": "8", "vsyncMode": "adaptive",
    }));
    run_checked(
        &host,
        r#"
        local graphics = game:GetService("Graphics")
        assert(graphics.VSync == false)
        assert(graphics.FrameCap == 60, tostring(graphics.FrameCap))
        assert(graphics.RenderScale == 0, tostring(graphics.RenderScale))
        local settings = graphics:GetSettings()
        assert(settings.rayTracing == "off" and settings.volume == nil)
        assert(graphics.Glow == "on" and graphics.Shadows == "auto", graphics.Glow)
        assert(graphics.MsaaSamples == 8 and graphics.VSyncMode == "adaptive")
        "#,
        "graphics-reads",
    );
}

#[test]
fn window_capture_resumes_with_png() {
    let mut world = World::new_with_context(crate::datamodel::RuntimeContext::Client);
    world.use_system_providers(
        Arc::new(MemoryFiles::new()),
        Arc::new(ScriptedSystem::new()),
    );
    let world = WorldRef::new(world);
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
        task.spawn(function()
            local png = game:GetService("Window"):CaptureAsync({ MaxSize = 64 })
            world:SetAttribute("png", png)
        end)
        "#,
        "capture",
    );
    let requests = world.borrow_mut().drain_window_requests();
    let [WindowRequest::Capture { max_size, reply }] = &requests[..] else {
        panic!("one capture asked: {requests:?}");
    };
    assert_eq!(*max_size, Some(64));
    reply.send(Ok(b"PNG frame".to_vec()));
    settle(&host);
    assert_no_script_errors(&host, "capture");
    assert_eq!(attribute(&world, "png"), "PNG frame");
}

#[asterune_luau_native::astra_export]
fn scaled_sum(values: Vec<f64>, by: f64) -> f64 {
    values.iter().sum::<f64>() * by
}

#[asterune_luau_native::astra_export]
fn shout(text: &str) -> Result<String, String> {
    if text.is_empty() {
        Err("nothing to shout".into())
    } else {
        Ok(text.to_uppercase())
    }
}

#[asterune_luau_native::astra_export]
fn thread_id() -> String {
    format!("{:?}", std::thread::current().id())
}

#[asterune_luau_native::astra_export]
fn slow_double(value: f64) -> f64 {
    std::thread::sleep(std::time::Duration::from_millis(50));
    value * 2.0
}

mod game_natives {
    use asterune_luau_native::{
        Color, Game, Handle, Instance, Transform, Value, Vector3, astra_export,
    };

    #[astra_export]
    fn spread(game: &mut Game, objects: Vec<Instance>, step: f64) -> Result<f64, String> {
        let at: Vec<Vector3> = game.get_many(&objects, "Position")?;
        let names: Vec<String> = game.get_many(&objects, "Name")?;
        if names.iter().any(|name| name != "Object") {
            return Err(format!("names {names:?}"));
        }
        let moved = at.iter().enumerate().map(|(index, position)| {
            *position + Vector3::new(index as f32 * step as f32, 1.0, 0.0)
        });
        game.set_many(&objects, "Position", moved)?;
        Ok(at.len() as f64)
    }

    #[astra_export]
    fn make_folder(game: &mut Game, name: &str) -> Result<Instance, String> {
        let world = game.world()?;
        let folder = game.new_instance("Folder")?;
        let math = game.global_handle("math")?;
        let pi: f64 = game.get(math, "pi")?;
        game.set(folder, "Name", format!("{name}{}", pi.floor()))?;
        game.set(folder, "Parent", world)?;
        let found: Option<Instance> =
            game.method(world, "FindFirstChild", (format!("{name}3"),))?;
        if found != Some(folder) {
            return Err(format!("FindFirstChild found {found:?}, not {folder:?}"));
        }
        Ok(folder)
    }

    #[astra_export]
    fn turn(game: &mut Game, object: Instance, tint: Color) -> Result<Transform, String> {
        let frame: Transform = game.get(object, "Transform")?;
        game.set(
            object,
            "Transform",
            Transform {
                rotation: [0.0, 0.70710677, 0.0, 0.70710677],
                ..frame
            },
        )?;
        game.method::<()>(object, "SetAttribute", ("Tint", tint))?;
        Ok(frame)
    }

    #[astra_export]
    fn read(game: &mut Game, target: Instance, member: &str) -> Result<Value, String> {
        game.get(target, member)
    }

    #[astra_export]
    fn bind_udp(game: &mut Game) -> Result<Value, String> {
        let sockets = game.service("Sockets")?;
        game.method(sockets, "BindUdp", ())
    }

    #[astra_export]
    fn apply(game: &mut Game, function: Handle, x: f64) -> Result<f64, String> {
        game.call(function, (x,))
    }

    fn separate(at: &[Vector3]) -> Vec<Vector3> {
        at.iter()
            .map(|me| {
                let mut push = Vector3::ZERO;
                for other in at {
                    let away = *me - *other;
                    let distance = away.length();
                    if distance > 0.0 && distance < 4.0 {
                        push = push + away * (1.0 / (distance * distance));
                    }
                }
                *me + push * 0.1
            })
            .collect()
    }

    #[astra_export]
    fn flock(game: &mut Game, objects: Vec<Instance>) -> Result<(), String> {
        let at: Vec<Vector3> = game.get_many(&objects, "Position")?;
        game.set_many(&objects, "Position", separate(&at))
    }

    #[astra_export]
    fn touch(game: &mut Game, objects: Vec<Instance>) -> Result<(), String> {
        let at: Vec<Vector3> = game.get_many(&objects, "Position")?;
        game.set_many(&objects, "Position", at)
    }

    #[astra_export]
    fn echo(value: Value) -> Value {
        value
    }

    static KEPT: std::sync::Mutex<Option<Handle>> = std::sync::Mutex::new(None);

    #[astra_export]
    fn keep(value: Handle) {
        *KEPT.lock().unwrap() = Some(value);
    }

    #[astra_export]
    fn kept() -> Option<Handle> {
        *KEPT.lock().unwrap()
    }
}

fn host_with_natives() -> (WorldRef, ScriptHost) {
    use crate::providers::native::NativeModule;
    let mut world = World::new();
    world.use_native_modules(Arc::new(
        crate::providers::NativeModules::default().with(NativeModule::linked("tools")),
    ));
    world.set_capabilities(
        Capabilities::default().with(Capability::NativeModules),
        ShippedScripts::All,
    );
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Natives").unwrap();
    (world, host)
}

#[test]
fn native_module_calls_convert_values() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        assert(require("@native/tools") == tools, "one table per module")
        world:SetAttribute("sum", tostring(tools.scaled_sum({ 1, 2, 3.5 }, 2)))
        world:SetAttribute("shout", tools.shout("hey"))
        local ok, err = pcall(tools.shout, "")
        world:SetAttribute("error", tostring(err))
        local frozen = pcall(function() tools.extra = 1 end)
        world:SetAttribute("frozen", tostring(not frozen))
        "#,
        "natives",
    );
    assert_eq!(attribute(&world, "sum"), "13");
    assert_eq!(attribute(&world, "shout"), "HEY");
    assert!(attribute(&world, "error").contains("nothing to shout"));
    assert_eq!(attribute(&world, "frozen"), "true");
}

#[test]
fn native_game_moves_objects_in_bulk() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local objects = {}
        for i = 1, 3 do
            local object = Instance.new("Object")
            object.Position = Vector3.new(10 * i, 0, 0)
            object.Parent = world
            objects[i] = object
        end
        assert(tools.spread(objects, 2) == 3)
        local got = {}
        for i, object in objects do
            got[i] = tostring(object.Position)
        end
        world:SetAttribute("at", table.concat(got, " | "))
        "#,
        "natives",
    );
    assert_eq!(attribute(&world, "at"), "10, 1, 0 | 22, 1, 0 | 34, 1, 0");
}

#[test]
fn native_game_creates_and_finds_instances() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local folder = tools.make_folder("Made")
        assert(folder == world:FindFirstChild("Made3"), "the same instance comes back")
        assert(folder.ClassName == "Folder" and folder.Parent == world)
        local object = Instance.new("Object")
        object.Position = Vector3.new(1, 2, 3)
        object.Parent = world
        local before = tools.turn(object, Color.new(1, 0.5, 0))
        assert(before == Transform.new(1, 2, 3), tostring(before))
        local _, yaw = object.Transform:ToOrientation()
        world:SetAttribute("yaw", string.format("%.1f", math.deg(yaw)))
        world:SetAttribute("color", tostring(object:GetAttribute("Tint")))
        "#,
        "natives",
    );
    assert_eq!(attribute(&world, "yaw"), "90.0");
    assert_eq!(attribute(&world, "color"), "1, 0.5, 0");
}

#[test]
fn native_game_errors_are_astra_errors() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local object = Instance.new("Object")
        object.Parent = world
        local _, unknown = pcall(tools.read, object, "NoSuchMember")
        object:Destroy()
        local _, destroyed = pcall(tools.read, object, "Name")
        local _, refused = pcall(tools.bind_udp)
        world:SetAttribute("unknown", tostring(unknown))
        world:SetAttribute("destroyed", tostring(destroyed))
        world:SetAttribute("refused", tostring(refused))
        assert(tools.spreadAsync == nil and tools.echoAsync ~= nil, "no twin for a function that takes the game")
        "#,
        "natives",
    );
    let unknown = attribute(&world, "unknown");
    assert!(unknown.contains("NoSuchMember"), "{unknown}");
    let destroyed = attribute(&world, "destroyed");
    assert!(destroyed.contains("destroyed"), "{destroyed}");
    let refused = attribute(&world, "refused");
    assert!(refused.contains("does not allow Sockets"), "{refused}");
}

#[test]
fn native_game_keeps_parallel_phase_rules() {
    let (world, host) = host_with_natives();
    host.run(
        r#"
        local group = Instance.new("ExecutionGroup")
        group.ExecutionMode = Enum.ExecutionMode.Parallel
        group.Parent = world
        local script = Instance.new("Script")
        script.Source = [==[
            local tools = require("@native/tools")
            local brick = Instance.new("Object")
            brick.Parent = world
            task.desynchronize()
            local astraOk, astraErr = pcall(function() brick.Position = Vector3.new(1, 2, 3) end)
            local nativeOk, nativeErr = pcall(tools.spread, { brick }, 1)
            task.synchronize()
            world:SetAttribute("astra", if astraOk then "ok" else tostring(astraErr))
            world:SetAttribute("native", if nativeOk then "ok" else tostring(nativeErr))
        ]==]
        script.Parent = group
        "#,
        "make-group",
    )
    .unwrap();
    host.step_simulation(1.0 / 60.0);
    let (astra, native) = (attribute(&world, "astra"), attribute(&world, "native"));
    assert!(
        astra.contains("Object.Position cannot be written in the parallel phase"),
        "{astra}"
    );
    assert!(
        native.contains("Object.Position cannot be written in the parallel phase"),
        "{native}"
    );
}

#[test]
fn native_handles_expire_after_call() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        assert(tools.echo(print) == print, "a function passes through as a handle")
        assert(tools.echo(Enum.Material.Grass) == Enum.Material.Grass)
        local nested = tools.apply(function(v)
            return tools.apply(function(w) return w * 2 end, v) + 1
        end, 5)
        assert(nested == 11, tostring(nested))
        tools.keep(print)
        local _, stale = pcall(tools.kept)
        local _, async = pcall(tools.echoAsync, print)
        world:SetAttribute("stale", tostring(stale))
        world:SetAttribute("async", tostring(async))
        "#,
        "natives",
    );
    let stale = attribute(&world, "stale");
    assert!(stale.contains("earlier native call"), "{stale}");
    let async_error = attribute(&world, "async");
    assert!(
        async_error.contains("echoAsync: argument 1 is a function"),
        "{async_error}"
    );
}

#[test]
#[ignore = "a benchmark: prints native and Astra timings"]
fn native_world_access_bench() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local objects = {}
        for i = 1, 1000 do
            local object = Instance.new("Object")
            object.Position = Vector3.new(i % 40 * 1.5, 0, i // 40 * 1.5)
            object.Parent = world
            objects[i] = object
        end
        local function astraFlock()
            local at = table.create(#objects)
            for i, object in objects do
                at[i] = object.Position
            end
            for i, object in objects do
                local me = at[i]
                local push = Vector3.zero
                for _, other in at do
                    local away = me - other
                    local distance = away.Magnitude
                    if distance > 0 and distance < 4 then
                        push += away * (1 / (distance * distance))
                    end
                end
                object.Position = me + push * 0.1
            end
        end
        local function astraTouch()
            for _, object in objects do
                object.Position = object.Position
            end
        end
        local function time(f)
            f()
            local best = math.huge
            for _ = 1, 5 do
                local started = os.clock()
                f()
                best = math.min(best, os.clock() - started)
            end
            return string.format("%.2f ms", best * 1000)
        end
        world:SetAttribute("flock", "astra " .. time(astraFlock) .. ", native " .. time(function() tools.flock(objects) end))
        world:SetAttribute("touch", "astra " .. time(astraTouch) .. ", native " .. time(function() tools.touch(objects) end))
        "#,
        "bench",
    );
    println!("flock 1000 objects: {}", attribute(&world, "flock"));
    println!(
        "read + write 1000 positions: {}",
        attribute(&world, "touch")
    );
}

#[test]
fn native_async_runs_off_frame_thread() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        world:SetAttribute("frame", tools.thread_id())
        task.spawn(function()
            world:SetAttribute("sum", tostring(tools.scaled_sumAsync({ 1, 2 }, 10)))
            world:SetAttribute("worker", tools.thread_idAsync())
            local ok, err = pcall(tools.shoutAsync, "")
            world:SetAttribute("error", if ok then "shouted" else tostring(err))
        end)
        world:SetAttribute("before", tostring(world:GetAttribute("sum")))
        "#,
        "natives",
    );
    assert_eq!(
        attribute(&world, "before"),
        "nil",
        "the script yields until the call answers"
    );
    settle(&host);
    assert_no_script_errors(&host, "natives");
    assert_eq!(attribute(&world, "sum"), "30");
    assert_ne!(attribute(&world, "worker"), attribute(&world, "frame"));
    assert!(
        attribute(&world, "error").contains("nothing to shout"),
        "{}",
        attribute(&world, "error")
    );
}

#[test]
fn native_async_calls_overlap() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        for i = 1, 8 do
            task.spawn(function()
                world:SetAttribute("d" .. i, tostring(tools.slow_doubleAsync(i)))
            end)
        end
        "#,
        "natives",
    );
    let started = std::time::Instant::now();
    world.borrow_mut().finish_system_jobs();
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(300),
        "{elapsed:?}"
    );
    settle(&host);
    for i in 1..=8 {
        assert_eq!(attribute(&world, &format!("d{i}")), (2 * i).to_string());
    }
}

#[test]
fn native_async_argument_error_raises_before_yield() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local ok, err = pcall(tools.scaled_sumAsync, { 1, x = 2 }, 1)
        world:SetAttribute("err", if ok then "ran" else tostring(err))
        "#,
        "natives",
    );
    let err = attribute(&world, "err");
    assert!(
        err.contains("scaled_sumAsync: argument 1") && err.contains("mixes"),
        "{err}"
    );
}

#[test]
fn native_module_argument_errors_name_position() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local tools = require("@native/tools")
        local _, mixed = pcall(tools.scaled_sum, { 1, x = 2 }, 1)
        local _, missing = pcall(tools.scaled_sum, { 1 })
        world:SetAttribute("mixed", tostring(mixed))
        world:SetAttribute("missing", tostring(missing))
        "#,
        "natives",
    );
    let mixed = attribute(&world, "mixed");
    assert!(
        mixed.contains("argument 1") && mixed.contains("mixes"),
        "{mixed}"
    );
    let missing = attribute(&world, "missing");
    assert!(missing.contains("by"), "{missing}");
}

#[test]
fn unknown_native_module_lists_known() {
    let (world, host) = host_with_natives();
    run_checked(
        &host,
        r#"
        local _, err = pcall(require, "@native/physics")
        world:SetAttribute("err", tostring(err))
        "#,
        "natives",
    );
    let err = attribute(&world, "err");
    assert!(
        err.contains("no such native module") && err.contains("tools"),
        "{err}"
    );
}

#[test]
fn native_module_refused_for_unshipped_script() {
    let (world, host) = host_with_natives();
    world.borrow_mut().set_capabilities(
        Capabilities::default().with(Capability::NativeModules),
        ShippedScripts::Hashes(Arc::new(Default::default())),
    );
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(require, "@native/tools")
        world:SetAttribute("err", if ok then "loaded" else tostring(err))
        "#,
    );
    host.step(1.0 / 60.0);
    let err = attribute(&world, "err");
    assert!(
        err.contains("NativeModules") && err.contains("is not code the game shipped"),
        "{err}"
    );
}

#[test]
fn native_module_refused_without_capability() {
    let (world, host) = host_with_natives();
    world
        .borrow_mut()
        .set_capabilities(Capabilities::default(), ShippedScripts::All);
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(require, "@native/tools")
        world:SetAttribute("err", if ok then "loaded" else tostring(err))
        "#,
    );
    host.step(1.0 / 60.0);
    let err = attribute(&world, "err");
    assert!(err.contains("does not allow NativeModules"), "{err}");
}

fn host_with_sockets() -> (WorldRef, ScriptHost) {
    let mut world = World::new();
    world.use_sockets(Arc::new(crate::providers::sockets::LocalSockets));
    world.set_capabilities(
        Capabilities::default().with(Capability::Sockets),
        ShippedScripts::All,
    );
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Sockets").unwrap();
    (world, host)
}

#[test]
fn udp_sockets_exchange_datagrams() {
    let (world, host) = host_with_sockets();
    run_checked(
        &host,
        r#"
        local Sockets = game:GetService("Sockets")
        local a = Sockets:BindUdp()
        local b = Sockets:BindUdp(0, { Broadcast = true })
        b.Received:Connect(function(data, from, port)
            world:SetAttribute("got", data .. "|" .. from .. "|" .. tostring(port == a.Port))
        end)
        a:Send("127.0.0.1", b.Port, "ping")
        "#,
        "udp",
    );
    for _ in 0..200 {
        settle(&host);
        if world
            .borrow()
            .node(world.borrow().world_root_id())
            .unwrap()
            .attributes
            .contains_key("got")
        {
            break;
        }
    }
    assert_eq!(attribute(&world, "got"), "ping|127.0.0.1|true");
}

#[test]
fn tcp_socket_sends_and_detects_close() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut peer, _) = listener.accept().unwrap();
        let mut asked = [0; 4];
        peer.read_exact(&mut asked).unwrap();
        peer.write_all(b"pong").unwrap();
    });
    let (world, host) = host_with_sockets();
    run_checked(
        &host,
        &format!(
            r#"
            task.spawn(function()
                local socket = game:GetService("Sockets"):ConnectTcpAsync("127.0.0.1", {port})
                local heard = ""
                socket.Received:Connect(function(data) heard ..= data end)
                socket.Closed:Connect(function(err)
                    world:SetAttribute("tcp", heard .. "|" .. tostring(err) .. "|" .. tostring(socket.Connected))
                end)
                socket:Send("ping")
            end)
            "#
        ),
        "tcp",
    );
    for _ in 0..200 {
        settle(&host);
        if world
            .borrow()
            .node(world.borrow().world_root_id())
            .unwrap()
            .attributes
            .contains_key("tcp")
        {
            break;
        }
    }
    server.join().unwrap();
    assert_eq!(attribute(&world, "tcp"), "pong|nil|false");
}

#[test]
fn sockets_refused_for_unshipped_script() {
    let (world, host) = host_with_sockets();
    world.borrow_mut().set_capabilities(
        Capabilities::default().with(Capability::Sockets),
        ShippedScripts::Hashes(Arc::new(Default::default())),
    );
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(function() return game:GetService("Sockets"):BindUdp() end)
        world:SetAttribute("err", if ok then "bound" else tostring(err))
        "#,
    );
    host.step(1.0 / 60.0);
    let err = attribute(&world, "err");
    assert!(
        err.contains("Sockets") && err.contains("is not code the game shipped"),
        "{err}"
    );
}

fn host_with_platform() -> (
    WorldRef,
    ScriptHost,
    Arc<crate::providers::platform::MemoryPlatform>,
) {
    let platform = Arc::new(crate::providers::platform::MemoryPlatform::new(
        "Steam",
        &["FIRST_WIN"],
    ));
    let mut world = World::new();
    world.use_platform(platform.clone());
    world.set_capabilities(Capabilities::default(), ShippedScripts::All);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "Platform").unwrap();
    (world, host, platform)
}

#[test]
fn game_platform_unlocks_and_sets_presence() {
    let (world, host, platform) = host_with_platform();
    run_checked(
        &host,
        r#"
        local Platform = game:GetService("GamePlatform")
        assert(Platform.PlatformName == "Steam")
        assert(Platform:IsAchievementUnlocked("FIRST_WIN") == false)
        assert(Platform:UnlockAchievement("FIRST_WIN") == true)
        assert(Platform:UnlockAchievement("FIRST_WIN") == false)
        assert(Platform:IsAchievementUnlocked("NOPE") == nil)
        Platform:SetPresence("status", "In the lobby")
        local ok, err = pcall(function() return Platform:OpenOverlay("Shop") end)
        assert(not ok and string.find(tostring(err), "no page 'Shop'"), tostring(err))
        Platform.OverlayChanged:Connect(function(open)
            world:SetAttribute("overlay", tostring(open) .. "|" .. tostring(Platform.OverlayOpen))
        end)
        assert(Platform:OpenOverlay("Achievements"))
        "#,
        "platform",
    );
    assert_eq!(platform.unlocked(), ["FIRST_WIN"]);
    assert_eq!(
        platform.presence().get("status").map(String::as_str),
        Some("In the lobby")
    );
    world.borrow_mut().collect_system_jobs();
    settle(&host);
    assert_eq!(attribute(&world, "overlay"), "true|true");
}

#[test]
fn game_platform_refused_for_unshipped_script() {
    let (world, host, platform) = host_with_platform();
    world.borrow_mut().set_capabilities(
        Capabilities::default(),
        ShippedScripts::Hashes(Arc::new(Default::default())),
    );
    add_server_script(
        &world,
        r#"
        local ok, err = pcall(function() return game:GetService("GamePlatform"):UnlockAchievement("FIRST_WIN") end)
        world:SetAttribute("err", if ok then "unlocked" else tostring(err))
        "#,
    );
    host.step(1.0 / 60.0);
    let err = attribute(&world, "err");
    assert!(
        err.contains("GamePlatform") && err.contains("is not code the game shipped"),
        "{err}"
    );
    assert!(platform.unlocked().is_empty());
}

#[test]
fn network_join_requests_session_switch() {
    use crate::session::SessionSwitch;
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Client,
    ));
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
        local network = game:GetService("Network")
        local ok, message = pcall(function() network:Join("play.example.com:27015") end)
        assert(not ok and string.find(tostring(message), "cannot switch sessions"), tostring(message))
        "#,
        "join-unswitchable",
    );
    assert_eq!(world.borrow_mut().take_session_switch(), None);
    world.borrow_mut().set_session_switching(true, false);
    run_checked(
        &host,
        r#"
        local network = game:GetService("Network")
        local ok, message = pcall(function() network:Host(27015) end)
        assert(not ok and string.find(tostring(message), "cannot host"), tostring(message))
        "#,
        "host-unhostable",
    );
    world.borrow_mut().set_session_switching(true, true);
    run_checked(
        &host,
        r#"
        local network = game:GetService("Network")
        assert(not pcall(function() network:Join("play.example.com") end), "no port")
        assert(not pcall(function() network:Join(":27015") end), "no host")
        assert(not pcall(function() network:Host(70000) end), "port out of range")
        network:Host(27015)
        network:Join(" [::1]:27016 ")
        "#,
        "join-switchable",
    );
    assert_eq!(
        world.borrow_mut().take_session_switch(),
        Some(SessionSwitch::Join {
            address: "[::1]:27016".into()
        }),
        "the newest request wins"
    );
    assert_eq!(world.borrow_mut().take_session_switch(), None);
}

#[test]
fn graphics_write_needs_local_player() {
    let world = WorldRef::new(World::new_with_context(
        crate::datamodel::RuntimeContext::Server,
    ));
    let host = ScriptHost::new(world.clone(), "Server").unwrap();
    run_checked(
        &host,
        r#"
        local ok = pcall(function() game:GetService("Graphics").Glow = "on" end)
        assert(not ok, "a dedicated server has no graphics settings")
        "#,
        "dedicated",
    );
    assert!(world.borrow_mut().take_core_settings().is_empty());
    world.borrow_mut().set_local_player_id(Some(1));
    run_checked(
        &host,
        r#"game:GetService("Graphics").Glow = "on""#,
        "offline",
    );
    assert_eq!(world.borrow_mut().take_core_settings().len(), 1);
}
