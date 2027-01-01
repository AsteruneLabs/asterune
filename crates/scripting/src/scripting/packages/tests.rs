use super::*;
use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::instance::InstanceComponent;
use crate::scripting::tests::run_checked;
use crate::scripting::{ScriptHost, ScriptLogLevel};
use crate::serialize;

#[test]
fn package_install_respects_require_paths() {
    let mut world = World::new_with_context(RuntimeContext::Client);
    install_asterune_packages(&mut world);
    let shared = world
        .data_model
        .get_service(crate::instance::ClassId::Shared)
        .unwrap();
    let asterune = world
        .instances()
        .find_first_child(shared, "Asterune", false)
        .unwrap();
    for (package, folder) in [
        ("@asterune/runtime", "Runtime"),
        ("@asterune/astrux", "Astrux"),
        ("@asterune/hooks", "Hooks"),
    ] {
        let top = world
            .instances()
            .find_first_child(asterune, folder, false)
            .unwrap();
        assert_eq!(world.require_alias(package), Some((top, "")), "{package}");
    }
    let signal = RUNTIME.scripts().find(|node| node.path == "Signal");
    assert_eq!(signal.map(|node| node.id), Some("@asterune/runtime/Signal"));
}

#[test]
fn scoped_tasks_ignore_late_results() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world, "scope-http").unwrap();
    host.run_internal(
        r#"
            local R = require("@asterune/runtime")
            _G.owner = R.Scope.new()
            _G.delivered = false
            _G.owner:defer(function()
                game:GetService("Http"):Request({ Url = "https://asterune.test/profile" })
                _G.delivered = true
            end)
        "#,
        "core-scope",
    )
    .unwrap();
    host.step(1.0 / 60.0);
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(requests.len(), 1, "core task lost its identity");
    host.run_internal("_G.owner:close()", "cancel-http")
        .unwrap();
    complete_http(
        &host,
        requests[0].call_id,
        Err("late transport failure".into()),
    );
    host.run("assert(not _G.delivered)", "late-result").unwrap();
    host.run(
        r#"
            local R = require("@asterune/runtime")
            _G.denied = false
            R.Scope.new():defer(function()
                _G.denied = not pcall(function()
                    game:GetService("Http"):Request({ Url = "https://asterune.test/profile" })
                end)
            end)
        "#,
        "client-scope",
    )
    .unwrap();
    host.step(1.0 / 60.0);
    host.run("assert(_G.denied)", "client-check").unwrap();
    assert!(
        crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut()).is_empty(),
        "client gained Core identity"
    );
    assert!(
        host.drain_logs()
            .iter()
            .all(|log| log.level != ScriptLogLevel::Error)
    );
}

#[test]
fn repository_astra_compiles() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    let mut pending: Vec<_> = [
        "engine/assets",
        "engine/dev",
        "services/game-service/assets",
        "tests/places",
    ]
    .iter()
    .map(|path| repo.join(path))
    .collect();
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            pending.extend(
                std::fs::read_dir(path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else {
            files.push(path);
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, |count| count.get());
    let count: usize = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let lua = mlua::Lua::new();
                    let mut count = 0;
                    while let Some(path) =
                        files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                    {
                        if path
                            .extension()
                            .is_some_and(|ext| ext == "astra" || ext == "lua")
                            && !path.to_string_lossy().ends_with(".d.astra")
                        {
                            let source = std::fs::read_to_string(path).unwrap();
                            lua.load(&source)
                                .set_name(path.to_string_lossy())
                                .into_function()
                                .unwrap_or_else(|err| panic!("{}: {err}", path.display()));
                            count += 1;
                        } else if path.extension().is_some_and(|ext| ext == "astx") {
                            let Ok(arena) = serialize::load_astx(&std::fs::read(path).unwrap())
                            else {
                                continue;
                            };
                            for node in arena.iter() {
                                if let InstanceComponent::Script(script) = &node.component {
                                    lua.load(&script.source)
                                        .set_name(format!("{}:{}", path.display(), node.name))
                                        .into_function()
                                        .unwrap_or_else(|err| {
                                            panic!("{} ({}): {err}", path.display(), node.name)
                                        });
                                    count += 1;
                                }
                            }
                        }
                    }
                    count
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().expect("a compile worker panicked"))
            .sum()
    });
    assert!(count >= 280, "incomplete Astra discovery: {count}");
    eprintln!("compiled {count} repository Astra files");
}

