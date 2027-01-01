use super::run_checked;
use crate::WorldRef;
use crate::datamodel::{DataModel, RuntimeContext};
use crate::instance::{ClassId, InstanceComponent, InstanceOrigin, ScriptComponent};
use crate::scripting::host::setup::ScriptHost;
use crate::scripting::host_bridge::HostBridge;
use crate::scripting::tests::assert_no_script_errors;
use crate::world::World;
use crate::{place, serialize};

fn interface_host() -> (WorldRef, ScriptHost) {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new(world.clone(), "Trust").unwrap();
    host.allow_local_scripts();
    (world, host)
}

fn run_under_engine_ui(
    world: &WorldRef,
    host: &ScriptHost,
    origin: InstanceOrigin,
    source: &str,
) -> String {
    let id = {
        let mut world = world.borrow_mut();
        let engine_ui = world.data_model.get_service(ClassId::EngineUI).unwrap();
        let id = world.instances_mut().allocate(
            ClassId::Script,
            "Probe",
            InstanceComponent::Script(ScriptComponent {
                source: source.to_owned(),
                disabled: false,
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        world.instances_mut().set_origin(id, origin).unwrap();
        world
            .instances_mut()
            .set_parent(id, Some(engine_ui))
            .unwrap();
        id
    };
    host.step(1.0 / 60.0);
    host.drain_logs();
    let _ = id;
    host.run("_G.answer = tostring(_G.verdict)", "read-verdict")
        .unwrap();
    host.lua
        .globals()
        .get::<mlua::Table>("_G")
        .unwrap()
        .get::<String>("answer")
        .unwrap()
}

const IDENTITY_PROBE: &str = r#"
    _G.verdict = game:GetService("Scripts"):GetScriptStats().Identity
"#;

const CAPABILITY_PROBE: &str = r#"
    local reach = {}
    reach[#reach + 1] = if pcall(function() return StudioHost.call("probe", {}) end) then "StudioHost" else "-"
    reach[#reach + 1] = if AstDev ~= nil and pcall(function() return AstDev.properties("Part") end) then "AstDev" else "-"
    local ok = pcall(function()
        game:GetService("UI"):RegisterSetCore("Probe", function() end)
    end)
    reach[#reach + 1] = if ok then "CoreUi" else "-"
    _G.verdict = table.concat(reach, " ")
"#;

#[test]
fn authored_engine_ui_script_is_game_core() {
    let (world, host) = interface_host();
    assert_eq!(
        run_under_engine_ui(&world, &host, InstanceOrigin::Authored, IDENTITY_PROBE),
        "GameCore"
    );
}

#[test]
fn engine_default_engine_ui_script_is_game_core() {
    let (world, host) = interface_host();
    assert_eq!(
        run_under_engine_ui(&world, &host, InstanceOrigin::EngineDefault, IDENTITY_PROBE),
        "GameCore"
    );
}

#[test]
fn tool_script_is_engine_internal() {
    let (world, host) = interface_host();
    assert_eq!(
        run_under_engine_ui(&world, &host, InstanceOrigin::ToolTrusted, IDENTITY_PROBE),
        "EngineInternal"
    );
}

#[test]
fn game_core_capabilities() {
    struct Door;
    impl HostBridge for Door {
        fn invoke(
            &self,
            _: &str,
            _: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            Ok(serde_json::Value::Null)
        }
    }
    let (world, host) = interface_host();
    host.set_host_bridge(std::rc::Rc::new(Door)).unwrap();
    assert_eq!(
        run_under_engine_ui(&world, &host, InstanceOrigin::Authored, CAPABILITY_PROBE),
        "- - CoreUi"
    );
    let expected_for_tool = if cfg!(feature = "dev-tools") {
        "StudioHost AstDev CoreUi"
    } else {
        "StudioHost - CoreUi"
    };
    assert_eq!(
        run_under_engine_ui(&world, &host, InstanceOrigin::ToolTrusted, CAPABILITY_PROBE),
        expected_for_tool
    );
}

#[test]
fn interface_scripts_start_after_first_game_frame() {
    let (world, host) = interface_host();
    let add = |parent: ClassId, name: &str, origin: InstanceOrigin| {
        let runs_on = match parent {
            ClassId::Server => crate::side::RUNS_ON_SERVER,
            _ => crate::side::RUNS_ON_CLIENT,
        };
        let mut world = world.borrow_mut();
        let parent = world.data_model.get_service(parent).unwrap();
        let script = InstanceComponent::Script(ScriptComponent {
            source: format!("_G.started = (_G.started or '') .. '{name} '"),
            runs_on,
            ..Default::default()
        });
        let instances = world.instances_mut();
        let id = instances.allocate(ClassId::Script, name, script);
        instances.set_origin(id, origin).unwrap();
        instances.set_parent(id, Some(parent)).unwrap();
    };
    let started = || {
        let globals = host.lua.globals();
        let shared = globals.get::<mlua::Table>("_G").unwrap();
        shared
            .get::<Option<String>>("started")
            .unwrap()
            .unwrap_or_default()
    };
    add(ClassId::EngineUI, "menu", InstanceOrigin::Authored);
    add(ClassId::EngineUI, "console", InstanceOrigin::ToolTrusted);
    add(ClassId::Server, "a", InstanceOrigin::Authored);
    add(ClassId::Server, "b", InstanceOrigin::Authored);
    host.step(1.0 / 60.0);
    assert_eq!(started(), "a b ");
    add(ClassId::Server, "c", InstanceOrigin::Authored);
    host.step(1.0 / 60.0);
    assert_eq!(started(), "a b c menu ");
    host.step(1.0 / 60.0);
    assert_eq!(started(), "a b c menu console ");
}

#[test]
fn engine_ui_move_preserves_permissions() {
    let (world, host) = interface_host();
    let engine_ui = world
        .borrow()
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap();
    let shell = {
        let mut world = world.borrow_mut();
        let id = world.instances_mut().allocate(
            ClassId::Script,
            "Shell",
            InstanceComponent::Script(ScriptComponent {
                source: "_G.shell = game:GetService('Scripts'):GetScriptStats().Identity".into(),
                disabled: false,
                runs_on: crate::side::RUNS_ON_CLIENT,
                ..Default::default()
            }),
        );
        world
            .instances_mut()
            .set_origin(id, InstanceOrigin::ToolTrusted)
            .unwrap();
        world
            .instances_mut()
            .set_parent(id, Some(engine_ui))
            .unwrap();
        id
    };
    host.step(1.0 / 60.0);
    run_under_engine_ui(
        &world,
        &host,
        InstanceOrigin::Authored,
        r#"
        local engineUI = game:GetService("EngineUI")
        local shell = engineUI:FindFirstChild("Shell")
        local copy = shell:Clone()
        copy.Name = "Copy"
        copy.Source = "_G.copy = game:GetService('Scripts'):GetScriptStats().Identity"
        copy.Parent = engineUI
        local mover = Instance.new("Script")
        mover.RunsOn = Enum.RunsOn.Client
        mover.Name = "Mover"
        mover.Source = "_G.mover = game:GetService('Scripts'):GetScriptStats().Identity"
        mover.Parent = game:GetService("Client")
        mover.Parent = engineUI
        _G.verdict = "done"
        "#,
    );
    host.step(1.0 / 60.0);
    host.drain_logs();
    run_checked(
        &host,
        r#"
        assert(_G.shell == "EngineInternal", "the tool's own script: " .. tostring(_G.shell))
        assert(_G.copy == "GameCore", "a clone of it is the game's: " .. tostring(_G.copy))
        assert(_G.mover == "GameCore", "a script moved under EngineUI is the game's: " .. tostring(_G.mover))
        "#,
        "verdicts",
    );
    assert_no_script_errors(&host, "verdicts");
    let _ = shell;
}

#[test]
fn loaded_tree_is_authored() {
    let mut arena = DataModel::new(RuntimeContext::Client).instances;
    let engine_ui = arena
        .iter()
        .find(|node| node.class == ClassId::EngineUI)
        .map(|node| node.id)
        .unwrap();
    let mount = arena.allocate(ClassId::Folder, "AsteruneHost", InstanceComponent::None);
    arena
        .set_origin(mount, InstanceOrigin::ToolTrusted)
        .unwrap();
    arena.set_parent(mount, Some(engine_ui)).unwrap();
    let script = arena.allocate(
        ClassId::Script,
        "Shell",
        InstanceComponent::Script(ScriptComponent {
            source: "return nil".into(),
            disabled: false,
            runs_on: crate::side::RUNS_ON_CLIENT,
            ..Default::default()
        }),
    );
    arena
        .set_origin(script, InstanceOrigin::ToolTrusted)
        .unwrap();
    arena.set_parent(script, Some(mount)).unwrap();

    let bytes = serialize::save_astx(&arena).unwrap();
    let loaded = serialize::load_astx(&bytes).unwrap();
    assert!(
        loaded.iter().any(|node| node.name == "AsteruneHost"),
        "the tree is in the file"
    );
    assert!(
        loaded
            .iter()
            .all(|node| node.origin == InstanceOrigin::Authored),
        "and every node of it is authored on the way back in"
    );
    let place = place::save_place(&arena).unwrap();
    let loaded = place::load_place(&place).unwrap();
    assert!(
        loaded
            .iter()
            .all(|node| node.origin == InstanceOrigin::Authored)
    );
}

#[test]
fn tool_require_uses_module_origin() {
    struct Door;
    impl HostBridge for Door {
        fn invoke(
            &self,
            _: &str,
            _: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            Ok(serde_json::Value::Null)
        }
    }
    let (world, host) = interface_host();
    host.set_host_bridge(std::rc::Rc::new(Door)).unwrap();
    let engine_ui = world
        .borrow()
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap();
    let module = |world: &WorldRef, origin: InstanceOrigin, name: &str| {
        let mut world = world.borrow_mut();
        let id = world.instances_mut().allocate(
            ClassId::ModuleScript,
            name,
            InstanceComponent::Script(ScriptComponent {
                source: r#"
                    local reach = if pcall(function() return StudioHost.call("probe", {}) end) then "StudioHost" else "-"
                    return { reach = reach, identity = game:GetService("Scripts"):GetScriptStats().Identity }
                "#
                .into(),
                disabled: false,
                ..Default::default()
            }),
        );
        world.instances_mut().set_origin(id, origin).unwrap();
        world
            .instances_mut()
            .set_parent(id, Some(engine_ui))
            .unwrap();
        id
    };
    module(&world, InstanceOrigin::Authored, "TopbarController");
    module(&world, InstanceOrigin::ToolTrusted, "ToolOwned");

    let verdict = run_under_engine_ui(
        &world,
        &host,
        InstanceOrigin::ToolTrusted,
        r#"
        local engineUI = game:GetService("EngineUI")
        local ok, mine = pcall(require, engineUI.TopbarController)
        local theirs = require(engineUI.ToolOwned)
        _G.verdict = (if ok then "ran:" .. mine.reach else "refused") .. " | " .. theirs.reach .. " " .. theirs.identity
        "#,
    );
    assert_eq!(
        verdict, "refused | StudioHost EngineInternal",
        "the place's module is refused to a tool script; the tool's own is required as the tool"
    );
    assert_no_script_errors(&host, "tool require");
}

#[test]
fn tool_require_preserves_permissions() {
    struct Door;
    impl HostBridge for Door {
        fn invoke(
            &self,
            _: &str,
            _: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            Ok(serde_json::Value::Null)
        }
    }
    let (world, host) = interface_host();
    host.set_host_bridge(std::rc::Rc::new(Door)).unwrap();
    let engine_ui = world
        .borrow()
        .data_model
        .get_service(ClassId::EngineUI)
        .unwrap();
    {
        let mut world = world.borrow_mut();
        let id = world.instances_mut().allocate(
            ClassId::ModuleScript,
            "ToolOwned",
            InstanceComponent::Script(ScriptComponent {
                source: r#"
                    local reach = if pcall(function() return StudioHost.call("probe", {}) end) then "StudioHost" else "-"
                    return { reach = reach, identity = game:GetService("Scripts"):GetScriptStats().Identity }
                "#
                .into(),
                disabled: false,
                ..Default::default()
            }),
        );
        world
            .instances_mut()
            .set_origin(id, InstanceOrigin::ToolTrusted)
            .unwrap();
        world
            .instances_mut()
            .set_parent(id, Some(engine_ui))
            .unwrap();
    }
    let verdict = run_under_engine_ui(
        &world,
        &host,
        InstanceOrigin::Authored,
        r#"
        local module = require(game:GetService("EngineUI").ToolOwned)
        _G.verdict = module.reach .. " " .. module.identity
        "#,
    );
    assert_eq!(
        verdict, "- GameCore",
        "the tool's module runs as the game did the requiring"
    );
}

#[test]
fn loaded_origin_untrusted() {
    let world = WorldRef::new(World::new());
    let (marked, ids) = {
        let mut world = world.borrow_mut();
        let arena = world.instances_mut();
        let mut ids = Vec::new();
        for (name, origin) in [
            ("Authored", InstanceOrigin::Authored),
            ("Default", InstanceOrigin::EngineDefault),
            ("Tool", InstanceOrigin::ToolTrusted),
        ] {
            let id = arena.allocate(
                ClassId::ModuleScript,
                name,
                InstanceComponent::Script(ScriptComponent {
                    source: "return {}".into(),
                    disabled: false,
                    ..Default::default()
                }),
            );
            arena.set_origin(id, origin).unwrap();
            ids.push(id);
        }
        let clone = arena.clone_instance(ids[2]).unwrap();
        (arena.get(clone).unwrap().origin, ids)
    };
    assert_eq!(
        marked,
        InstanceOrigin::Authored,
        "a clone of a trusted script is authored"
    );

    let arena = &world.borrow().data_model.instances;
    let saved = place::save_place(arena).unwrap();
    assert!(
        !saved.contains("ToolTrusted") && !saved.contains("origin"),
        "a saved place must not record where an instance came from"
    );
    let loaded = place::load_place(&saved).unwrap();
    assert!(
        loaded
            .iter()
            .all(|node| node.origin == InstanceOrigin::Authored),
        "everything that comes back from a file is authored"
    );
    let _ = ids;
}

#[test]
fn identity_capabilities_bounded() {
    use crate::api::Capability;
    use crate::scripting::context::ScriptIdentity;

    for held in [Capability::CoreUi, Capability::LocalUser, Capability::Http] {
        assert!(ScriptIdentity::GameCore.holds(held), "{held:?}");
    }
    for refused in [
        Capability::Internal,
        Capability::Debug,
        Capability::TestAutomation,
        Capability::StudioEdit,
    ] {
        assert!(!ScriptIdentity::GameCore.holds(refused), "{refused:?}");
        assert!(!ScriptIdentity::Client.holds(refused), "{refused:?}");
        assert!(!ScriptIdentity::Server.holds(refused), "{refused:?}");
    }
    assert!(ScriptIdentity::EngineInternal.holds(Capability::Internal));
}

#[test]
fn plugin_sandbox_holds_only_bridge() {
    #[derive(Default)]
    struct Recorder(std::cell::RefCell<Vec<(String, serde_json::Value)>>);
    impl HostBridge for Recorder {
        fn invoke(
            &self,
            method: &str,
            payload: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            self.0
                .borrow_mut()
                .push((method.to_owned(), payload.clone()));
            Ok(serde_json::json!({ "echo": method }))
        }
    }
    let recorder = std::rc::Rc::new(Recorder::default());
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world, "Trust").unwrap();
    host.set_host_bridge(recorder.clone()).unwrap();
    host.run_internal(
        r#"
        local sandbox = StudioHost.sandbox
        local results = {}
        -- The editor's own code, handed to the plugin: it runs as the plugin.
        local function reachHost()
            return pcall(StudioHost.call, "project.save")
        end
        local env = setmetatable({
            reachHost = reachHost,
            bridge = sandbox.bridge("acme.tools"),
            task = task,
            pcall = pcall,
            results = results,
            StudioHost = nil,
        }, { __index = function() return nil end })
        local chunk, problem = sandbox.load([[
            results.global = StudioHost == nil
            results.direct = reachHost()
            local _, answer = bridge.call("document.get", { id = 4 })
            results.bridged = answer.echo
            task.spawn(function()
                results.spawned = reachHost()
            end)
            results.loader = pcall(function() return sandbox end)
            return "done", 7
        ]], "acme.tools/src/init.astra", env)
        assert(chunk, problem)
        local status, word, number = sandbox.call(chunk)
        results.status = status
        results.returned = `{word}{number}`
        local bad, message = sandbox.load("return +", "acme.tools/bad.astra", env)
        results.compile = bad == nil and string.find(message, "acme.tools/bad.astra", 1, true) ~= nil
        local failed, why = sandbox.call(function() error("boom") end)
        results.failed = failed == "error" and string.find(why, "boom", 1, true) ~= nil
        results.yielded = sandbox.call(function() task.wait(10) end)
        results.refusedLoad = sandbox.call(function()
            return sandbox.load("return 1", "x", {})
        end) == "error"
        _G.results = results
        "#,
        "PluginSandbox",
    )
    .unwrap();
    assert_no_script_errors(&host, "PluginSandbox");
    host.run_internal(
        r#"
        local r = _G.results
        assert(r.global, "the environment has no StudioHost")
        assert(r.direct == false, "the editor's bridge refuses a plugin")
        assert(r.spawned == false, "and a thread the plugin started")
        assert(r.bridged == "plugins.call", "the plugin's own bridge reaches the host")
        assert(r.status == "ok" and r.returned == "done7", `call answers {r.status} {r.returned}`)
        assert(r.compile, "a compile error names the chunk")
        assert(r.failed, "an error comes back as one")
        assert(r.yielded == "yielded", "a wait parks the thread")
        assert(r.refusedLoad, "a plugin cannot load code of its own")
        "#,
        "PluginSandboxCheck",
    )
    .unwrap();
    assert_no_script_errors(&host, "PluginSandboxCheck");
    let calls = recorder.0.borrow();
    let bridged: Vec<_> = calls
        .iter()
        .filter(|(method, _)| method == "plugins.call")
        .collect();
    assert_eq!(bridged.len(), 1, "{calls:?}");
    assert_eq!(bridged[0].1["plugin"], "acme.tools");
    assert_eq!(bridged[0].1["method"], "document.get");
    assert_eq!(bridged[0].1["payload"]["id"], 4);
    assert!(
        calls.iter().all(|(method, _)| method != "project.save"),
        "the refused calls never reached the host: {calls:?}"
    );
}

#[test]
fn key_handler_attached_by_key_handler_keeps_identity() {
    struct Bridge;
    impl crate::scripting::HostBridge for Bridge {
        fn invoke(
            &self,
            _method: &str,
            _payload: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            Ok(serde_json::Value::Null)
        }
    }
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Trust").unwrap();
    host.set_host_bridge(std::rc::Rc::new(Bridge)).unwrap();
    host.run_internal(
        r#"
        local gui = Instance.new("ScreenGui")
        gui.Parent = game:GetService("Shared")
        local first, second = Instance.new("Frame"), Instance.new("Frame")
        first.Name, second.Name = "First", "Second"
        first.Parent, second.Parent = gui, gui
        first.OnKey = function()
            second.OnKey = function()
                StudioHost.call("project.save")
                return true
            end
            return true
        end
        "#,
        "KeyHandlers",
    )
    .unwrap();
    let press = |name: &str| {
        let element = {
            let world = world.borrow();
            let mut nodes = world.instances().iter();
            nodes.find(|node| node.name == name).unwrap().id
        };
        host.handle_gui_key(element, 32, false, false, false)
    };
    assert_eq!(press("First"), Some(true));
    assert_eq!(press("Second"), Some(true), "{:?}", host.drain_logs());
}

#[test]
fn host_calls_return_failures_as_values() {
    struct Host;
    impl HostBridge for Host {
        fn invoke(
            &self,
            method: &str,
            payload: &serde_json::Value,
        ) -> Result<serde_json::Value, crate::scripting::HostFailure> {
            match method {
                "echo" => Ok(payload.clone()),
                "refuse" => Err(crate::scripting::HostFailure::new(
                    "notCancellable",
                    "a save cannot stop now",
                )
                .with_details(serde_json::json!({ "phase": "writing" }))),
                "huge" => Ok(serde_json::json!({ "id": (1u64 << 53) + 1 })),
                "edge" => Ok(serde_json::json!({ "id": 1u64 << 53 })),
                _ => Err("unknown method".into()),
            }
        }
    }
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world, "Bridge").unwrap();
    host.set_host_bridge(std::rc::Rc::new(Host)).unwrap();
    host.run_internal(
        r#"
        local ok, value = StudioHost.call("echo", { id = 2 ^ 40 + 1, name = "x" })
        assert(ok == true and value.id == 2 ^ 40 + 1 and value.name == "x")
        local refused, failure = StudioHost.call("refuse")
        assert(refused == false and failure.code == "notCancellable", failure.code)
        assert(failure.message == "a save cannot stop now" and failure.details.phase == "writing")
        assert(table.isfrozen(failure), "a failure is a frozen value")
        local plain, why = StudioHost.call("anything")
        assert(plain == false and why.code == "failed" and why.message == "unknown method")
        local huge, inexact = StudioHost.call("huge")
        assert(huge == false and inexact.code == "invalidReply", inexact.code)
        local edge, exact = StudioHost.call("edge")
        assert(edge == true and exact.id == 2 ^ 53)
        _G.bridgeChecked = true
        "#,
        "Bridge",
    )
    .unwrap();
    assert_no_script_errors(&host, "Bridge");
}
