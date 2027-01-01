use super::{assert_no_script_errors, host, run_checked};
use crate::WorldRef;
use crate::instance::ecs::FieldValue;
use crate::instance::{ClassId, InstanceComponent, InstanceId, ScriptComponent};
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::system_phase::INERT_SYSTEM;

const HEALTH: &str = r#"
return Component.define({
    Current = Component.number(100, { min = 0 }),
    Max     = Component.number(100, { min = 1 }),
    Regen   = Component.number(0),
})
"#;

const SPEED: &str = r#"
return Component.define({
    Value = Component.number(1),
})
"#;

fn source_instance(
    world: &WorldRef,
    class: ClassId,
    parent: InstanceId,
    name: &str,
    source: &str,
) -> InstanceId {
    let mut world = world.borrow_mut();
    let id = world.instances_mut().allocate(
        class,
        name,
        InstanceComponent::Script(ScriptComponent {
            source: source.to_owned(),
            disabled: false,
            ..Default::default()
        }),
    );
    world.instances_mut().set_parent(id, Some(parent)).unwrap();
    id
}

fn service(world: &WorldRef, class: ClassId) -> InstanceId {
    world.borrow().data_model.get_service(class).unwrap()
}

fn define(world: &WorldRef, name: &str, source: &str) -> InstanceId {
    let storage = service(world, ClassId::Shared);
    source_instance(world, ClassId::ComponentDefinition, storage, name, source)
}

fn system(world: &WorldRef, name: &str, source: &str) -> InstanceId {
    let parent = service(world, ClassId::Server);
    source_instance(world, ClassId::System, parent, name, source)
}

fn logs(host: &ScriptHost, level: ScriptLogLevel) -> Vec<String> {
    host.drain_logs()
        .into_iter()
        .filter(|log| log.level == level)
        .map(|log| log.message)
        .collect()
}

fn check(host: &ScriptHost, source: &str) {
    run_checked(host, source, "check");
}

#[test]
fn query_returns_matches_in_id_order() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    define(&world, "Speed", SPEED);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local Speed = require(game.Shared.Speed)
        local made = {}
        for i = 1, 5 do
            local model = Instance.new("Object")
            model.Name = "Z" .. i
            model.Parent = world
            model:AddComponent(Vitality, { Current = i * 10 })
            if i % 2 == 1 then
                model:AddComponent(Speed, { Value = i })
            end
            made[i] = model
        end
        made[5]:AddTag("Dead")

        local both = Query.new(Vitality, Speed)
        assert(typeof(both) == "Query")
        local seen = {}
        for instance, health, speed in both do
            table.insert(seen, instance.Name .. ":" .. health.Current .. ":" .. speed.Value)
        end
        assert(table.concat(seen, ",") == "Z1:10:1,Z3:30:3,Z5:50:5", table.concat(seen, ","))

        local alive = Query.new(Vitality):without("Dead")
        assert(alive:count() == 4, alive:count())
        local names = {}
        for _, instance in alive:collect() do
            table.insert(names, instance.Name)
        end
        assert(table.concat(names, ",") == "Z1,Z2,Z3,Z4")

        assert(Query.new("Vitality"):with(Speed):count() == 3, "a string names a component in new")
        assert(Query.new():with("Dead"):count() == 1, "a tag drives on its own")
        assert(Query.new(Vitality):without(Speed):count() == 2)
        assert(Query.new(Vitality):isA("Object"):count() == 5)
        assert(Query.new(Vitality):isA("Folder"):count() == 0)

        local first, health = Query.new(Vitality):first()
        assert(first == made[1] and health.Current == 10)
        assert(Query.new(Speed):with("Nobody"):first() == nil)

        for instance, health in Query.new(Vitality) do
            assert(health == instance:GetComponent(Vitality))
            health.Current -= 1
        end
        assert(made[2]:GetComponent(Vitality).Current == 19)
        "#,
        "Queries",
    );
}