#[test]
fn astrux_owns_effects_and_subscriptions() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-lifetime").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local R = require("@asterune/runtime")
            local store = R.Store.create({ value = 1 })
            local signal = R.Signal.new()
            local cleanups, events = 0, 0
            local function View()
                local state = Hooks.useStore(store)
                Hooks.useScopedEffect(function(scope)
                    scope:connect(signal, function() events += 1 end)
                    scope:add(function() cleanups += 1 end)
                end, { state.value })
                return A.h("TextLabel", { Name = "Value", Text = tostring(state.value) })
            end
            local parent = Instance.new("ScreenGui")
            local root = A.mount(Hooks.createElement(View), parent)
            assert(parent.Value.Text == "1")
            assert(signal:Count() == 1)
            store.batch(function() store.set({ value = 2 }); store.set({ value = 3 }) end)
            assert(parent.Value.Text == "3" and cleanups == 1)
            signal:Fire()
            assert(events == 1)
            local disposed = false
            root.scope:add(function() disposed = true end)
            root:unmount()
            root:unmount()
            assert(disposed and cleanups == 2 and signal:Count() == 0)
            store.set({ value = 4 })
            assert(not parent:FindFirstChild("Value"))
            assert(not pcall(function() root:render(Hooks.createElement(View)) end))
        "#,
        "astrux-lifetime",
    );
}

#[test]
fn astrux_accepts_component_specs_as_children() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-specs").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            local function Card(props)
                return h("Frame", { Name = "Card" }, {
                    Corner { Radius = UDim.new(0, props.radius) },
                    if props.outlined then Stroke { Thickness = 2 } else nil,
                    h("TextLabel", { Name = "Title", Text = "Hi" }),
                })
            end
            local parent = Instance.new("ScreenGui")
            local root = A.mount(h(Card, { radius = 8, outlined = true }), parent)
            local card = parent.Card
            assert(card:GetComponent(Corner).Radius == UDim.new(0, 8))
            assert(card:GetComponent(Stroke).Thickness == 2)
            assert(card.Title.Text == "Hi")
            root:render(h(Card, { radius = 12, outlined = false }))
            assert(card:GetComponent(Corner).Radius == UDim.new(0, 12), "a spec's change reaches its component")
            assert(not card:HasComponent(Stroke), "a spec no longer given takes its component off")
            root:unmount()
        "#,
        "astrux-specs",
    );
}

#[test]
fn astrux_accepts_builtin_components_as_props() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-component-props").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            local function Ball(props)
                return h("Object", {
                    Name = "Ball",
                    [Geometry] = { Shape = Enum.Shape.Ball, Size = Vector3.new(2, 2, 2) },
                    [Renderable] = if props.drawn then { Color = props.color } else nil,
                })
            end
            local parent = Instance.new("Folder")
            local root = A.mount(h(Ball, { drawn = true, color = Color.new(1, 0, 0) }), parent)
            local ball = parent.Ball
            assert(ball:GetComponent(Geometry).Size == Vector3.new(2, 2, 2), "the Geometry prop is added")
            assert(ball:GetComponent(Renderable).Color == Color.new(1, 0, 0), "with its fields")
            root:render(h(Ball, { drawn = true, color = Color.new(0, 0, 1) }))
            assert(ball:GetComponent(Renderable).Color == Color.new(0, 0, 1), "a changed field reaches it")
            root:render(h(Ball, { drawn = false }))
            assert(not ball:HasComponent(Renderable), "a component no longer given comes off")
            root:unmount()
        "#,
        "astrux-component-props",
    );
}

#[test]
fn astrux_defers_reentrant_render() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-reentrant").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            local parent = Instance.new("ScreenGui")
            local root = A.createRoot(parent)
            local function Closer(props)
                Hooks.useEffect(function()
                    return function()
                        -- Unmounting draws the root again, as a Select
                        -- closing its popover does.
                        root:render(h("Frame", { Name = "Closed" }))
                    end
                end, {})
                return h("Frame", { Name = "Open" }, { h("TextLabel", { key = "label", Name = "Label" }) })
            end
            root:render(h(Closer, {}))
            assert(parent:FindFirstChild("Open"), "the first element is drawn")
            root:render(h("TextLabel", { Name = "Other" }))
            assert(parent:FindFirstChild("Closed"), "the element asked for during the draw wins")
            assert(not parent:FindFirstChild("Open"), "the old tree is gone")
            assert(not parent:FindFirstChild("Other"), "drawn over by the later element")
            root:unmount()
        "#,
        "astrux-reentrant",
    );
}

#[test]
fn astrux_nil_root_clears_output() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-nil-render").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local h = A.h
            local parent = Instance.new("ScreenGui")
            local root = A.createRoot(parent)
            root:render(h("Frame", { Name = "Open" }))
            assert(parent:FindFirstChild("Open"), "the element is drawn")
            root:render(nil)
            assert(not parent:FindFirstChild("Open"), "nil takes it down")
            root:render(h("Frame", { Name = "Again" }))
            assert(parent:FindFirstChild("Again"), "the root draws again")
            root:unmount()
        "#,
        "astrux-nil-render",
    );
}

#[test]
fn astrux_memo_skips_unchanged_props_and_keeps_state_alive() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-memo").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            local renders = { leaf = 0, counter = 0, deep = 0 }
            local Leaf = Hooks.memo(function(props)
                renders.leaf += 1
                return h("TextLabel", { Name = "Leaf", Text = props.text })
            end)
            local setCount
            local Counter = function()
                local count, set = Hooks.useState(0)
                setCount = set
                renders.counter += 1
                return h("TextLabel", { Name = "Count", Text = tostring(count) })
            end
            local Shell = Hooks.memo(function()
                return h("Frame", { Name = "Shell" }, { h(Counter, { key = "counter" }) })
            -- A memo whose props never change, around a component with state.
            end)
            local Deep = Hooks.memo(function(props)
                renders.deep += 1
                return h("TextLabel", { Name = "Deep", Text = props.row.name })
            end, Hooks.deepEqual)
            local function App(props)
                return h("Frame", { Name = "App" }, {
                    h(Leaf, { key = "leaf", text = props.text }),
                    h(Shell, { key = "shell" }),
                    h(Deep, { key = "deep", row = { name = props.text } }),
                })
            end
            local parent = Instance.new("ScreenGui")
            local root = A.createRoot(parent)
            root:render(h(App, { text = "a" }))
            assert(renders.leaf == 1 and renders.counter == 1 and renders.deep == 1)
            root:render(h(App, { text = "a" }))
            assert(renders.leaf == 1, "equal props: the leaf is not drawn again")
            assert(renders.counter == 1, "nor anything under a memo whose props held")
            assert(renders.deep == 1, "a fresh table equal all the way down is equal")
            root:render(h(App, { text = "b" }))
            assert(renders.leaf == 2 and renders.deep == 2 and parent.App.Leaf.Text == "b")
            setCount(5)
            assert(renders.counter == 2, "state under a skipped memo still renders")
            assert(parent.App.Shell.Count.Text == "5")
            assert(renders.leaf == 2, "and the root's other memos stay skipped")
            root:render(h(App, { text = "b" }))
            assert(renders.counter == 2 and parent.App.Shell.Count.Text == "5")
            root:render(h(App, { text = "c", }))
            assert(parent.App.Shell.Count.Text == "5", "state survives its memo being skipped")
            root:unmount()
            setCount(9)
            assert(renders.counter == 2, "an unmounted component's state renders nothing")
            assert(Hooks.deepEqual({ 1, { 2 } }, { 1, { 2 } }))
            assert(not Hooks.deepEqual({ 1, { 2 } }, { 1, { 3 } }))
            assert(not Hooks.deepEqual({ a = 1 }, { a = 1, b = 2 }))
            local f = function() end
            assert(Hooks.shallowEqual({ f = f, children = { 1 } }, { f = f, children = { 1 } }))
            assert(not Hooks.shallowEqual({ f = f }, { f = function() end }))
        "#,
        "astrux-memo",
    );
}