#[test]
fn changed_and_added_relative_to_last_iteration() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local a = Instance.new("Object")
        a:AddComponent(Vitality)
        local b = Instance.new("Object")
        b:AddComponent(Vitality)

        local changed = Query.new(Vitality):changed(Vitality)
        local added = Query.new(Vitality):added(Vitality)
        assert(changed:count() == 2, "everything is new to a new query")
        assert(added:count() == 2)
        assert(changed:count() == 0, "and nothing changed since")
        assert(added:count() == 0)

        a:GetComponent(Vitality).Current = 5
        local c = Instance.new("Object")
        c:AddComponent(Vitality)
        assert(changed:count() == 2, "a's write and c's add")
        assert(added:count() == 1, "only c was added")

        local other = Query.new(Vitality):changed(Vitality)
        assert(other:count() == 3)

        a:GetComponent(Vitality).Current = 6
        b:GetComponent(Vitality).Current = 6
        for _ in changed do
            break
        end
        assert(changed:count() == 0)

        local gone = Query.new(Vitality)
        b:RemoveComponent(Vitality)
        c:Destroy()
        local list, complete = gone:removed()
        assert(complete == true)
        assert(#list == 2 and list[1] == b, #list)
        local again = gone:removed()
        assert(#again == 0)
        "#,
        "ChangeFilters",
    );
}

#[test]
fn query_error_messages() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local Vitality = require(game.Shared.Vitality)
        local function refused(f, text)
            local ok, err = pcall(f)
            assert(not ok, "accepted: " .. text)
            assert(string.find(tostring(err), text, 1, true), tostring(err))
        end
        refused(function() Query.new("Helth") end,
            "there is no component named Helth in this place. Define it with a ComponentDefinition named Helth")
        refused(function() Query.new(42) end,
            "Query.new expects a component: a definition (require(game.Shared.Components.Vitality)) or a component's name (\"Vitality\"), got a number")
        refused(function() Query.new():isA("Object"):count() end,
            "a query needs at least one component or tag to find instances by: a class filter (isA) only narrows what they find. To visit every instance of a class, use world:GetDescendants()")
        refused(function() Query.new(Vitality):isA("Bassepart") end,
            "isA expects a class name such as \"Object\" or \"Folder\", and there is no class named \"Bassepart\"")
        refused(function() Query.new(Vitality):with(12) end,
            "with takes tags as strings (\"Enemy\") and components as their definitions (require(game.Shared.Components.Vitality)), got a number")
        refused(function() Query.new():with("Dead"):removed() end,
            "removed() lists the instances that lost one of the query's components, and this query has none: Query.new(Vitality):removed()")
        assert(tostring(Query.new(Vitality):with("Enemy"):without("Dead"):isA("Object"):changed(Vitality))
            == 'Query(Vitality):with("Enemy"):without("Dead"):isA("Object"):changed(Vitality)')
        "#,
        "QueryErrors",
    );
}

#[test]
fn system_runs_after_phase_handlers() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    system(
        &world,
        "Regen",
        r#"
        local Vitality = require(game.Shared.Vitality)
        local wounded = Query.new(Vitality):without("Dead")
        return System.define({ phase = "Update" }, function(dt)
            table.insert(_G.order, "system")
            for zombie, health in wounded do
                if health.Current < health.Max then
                    health.Current = math.min(health.Max, health.Current + health.Regen * dt)
                end
            end
        end)
        "#,
    );
    run_checked(
        &host,
        r#"
        _G.order = {}
        game:GetService("Time").Update:Connect(function()
            table.insert(_G.order, "signal")
        end)
        local Vitality = require(game.Shared.Vitality)
        local zombie = Instance.new("Object")
        zombie.Parent = world
        zombie:AddComponent(Vitality, { Current = 50, Regen = 60 })
        _G.zombie = zombie
        "#,
        "Setup",
    );
    host.step(0.5);
    host.step(0.5);
    assert_no_script_errors(&host, "frames");
    check(
        &host,
        r#"
        local current = _G.zombie:GetComponent("Vitality").Current
        assert(current == 100, "two frames of regen, clamped to Max: " .. current)
        assert(table.concat(_G.order, ",") == "signal,system,signal,system", table.concat(_G.order, ","))
        "#,
    );
}