#[test]
fn runtime_primitives() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "runtime-tests").unwrap();
    host.run(
        include_str!("../../../../../engine/assets/scripts/runtime/Runtime.spec.astra"),
        "runtime-tests",
    )
    .unwrap();
    for _ in 0..120 {
        host.step(1.0 / 60.0);
    }
    host.run(
        "assert(_G.runtimeAsyncComplete, 'async runtime tests did not finish')",
        "runtime-check",
    )
    .unwrap();
    let logs = host.drain_logs();
    assert!(
        logs.iter().all(|log| log.level != ScriptLogLevel::Error),
        "{logs:?}"
    );
    let cleanup_warnings = logs
        .iter()
        .filter(|log| log.message.contains("Scope cleanup failed"))
        .count();
    assert_eq!(
        cleanup_warnings, 1,
        "only the deliberately failing disposer should warn"
    );
}

#[test]
fn astrux_events_track_callbacks() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "astrux-events").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local gui = Instance.new("ScreenGui")
            gui.Parent = game:GetService("Shared")
            local root = A.createRoot(gui)
            _G.eventTestRoot = root
            _G.eventTestGui = gui
            for version = 1, 50 do
                root:render(A.h("TextButton", {
                    Name = "EventTarget",
                    [A.Event.Activated] = function()
                        gui.EventTarget:SetAttribute("Version", version)
                    end,
                }))
            end
        "#,
        "event-setup",
    );
    let id = world
        .borrow()
        .instances()
        .iter()
        .find(|n| n.name == "EventTarget")
        .unwrap()
        .id;
    host.fire_gui_signal(id, "Activated");
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local root = _G.eventTestRoot
            local button = _G.eventTestGui.EventTarget
            assert(button:GetAttribute("Version") == 50, "stale or missing callback")
            local A = require("@asterune/astrux")
            root:render(A.h("TextButton", { Name = "EventTarget" }))
            button:SetAttribute("Version", 0)
        "#,
        "event-remove",
    );
    host.fire_gui_signal(id, "Activated");
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            assert(_G.eventTestGui.EventTarget:GetAttribute("Version") == 0)
            _G.eventTestRoot:unmount()
        "#,
        "event-verify",
    );
}

#[test]
fn astrux_requirable_by_package_name() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    install_asterune_packages(&mut world);

    let count = |name: &str| {
        world
            .instances()
            .iter()
            .filter(|node| node.name == name && !node.destroyed)
            .count()
    };
    assert_eq!(count("Astrux"), 1);
    assert_eq!(count("Reconciler"), 1);
    assert_eq!(count("Hooks"), 1);

    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "packages").unwrap();
    run_checked(
        &host,
        r#"
            local Astrux = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            assert(type(Astrux.h) == "function", "no h")
            assert(Astrux.useState == nil, "positional hooks are their own package")
            assert(type(Hooks.createElement) == "function" and type(Hooks.useState) == "function", "no hooks")
            local gui = Instance.new("ScreenGui")
            gui.Parent = game:GetService("Shared")
            local root = Astrux.mount(
                Astrux.h("Frame", { Name = "Mounted" }),
                gui
            )
            assert(gui:FindFirstChild("Mounted"), "Astrux mounted nothing")
            root:unmount()
            assert(not gui:FindFirstChild("Mounted"), "unmount left the tree behind")
            "#,
        "astrux-smoke",
    );
}

#[allow(dead_code)]
fn complete_http(
    host: &crate::scripting::host::setup::ScriptHost,
    call_id: u64,
    result: Result<crate::session::HttpResponse, String>,
) {
    host.world_ref()
        .borrow_mut()
        .complete_http_request(call_id, result);
    host.resume_http_requests();
}

#[test]
fn astrux_key_replacement_releases_refs_and_fields() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world, "astrux-keyed").unwrap();
    run_checked(
        &host,
        r#"
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            local parent = Instance.new("ScreenGui")
            local root = A.createRoot(parent, "Keyed", { localState = true })
            local setKey
            local function Rounded()
                local key, set = Hooks.useState("a")
                setKey = set
                return h(Corner, { key = key, Radius = UDim.new(0, if key == "a" then 4 else 9) })
            end
            root:render(h("Frame", { Name = "Box" }, { h(Rounded, {}) }))
            local box = parent.Box
            assert(box:GetComponent(Corner).Radius == UDim.new(0, 4))
            setKey("b")
            assert(box:GetComponent(Corner).Radius == UDim.new(0, 9), "the replacement's radius")
            root:unmount()

            local first, second = A.ref<<ComponentHandle>>(), A.ref<<ComponentHandle>>()
            local other = A.createRoot(Instance.new("ScreenGui"))
            other:render(h("Frame", { Name = "Box" }, { h(Corner, { key = "c", [A.Ref] = first }) }))
            assert(first.current ~= nil, "the first ref is set")
            other:render(h("Frame", { Name = "Box" }, { h(Corner, { key = "c", [A.Ref] = second }) }))
            assert(first.current == nil, "a ref given up is let go of")
            other:unmount()
            assert(second.current == nil, "and the last one on unmount")

            local props = Instance.new("ScreenGui")
            local third = A.createRoot(props)
            third:render(h("Frame", { Name = "Box", [Corner] = { Radius = UDim.new(0, 9) } }))
            third:render(h("Frame", { Name = "Box", [Corner] = {} }))
            assert(props.Box:GetComponent(Corner).Radius ~= UDim.new(0, 9), "a field no longer given resets")
            third:unmount()
        "#,
        "astrux-keyed",
    );
}

#[test]
fn astrux_setup_components() {
    let mut world = World::new_with_context(RuntimeContext::Server);
    install_asterune_packages(&mut world);
    let host = ScriptHost::new(WorldRef::new(world), "astrux-setup").unwrap();
    run_checked(&host, include_str!("astrux_setup.astra"), "astrux-setup");
}

#[test]
#[ignore = "manual element creation benchmark"]
fn astrux_row_creation_benchmark() {
    let mut world = World::new();
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new(world.clone(), "astrux-benchmark").unwrap();
    run_checked(
        &host,
        r#"
            --!strict
            local A = require("@asterune/astrux")
            local Hooks = require("@asterune/hooks")
            local h = Hooks.createElement
            type RowProps = { key: number, text: string }
            local function row(props: RowProps)
                return h("TextLabel", { Text = props.text })
            end

            local function measure(name: string, make: (RowProps) -> A.Element)
                local samples: { number } = {}
                for sample = 1, 7 do
                    local start = os.clock()
                    for _ = 1, 100 do
                        local rows: { A.Element } = table.create(1000)
                        for index = 1, 1000 do
                            rows[index] = make({ key = index, text = "Row" })
                        end
                    end
                    local rate = 100 / (os.clock() - start)
                    if sample > 2 then
                        table.insert(samples, rate)
                    end
                end
                table.sort(samples)
                world:SetAttribute(name, samples[3])
            end

            measure("legacy", function(props: RowProps): A.Element
                return h(row, props)
            end)
            measure("setup", A.component<<RowProps>>("Row", function()
                return row
            end))
            measure("view", A.view<<RowProps>>("Row", row))
        "#,
        "astrux-benchmark",
    );
    let world = world.borrow();
    for name in ["legacy", "setup", "view"] {
        let rate = world
            .instances()
            .attribute(world.world_root_id(), name)
            .unwrap();
        eprintln!("Astrux {name}: {rate:?} elements/ms (median of five)");
    }
}