fn ordered(name: &str, options: &str) -> String {
    format!(
        r#"
        return System.define({{ {options} }}, function()
            _G.order = _G.order or {{}}
            table.insert(_G.order, "{name}")
        end)
        "#
    )
}

fn assert_ran(host: &ScriptHost, expected: &str) {
    check(
        host,
        &format!(
            r#"
            local order = table.concat(_G.order or {{}}, ",")
            _G.order = {{}}
            assert(order == "{expected}", "ran in the order " .. order)
            "#
        ),
    );
}

fn assert_order(host: &ScriptHost, expected: &str) {
    host.step(1.0 / 60.0);
    assert_ran(host, expected);
}

#[test]
fn system_ordering_constraints() {
    let (world, host) = host();
    system(&world, "C", &ordered("C", "sets = { \"Combat\" }"));
    let a = system(&world, "A", &ordered("A", "after = { \"Combat\" }"));
    let _ = a;
    system(&world, "B", &ordered("B", "sets = { \"Combat\" }"));
    system(&world, "D", &ordered("D", "before = { script.Parent.C }"));
    assert_order(&host, "B,D,C,A");
    assert_order(&host, "B,D,C,A");
}

#[test]
fn system_cycle_isolated() {
    let (world, host) = host();
    system(&world, "A", &ordered("A", "after = { script.Parent.C }"));
    system(&world, "B", &ordered("B", "after = { script.Parent.A }"));
    system(&world, "C", &ordered("C", "after = { script.Parent.B }"));
    system(&world, "D", &ordered("D", "after = { script.Parent.A }"));
    system(&world, "E", &ordered("E", ""));
    host.step(1.0 / 60.0);
    let errors = logs(&host, ScriptLogLevel::Error);
    assert_eq!(
        errors,
        [
            "these Systems each wait for another, so none of them can run first: \
             Server.A → Server.B → Server.C → \
             Server.A. They are stopped until the cycle is broken: remove one of \
             their after/before entries"
        ],
    );
    assert_ran(&host, "D,E");
    assert_order(&host, "D,E");
    let report = host.schedule_report();
    let a = report
        .systems
        .iter()
        .find(|entry| entry.path == "Server.A")
        .expect("A is in the report");
    assert!(
        a.status.starts_with("in a cycle: Server.A →"),
        "{}",
        a.status
    );
}

#[test]
fn invalid_system_edges_warn() {
    let (world, host) = host();
    system(
        &world,
        "Late",
        &ordered(
            "Late",
            "after = { script.Parent.Early, \"Nobody\", game.Shared }",
        ),
    );
    system(
        &world,
        "Early",
        &ordered("Early", "phase = \"BeforeSimulation\""),
    );
    host.step(1.0 / 60.0);
    let warnings = logs(&host, ScriptLogLevel::Warning);
    assert_eq!(
        warnings,
        [
            "Server.Late (Update) lists Server.Early \
             (BeforeSimulation) in `after`: Systems in different phases are already ordered by \
             their phases, so that edge is ignored. Put both in one phase to order them",
            "Server.Late lists the set \"Nobody\" in `after`, and no running \
             System is in it. That ordering is ignored: give a System sets = { \"Nobody\" }, \
             or check the spelling",
            "Server.Late lists Shared in `after`, which is a \
             Shared, not a System. That ordering is ignored: list a running System, \
             or a set name",
        ]
    );
    assert_ran(&host, "Early,Late");
}

#[test]
fn system_interval_passes_elapsed_time() {
    let (world, host) = host();
    system(
        &world,
        "Slow",
        r#"
        return System.define({ interval = 0.25 }, function(dt)
            _G.runs = _G.runs or {}
            table.insert(_G.runs, string.format("%.2f", dt))
        end)
        "#,
    );
    for _ in 0..6 {
        host.step(0.1);
    }
    check(
        &host,
        r#"assert(table.concat(_G.runs, ",") == "0.30,0.30", table.concat(_G.runs, ","))"#,
    );
}