#[test]
fn package_modules_require_by_name_and_keep_to_permissions() {
    use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
    let world = WorldRef::new(World::new());
    {
        let mut world = world.borrow_mut();
        let module = |world: &mut World, parent, name: &str, source: &str| {
            let id = world.instances_mut().allocate(
                ClassId::ModuleScript,
                name,
                InstanceComponent::Script(ScriptComponent {
                    source: source.to_owned(),
                    ..Default::default()
                }),
            );
            let _ = world.instances_mut().set_parent(id, Some(parent));
        };
        let mut arena_world = World::new();
        let shared = arena_world.data_model.get_service(ClassId::Shared).unwrap();
        module(&mut arena_world, shared, "init", "return 'grapple'");
        module(&mut arena_world, shared, "Hook", "return { name = 'hook' }");
        module(
            &mut arena_world,
            shared,
            "Net",
            "return function() return game:GetService('Http') end",
        );
        module(
            &mut arena_world,
            shared,
            "Save",
            "return function() return game:GetService('Storage') end",
        );
        let astx = serialize::save_astx(arena_world.instances()).unwrap();
        crate::game::mount_packages(
            &mut world,
            &[crate::game::BundlePackage {
                name: "@me/grapple".into(),
                version: "1.0.0".into(),
                permissions: vec!["http".into()],
                settings: serde_json::json!({}),
                astx,
                features: Vec::new(),
                native: Vec::new(),
                off: Vec::new(),
            }],
        );
    }
    let host = ScriptHost::new(world, "packages").unwrap();
    run_checked(
        &host,
        r#"
            assert(require("@me/grapple") == "grapple")
            assert(require("@me/grapple/Hook").name == "hook")
            assert(require("@me/grapple/Net")() ~= nil, "it declared http")
            local ok, err = pcall(require("@me/grapple/Save"))
            assert(not ok and string.find(tostring(err), 'did not declare the "storage" permission'), tostring(err))
            assert(game:GetService("Storage") ~= nil, "the game's own code may")
            assert(not pcall(require, "@me/grapple/Nope"))
        "#,
        "game",
    );
}