#[test]
fn failing_system_retries_and_reports_once() {
    let (world, host) = host();
    system(
        &world,
        "Broken",
        r#"
        return System.define({}, function()
            _G.tries = (_G.tries or 0) + 1
            error("out of zombies")
        end)
        "#,
    );
    for _ in 0..5 {
        host.step(1.0 / 60.0);
    }
    let errors = logs(&host, ScriptLogLevel::Error);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("System Server.Broken failed: ")
            && errors[0].contains("out of zombies"),
        "{}",
        errors[0]
    );
    check(&host, "assert(_G.tries == 5, _G.tries)");
    let report = host.schedule_report();
    let broken = report
        .systems
        .iter()
        .find(|entry| entry.name == "Broken")
        .unwrap();
    assert_eq!(broken.errors.len(), 1);
    assert_eq!(broken.errors[0].count, 5);
    assert_eq!(broken.status, "Running", "never disabled automatically");
}

#[test]
fn yielding_system_returns_error() {
    let (world, host) = host();
    system(
        &world,
        "Sleepy",
        r#"
        return System.define({}, function()
            _G.before = (_G.before or 0) + 1
            task.wait(1)
            _G.after = true
        end)
        "#,
    );
    for _ in 0..90 {
        host.step(1.0 / 30.0);
    }
    let errors = logs(&host, ScriptLogLevel::Error);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0]
            .contains("run waited (task.wait, WaitForChild, :Wait() or another call that yields)"),
        "{}",
        errors[0]
    );
    check(&host, "assert(_G.before == 90 and _G.after == nil)");
}

#[test]
fn system_enable_toggle() {
    let (world, host) = host();
    let id = system(
        &world,
        "Counter",
        r#"
        _G.starts = (_G.starts or 0) + 1
        return System.define({}, function()
            _G.count = (_G.count or 0) + 1
        end)
        "#,
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    check(&host, "local s = game.Server.Counter; s.Disabled = true");
    host.step(1.0 / 60.0);
    check(&host, "assert(_G.count == 2 and _G.starts == 1, _G.count)");
    check(&host, "game.Server.Counter.Disabled = false");
    host.step(1.0 / 60.0);
    check(&host, "assert(_G.count == 3 and _G.starts == 2, _G.count)");
    check(&host, "game.Server.Counter.Parent = world");
    host.step(1.0 / 60.0);
    check(&host, "assert(_G.count == 3, _G.count)");
    let report = host.schedule_report();
    let counter = report
        .systems
        .iter()
        .find(|entry| entry.instance == Some(id))
        .unwrap();
    assert!(counter.status.contains(INERT_SYSTEM), "{}", counter.status);
}

#[test]
fn define_error_messages() {
    let cases: &[(&str, &str)] = &[
        (
            "return System.define({ phases = \"Render\" }, function() end)",
            "System.define has no option \"phases\". Its options are phase, after, before, sets, parallel, interval",
        ),
        (
            "return System.define({ phase = \"Heartbeat\" }, function() end)",
            "phase must be \"BeforeAnimation\", \"BeforeSimulation\", \"Update\", \"Render\", \"PhysicsStep\" or \"AfterPhysicsStep\", and \"Heartbeat\" is none of them. Heartbeat is Update and Stepped is BeforeSimulation",
        ),
        (
            "return System.define(function() end)",
            "System.define expects an options table first, then the function to run: System.define({ phase = \"Update\" }, function(dt) ... end). It got a function",
        ),
        (
            "return System.define({})",
            "System.define expects the function to run as its second argument: System.define({ ... }, function(dt) ... end). It got a nil",
        ),
        (
            "return System.define({ interval = -1 }, function() end)",
            "interval is the number of seconds between runs, and -1 is not one: use 0 to run every frame, or more",
        ),
        (
            "return System.define({ after = { 5 } }, function() end)",
            "after lists a number: list System instances (script.Parent.Damage) or set names (\"Combat\")",
        ),
        (
            "return System.define({ parallel = true, phase = \"Update\" }, function() end)",
            "a parallel System runs at the parallel barrier, after BeforeSimulation and before physics, so it takes no phase: leave phase out, or set parallel = false",
        ),
        (
            "return System.define({ parallel = true }, function() end)",
            "A System with parallel = true requires the calling script to be inside an ExecutionGroup. Put the script under one and set that group's ExecutionMode to Parallel.",
        ),
        (
            "return System.define({ phase = \"Render\" }, function() end)",
            "Server.Bad asks for phase \"Render\", which runs only on clients, and a System in Server runs on the server. Use Update, or move the System to Client",
        ),
        (
            "return 5",
            "a System's source must return System.define(options, run), and Server.Bad returned a number. End it with: return System.define({ phase = \"Update\" }, function(dt) ... end)",
        ),
    ];
    for (source, expected) in cases {
        let (world, host) = host();
        system(&world, "Bad", source);
        host.step(1.0 / 60.0);
        let errors = logs(&host, ScriptLogLevel::Error);
        assert!(
            errors.iter().any(|error| error.contains(expected)),
            "{source}\nexpected: {expected}\ngot: {errors:?}"
        );
    }
    let (world, host) = host();
    system(&world, "Regen", &ordered("Regen", ""));
    host.run("require(game.Server.Regen)", "require").unwrap();
    let errors = logs(&host, ScriptLogLevel::Error);
    assert!(
        errors.iter().any(|error| error.contains(
            "Regen is a System, and a System cannot be required: the engine runs it. Put code two \
             Systems share in a ModuleScript, and require that"
        )),
        "{errors:?}"
    );
}

#[test]
fn client_system_runs_on_client() {
    let (world, host) = host();
    host.allow_local_scripts();
    let starter = world
        .borrow()
        .data_model
        .get_service(ClassId::Client)
        .unwrap();
    source_instance(
        &world,
        ClassId::System,
        starter,
        "Hud",
        r#"
        return System.define({ phase = "Render" }, function()
            _G.hud = (_G.hud or 0) + 1
        end)
        "#,
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    check(&host, "assert(_G.hud == 2, _G.hud)");
}

const PARALLEL_PLACE: &str = r#"
    local storage = game.Shared
    local function definition(name, source)
        local def = Instance.new("ComponentDefinition")
        def.Name = name
        def.Source = source
        def.Parent = storage
    end
    definition("Vitality", "return Component.define({ Current = Component.number(100, { min = 0 }) })")
    definition("Heat", "return Component.define({ Value = Component.number(0) })")
    local Vitality = require(storage.Vitality)
    local Heat = require(storage.Heat)
    for i = 1, 3 do
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie" .. i
        zombie.Parent = world
        zombie:AddComponent(Vitality, { Current = 50 + i })
        zombie:AddComponent(Heat)
    end

    local function group(name)
        local g = Instance.new("ExecutionGroup")
        g.Name = name
        g.ExecutionMode = Enum.ExecutionMode.Parallel
        g.Parent = game.Server
        return g
    end
    local function system(parent, name, source)
        local s = Instance.new("System")
        s.Name = name
        s.Source = source
        s.Parent = parent
    end
    system(group("Alpha"), "Burn", [[
        local Vitality = require(game.Shared.Vitality)
        local Heat = require(game.Shared.Heat)
        local zombies = Query.new(Vitality, Heat)
        return System.define({ parallel = true }, function()
            for zombie, health, heat in zombies do
                local before = health.Current
                health.Current -= 1
                assert(health.Current == before - 1, "read-your-own-writes")
                heat.Value += 1
            end
        end)
    ]])
    system(group("Beta"), "Mend", [[
        local Vitality = require(game.Shared.Vitality)
        local zombies = Query.new(Vitality)
        return System.define({ parallel = true }, function()
            for zombie, health in zombies do
                health.Current += 3
            end
        end)
    ]])
    local gamma = group("Gamma")
    local script = Instance.new("Script")
    script.Source = [[
        local Heat = require(game.Shared.Heat)
        local zombies = Query.new(Heat)
        game:GetService("Time").BeforeSimulation:ConnectParallel(function()
            for zombie, heat in zombies do
                heat.Value = heat.Value * 2 + 1000
            end
        end)
    ]]
    script.Parent = gamma

    _G.signals = {}
    Vitality.Changed:Connect(function(zombie, field)
        table.insert(_G.signals, zombie.Name .. "." .. field .. "=" .. zombie:GetComponent(Vitality)[field])
    end)
    Heat.Changed:Connect(function(zombie, field)
        table.insert(_G.signals, zombie.Name .. ".Heat=" .. zombie:GetComponent(Heat).Value)
    end)
    game:GetService("Time").Update:Connect(function()
        world:SetAttribute("Signals", table.concat(_G.signals, " "))
    end)
"#;

fn run_parallel_place(threads: usize, frames: usize) -> (Vec<(f64, f64)>, String, Vec<String>) {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap();
    pool.install(|| {
        let (world, host) = host();
        host.run(PARALLEL_PLACE, "place").unwrap();
        for _ in 0..frames {
            host.step(1.0 / 60.0);
        }
        let logged = host.drain_logs();
        let of = |level| -> Vec<String> {
            logged
                .iter()
                .filter(|log| log.level == level)
                .map(|log| log.message.clone())
                .collect()
        };
        let (errors, warnings) = (of(ScriptLogLevel::Error), of(ScriptLogLevel::Warning));
        assert!(errors.is_empty(), "{errors:?}");
        let world = world.borrow();
        let arena = world.instances();
        let health = arena.component_key("Vitality").unwrap();
        let heat = arena.component_key("Heat").unwrap();
        let world_root = world.world_root_id();
        let values = (1..=3)
            .map(|i| {
                let zombie = arena
                    .find_first_child(world_root, &format!("Zombie{i}"), false)
                    .unwrap();
                let number = |key, field| match arena.component_value(zombie, key, field) {
                    Some(FieldValue::Float(value)) => value,
                    other => panic!("{other:?}"),
                };
                (number(health, 0), number(heat, 0))
            })
            .collect();
        let signals = format!("{:?}", arena.attribute(world_root, "Signals"));
        (values, signals, warnings)
    })
}

#[test]
fn parallel_writes_apply_in_order() {
    let frames = 4;
    let one = run_parallel_place(1, frames);
    let expected: Vec<(f64, f64)> = (1..=3)
        .map(|i| (50.0 + f64::from(i) + 3.0 * frames as f64, frames as f64))
        .collect();
    assert_eq!(one.0, expected);
    assert!(
        one.1.contains("Zombie1.Current=") && one.1.contains("Zombie3.Heat="),
        "the change signals fired from the application: {}",
        one.1
    );
    for threads in [2, 8] {
        let other = run_parallel_place(threads, frames);
        assert_eq!(other.0, one.0, "values with {threads} workers");
        assert_eq!(other.1, one.1, "change signals with {threads} workers");
        assert_eq!(other.2, one.2, "warnings with {threads} workers");
    }
    let warnings = one.2;
    assert!(
        warnings.iter().any(|warning| warning
            == "write conflict in Parallel: Server.Alpha.Burn and \
                Server.Beta.Mend each wrote Vitality.Current on World.Zombie1 in \
                one frame, and nothing orders them, so Server.Beta.Mend's value \
                stands. Order them with after/before, or have them write different fields"),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().any(|warning| warning.starts_with(
            "write conflict in Parallel: code in the ExecutionGroup Server.Gamma \
             and Server.Alpha.Burn each wrote Heat.Value"
        )),
        "{warnings:?}"
    );
    assert_eq!(warnings.len(), 2, "said once each: {warnings:?}");
}

#[test]
fn parallel_component_add_remove_rejected() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    run_checked(
        &host,
        r#"
        local g = Instance.new("ExecutionGroup")
        g.ExecutionMode = Enum.ExecutionMode.Parallel
        g.Parent = game.Server
        local s = Instance.new("System")
        s.Name = "Grabby"
        s.Source = [[
            local Vitality = require(game.Shared.Vitality)
            return System.define({ parallel = true }, function()
                world:AddComponent(Vitality)
            end)
        ]]
        s.Parent = g
        "#,
        "place",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    let errors = logs(&host, ScriptLogLevel::Error);
    assert!(
        errors.iter().any(
            |error| error.contains("System Server.ExecutionGroup.Grabby failed")
                && error.contains("AddComponent")
        ),
        "{errors:?}"
    );
}

#[test]
fn unordered_writers_conflict_until_ordered() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    let damage = r#"
        local Vitality = require(game.Shared.Vitality)
        local q = Query.new(Vitality)
        return System.define({ OPTIONS }, function()
            for _, health in q do
                health.Current -= 10
            end
        end)
    "#;
    system(&world, "Poison", &damage.replace("OPTIONS", ""));
    system(&world, "Fire", &damage.replace("OPTIONS", ""));
    check(
        &host,
        r#"
        local zombie = Instance.new("Object")
        zombie.Name = "Zombie"
        zombie.Parent = world
        zombie:AddComponent(require(game.Shared.Vitality))
        "#,
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    let warnings = logs(&host, ScriptLogLevel::Warning);
    assert_eq!(
        warnings,
        ["write conflict in Update: Server.Poison and \
          Server.Fire each wrote Vitality.Current on World.Zombie in one frame, \
          and nothing orders them, so Server.Fire's value stands. Order them with \
          after/before, or have them write different fields"]
    );
    let report = host.schedule_report();
    assert_eq!(report.conflicts.len(), 1);
    assert_eq!(report.conflicts[0].frames, 2);
    assert_eq!(report.conflicts[0].component, "Vitality");
    assert_eq!(report.conflicts[0].field, "Current");

    let (world, host) = super::host();
    define(&world, "Vitality", HEALTH);
    system(&world, "Poison", &damage.replace("OPTIONS", ""));
    system(
        &world,
        "Fire",
        &damage.replace("OPTIONS", "after = { script.Parent.Poison }"),
    );
    check(
        &host,
        "Instance.new('Object', world):AddComponent(require(game.Shared.Vitality))",
    );
    host.step(1.0 / 60.0);
    assert!(logs(&host, ScriptLogLevel::Warning).is_empty());
    assert!(host.schedule_report().conflicts.is_empty());
}

#[test]
fn get_schedule_lists_frame_order() {
    let (world, host) = host();
    define(&world, "Vitality", HEALTH);
    system(
        &world,
        "Regen",
        r#"
        local Vitality = require(game.Shared.Vitality)
        local q = Query.new(Vitality)
        return System.define({ sets = { "Healing" } }, function(dt)
            for _, health in q do
                health.Current += 1
            end
        end)
        "#,
    );
    system(
        &world,
        "Early",
        "return System.define({ phase = \"BeforeAnimation\" }, function() end)",
    );
    check(
        &host,
        r#"
        for i = 1, 3 do
            Instance.new("Object", world):AddComponent(require(game.Shared.Vitality), { Current = 10 })
        end
        "#,
    );
    host.step(1.0 / 60.0);
    check(
        &host,
        r#"
        local schedule = game:GetService("Time"):GetSchedule()
        assert(schedule.Role == "Server", schedule.Role)
        local at = {}
        for index, row in schedule.Systems do
            at[row.Name] = index
        end
        assert(at["BeforeAnimation"] < at["BeforeAnimation systems"])
        assert(at["BeforeAnimation systems"] < at["Early"])
        assert(at["Early"] < at["animations"])
        assert(at["Update systems"] < at["Regen"])
        assert(at["Regen"] < at["request expiry"])
        local regen = schedule.Systems[at["Regen"]]
        assert(regen.Kind == "Astra" and regen.Phase == "Update" and regen.Order == 1)
        assert(regen.Path == "Server.Regen" and regen.Instance == game.Server.Regen)
        assert(regen.Rows == 3, regen.Rows)
        assert(regen.Reads[1] == "Vitality" and regen.Writes[1] == "Vitality.Current")
        assert(regen.Sets[1] == "Healing" and regen.Status == "Running" and regen.TimeMs >= 0)
        local engine = schedule.Systems[at["animations"]]
        assert(engine.Kind == "Engine" and engine.Stage == "Animation" and engine.Path == "")
        assert(#schedule.Conflicts == 0)
        "#,
    );
}