#[test]
fn menu_entries_are_added_pressed_and_owned_by_features() {
    use crate::instance::{ClassId, InstanceComponent, ScriptComponent};
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "menu").unwrap();
    run_checked(
        &host,
        r#"
            local EngineUI = game:GetService("UI")
            _G.pressed = 0
            EngineUI:AddMenuEntry({ Id = "b", Text = "Second", Order = 2, Activated = function() _G.pressed += 1 end })
            EngineUI:AddMenuEntry({ Id = "a", Text = "First", Order = 1 })
            local entries = EngineUI:GetMenuEntries()
            assert(#entries == 2 and entries[1].Id == "a" and entries[2].Text == "Second")
            EngineUI:PressMenuEntry("b")
            assert(not pcall(function() game:GetService("Players"):AddMenuEntry({ Id = "x" }) end))
            EngineUI:Notify({ Message = "Round starts", Severity = "success" })
            assert(not pcall(function() EngineUI:Notify({ Message = "x", Severity = "loud" }) end))
            EngineUI:SetLoadingScreen("loading")
            assert(EngineUI:GetLoadingScreen() == "loading")
        "#,
        "game",
    );
    {
        let world = world.borrow();
        let notices: Vec<_> = world.notices().since(0).collect();
        assert_eq!(notices.len(), 1);
        assert_eq!(
            (notices[0].category.as_str(), notices[0].severity.as_str()),
            ("game", "success")
        );
    }
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local EngineUI = game:GetService("UI")
            assert(_G.pressed == 1, "pressed once, run once")
            assert(EngineUI:RemoveMenuEntry("a"))
            assert(#EngineUI:GetMenuEntries() == 1)
        "#,
        "game",
    );

    let folder = {
        let mut world = world.borrow_mut();
        let client = world.data_model.get_service(ClassId::Client).unwrap();
        let folder_in = |world: &mut World, parent, name: &str| {
            let id = world
                .instances_mut()
                .allocate(ClassId::Folder, name, InstanceComponent::None);
            let _ = world.instances_mut().set_parent(id, Some(parent));
            id
        };
        let features = folder_in(&mut world, client, "Features");
        let scope = folder_in(&mut world, features, "@me");
        let package = folder_in(&mut world, scope, "kit");
        let feature = folder_in(&mut world, package, "hud");
        let module = world.instances_mut().allocate(
            ClassId::ModuleScript,
            "Menu",
            InstanceComponent::Script(ScriptComponent {
                source: "return function() game:GetService('UI'):AddMenuEntry({ Id = 'kit', Text = 'Kit' }) end"
                    .to_owned(),
                ..Default::default()
            }),
        );
        let _ = world.instances_mut().set_parent(module, Some(feature));
        feature
    };
    run_checked(
        &host,
        r#"
            local EngineUI = game:GetService("UI")
            require(game:GetService("Client").Features["@me"].kit.hud.Menu)()
            assert(#EngineUI:GetMenuEntries() == 2)
        "#,
        "game",
    );
    let _ = world.borrow_mut().instances_mut().destroy(folder);
    run_checked(
        &host,
        r#"assert(#game:GetService("UI"):GetMenuEntries() == 1, "the feature's entry went with it")"#,
        "game",
    );
}

#[test]
fn astrux_key_down_uses_element_handler() {
    let mut world = World::new_with_context(RuntimeContext::Client);
    install_asterune_packages(&mut world);
    let world = WorldRef::new(world);
    let host = ScriptHost::new_client(world.clone(), "packages").unwrap();
    run_checked(
        &host,
        r#"
            local Astrux = require("@asterune/astrux")
            Heard = {}
            local gui = Instance.new("ScreenGui")
            gui.Parent = game:GetService("Shared")
            local function list(withKeys: boolean)
                return Astrux.h("Frame", {
                    Name = "List",
                    [Astrux.Event.KeyDown] = if withKeys
                        then function(key: Enum.KeyCode, modifiers)
                            table.insert(Heard, `{key.Name}:{modifiers.Ctrl}{modifiers.Shift}{modifiers.Alt}`)
                            return key == Enum.KeyCode.Down
                        end
                        else nil,
                })
            end
            KeyRoot = Astrux.mount(list(true), gui)
            ListFrame = gui:FindFirstChild("List")
            assert(type(ListFrame.OnKey) == "function")
            Rerender = function(withKeys) KeyRoot:render(list(withKeys)) end
            local plain = Instance.new("TextButton")
            plain.Name = "Plain"
            plain.Parent = gui
            plain.OnKey = function() error("boom") end
            assert(not pcall(function() plain.OnKey = 5 end))
            "#,
        "astrux-key-down",
    );
    let find = |name: &str| {
        world
            .borrow()
            .instances()
            .iter()
            .find(|node| node.name == name && !node.destroyed)
            .unwrap()
            .id
    };
    let (list, plain) = (find("List"), find("Plain"));
    assert!(host.has_key_handlers());
    assert_eq!(
        host.handle_gui_key(list, 274, false, true, false),
        Some(true)
    );
    assert_eq!(
        host.handle_gui_key(list, 273, true, false, false),
        Some(false)
    );
    assert_eq!(
        host.handle_gui_key(plain, 32, false, false, false),
        Some(false),
        "an error does not take it"
    );
    let logs = host.drain_logs();
    assert!(
        logs.iter().any(|log| log.message.contains("boom")),
        "{logs:?}"
    );
    run_checked(
        &host,
        r#"
            assert(table.concat(Heard, " ") == "Down:falsetruefalse Up:truefalsefalse", table.concat(Heard, " "))
            Rerender(false)
            assert(ListFrame.OnKey == nil, "a dropped prop lets go of the key")
            "#,
        "astrux-key-down-heard",
    );
    assert_eq!(host.handle_gui_key(list, 274, false, false, false), None);
}
