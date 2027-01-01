use glam::Vec3;

use crate::gui;
use crate::instance::object::ComponentKind;
use crate::instance::{ClassId, ComponentClass, InstanceId};
use crate::phase;
use crate::phase::PhaseGuard;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::parallel::groups::ParallelBarrierStats;
use crate::scripting::parallel::shared_table::{Repr, SharedKey, SharedTable, SharedValue};
use crate::scripting::tests::{assert_no_script_errors, host, run_checked};
use crate::world::World;

fn parallel_group(host: &ScriptHost, name: &str, source: &str) {
    host.run(
        &format!(
            r#"
                local group = Instance.new("ExecutionGroup")
                group.Name = "{name}"
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = world
                local script = Instance.new("Script")
                script.Name = "Worker"
                script.Source = [==[{source}]==]
                script.Parent = group
                "#
        ),
        "make-group",
    )
    .unwrap();
}

#[test]
fn desynchronize_resumes_same_frame() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Workers",
        r#"
            _G.phases = {}
            table.insert(_G.phases, "serial-start")
            task.desynchronize()
            table.insert(_G.phases, "parallel")
            task.synchronize()
            table.insert(_G.phases, "serial-end")
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "parallel");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 1, "one group had work");
    assert_eq!(stats.items, 1, "one desynchronized thread");
    assert_eq!(stats.resynchronized, 1, "and it came back the same frame");
}

#[test]
fn desynchronize_outside_group_returns_error() {
    let (_world, host) = host();
    host.run("task.desynchronize()", "loose").unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("inside an ExecutionGroup")),
        "expected the refusal to name the fix, got {errors:?}"
    );
}

#[test]
fn serial_group_rejects_desynchronize() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Name = "Quiet"
            group.Parent = world
            local worker = Instance.new("Script")
            worker.Source = "task.desynchronize()"
            worker.Parent = group
            "#,
        "serial-group",
    );
    host.step_simulation(1.0 / 60.0);
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("'Quiet'") && error.contains("Serial")),
        "expected the group to be named in the refusal, got {errors:?}"
    );
}

fn parallel_errors(source: &str) -> Vec<String> {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    parallel_group(&host, "Workers", source);
    host.step_simulation(1.0 / 60.0);
    host.drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect()
}

#[track_caller]
fn assert_parallel_refuses(source: &str, needle: &str) {
    let errors = parallel_errors(source);
    assert!(
        errors.iter().any(|error| error.contains(needle)),
        "expected a refusal mentioning {needle:?}, got {errors:?}"
    );
}

#[test]
fn parallel_property_write_rejected() {
    assert_parallel_refuses(
        r#"
            local brick = Object.block()
            brick:RemoveComponent(RigidBody)
            brick.Parent = world
            task.desynchronize()
            brick:GetComponent(Renderable).Transparency = 0.5
            "#,
        "Renderable.Transparency cannot be written in the parallel phase",
    );
}

#[test]
fn parallel_reparent_and_destroy_rejected() {
    assert_parallel_refuses(
        r#"
            local brick = Object.block()
            brick.Parent = world
            task.desynchronize()
            brick.Parent = nil
            "#,
        "Object.Parent cannot be written in the parallel phase",
    );
    assert_parallel_refuses(
        r#"
            local brick = Object.block()
            brick.Parent = world
            task.desynchronize()
            brick:Destroy()
            "#,
        "Object.Destroy cannot be called in the parallel phase",
    );
}

#[test]
fn parallel_instance_new_rejected() {
    assert_parallel_refuses(
        r#"
            task.desynchronize()
            Object.block()
            "#,
        "cannot run in the parallel phase",
    );
}

#[test]
fn unaudited_method_error_message() {
    use crate::api::{MemberKind, ThreadSafety, thread_safety};

    let unannotated = thread_safety("World", "NobodyHasAuditedThis", MemberKind::Method);
    assert_eq!(unannotated, ThreadSafety::Unaudited);
    assert!(!unannotated.readable_in_parallel(), "refused in parallel");
    assert!(
        unannotated.refusal().contains("has not been audited"),
        "the unaudited wording, got {:?}",
        unannotated.refusal()
    );
    assert!(
        !ThreadSafety::SerialOnly
            .refusal()
            .contains("has not been audited"),
        "SerialOnly must not borrow the unaudited wording"
    );
}

#[test]
fn mutating_getters_rejected_in_parallel() {
    assert_parallel_refuses(
        r#"
            task.desynchronize()
            game:GetService("Stats"):GetMemoryUsageMb()
            "#,
        "Stats.GetMemoryUsageMb cannot be called in the parallel phase",
    );
    assert_parallel_refuses(
        r#"
            task.desynchronize()
            game:GetService("Http"):GenerateGUID()
            "#,
        "Http.GenerateGUID cannot be called in the parallel phase",
    );
    assert_parallel_refuses(
        r#"
            local brick = Object.block()
            brick.Parent = world
            task.desynchronize()
            brick:GetComponent(Geometry):GetMesh()
            "#,
        "Geometry.GetMesh cannot be called in the parallel phase",
    );
}

#[test]
fn model_reads_parallel_moves_serial() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local model = Instance.new("Object")
            model.Name = "Rig"
            local brick = Object.block()
            brick:RemoveComponent(RigidBody)
            brick:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
            brick.Parent = model
            model.Parent = world
            "#,
        "rig",
    );
    parallel_group(
        &host,
        "Measurers",
        r#"
            local model = world:FindFirstChild("Rig")
            task.desynchronize()
            local _, size = model:GetBoundingBox()
            local pivot = model.Transform
            task.synchronize()
            _G.measured = size.X > 0 and pivot ~= nil
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "model reads in parallel");

    let errors = parallel_errors(
        r#"
            local model = Instance.new("Object")
            local brick = Object.block()
            brick.Parent = model
            model.Parent = world
            task.desynchronize()
            model:PivotTo(Transform.new(0, 10, 0))
            "#,
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("Object.PivotTo cannot be called in the parallel phase")),
        "expected PivotTo to be refused, got {errors:?}"
    );
    assert!(
        !errors
            .iter()
            .any(|error| error.contains("has not been audited")),
        "PivotTo is audited; it must not report as unaudited: {errors:?}"
    );
}

#[test]
#[cfg(feature = "terrain")]
fn terrain_reads_parallel_writes_serial() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Ground",
        r#"
            local terrain = world.Terrain
            task.desynchronize()
            local height = terrain:GetHeight(8, 8)
            local distance = terrain:Sample(Vector3.new(8, 8, 8))
            task.synchronize()
            _G.ground = { height = height, distance = distance }
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "terrain reads in parallel");

    assert_parallel_refuses(
        r#"
            task.desynchronize()
            world.Terrain:FillBall(Vector3.new(0, 0, 0), 4, Enum.Material.Grass)
            "#,
        "Terrain.FillBall cannot be called in the parallel phase",
    );
}

#[test]
fn parallel_reads_and_queries_allowed() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local floor = Object.block()
            floor.Name = "Floor"
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(64, 4, 64)
            floor.Position = Vector3.new(0, -2, 0)
            floor.Parent = world
            "#,
        "floor",
    );
    parallel_group(
        &host,
        "Scanners",
        r#"
            task.desynchronize()
            local hit = world:Raycast(Vector3.new(0, 20, 0), Vector3.new(0, -60, 0))
            local name = world:FindFirstChild("Floor").Name
            local children = #world:GetChildren()
            task.synchronize()
            _G.result = { hit = hit ~= nil, name = name, children = children }
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "parallel reads");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.resynchronized, 1, "the worker came back to serial");
}

#[test]
fn shared_table_crosses_groups_and_rejects_unownable() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local board = SharedTable.new({ hits = 0, label = "start" })
            board.where = Vector3.new(1, 2, 3)
            SharedTable.increment(board, "hits", 5)
            SharedTable.increment(board, "hits", 2)
            _G.hits = board.hits
            _G.label = board.label
            _G.x = board.where.X
            _G.size = SharedTable.size(board)

            local nested = SharedTable.new({ inner = SharedTable.new({ deep = 1 }) })
            _G.deep = nested.inner.deep

            local ok, err = pcall(function()
                board.brick = Object.block()
            end)
            _G.refused = not ok and string.find(tostring(err), "cannot hold") ~= nil

            local frozen = SharedTable.cloneAndFreeze(board)
            _G.isFrozen = SharedTable.isFrozen(frozen)
            local okFrozen = pcall(function()
                frozen.hits = 99
            end)
            _G.frozenRefused = not okFrozen
            "#,
        "shared-table",
    );
    let checks = [
        ("hits", "7"),
        ("label", "start"),
        ("x", "1"),
        ("deep", "1"),
        ("refused", "true"),
        ("isFrozen", "true"),
        ("frozenRefused", "true"),
    ];
    for (name, expected) in checks {
        let value: String = host
            .lua
            .load(format!("return tostring(_G.{name})"))
            .eval::<String>()
            .unwrap();
        assert_eq!(value, expected, "_G.{name}");
    }
}

#[test]
fn parallel_results_applied_serially_via_shared_table() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local brick = Object.block()
            brick.Name = "Target"
            brick:RemoveComponent(RigidBody)
            brick.Parent = world
            "#,
        "setup",
    );
    parallel_group(
        &host,
        "Solvers",
        r#"
            local board = SharedTable.registry("solver")
            task.desynchronize()
            local total = 0
            for i = 1, 200 do
                total = total + i
            end
            SharedTable.increment(board, "total", total)
            task.synchronize()
            world:FindFirstChild("Target"):GetComponent(Renderable).Transparency = 0.25
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "compute-and-apply");
    let transparency: String = host
        .lua
        .load(r#"return tostring(world:FindFirstChild("Target"):GetComponent(Renderable).Transparency)"#)
        .eval::<String>()
        .unwrap();
    assert_eq!(transparency, "0.25", "the serial half applied the result");
}

#[test]
fn message_delivery_same_frame() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local seen = SharedTable.registry("seen")
            local group = Instance.new("ExecutionGroup")
            group.Name = "Mailbox"
            group.ExecutionMode = Enum.ExecutionMode.Parallel
            group.Parent = world

            local binder = Instance.new("Script")
            binder.Name = "Binder"
            binder.Source = [==[
                local group = script.Parent
                local seen = SharedTable.registry("seen")
                group:OnMessage("ping", function(count)
                    SharedTable.increment(seen, "serial", count)
                end)
                group:OnMessageParallel("ping", function(count)
                    SharedTable.increment(seen, "parallel", count)
                end)
            ]==]
            binder.Parent = group
            _G.group = group
            "#,
        "mailbox",
    );
    host.step_simulation(1.0 / 60.0);
    run_checked(&host, r#"_G.group:Message("ping", 3)"#, "send");
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "delivery");
    for half in ["serial", "parallel"] {
        let count: String = host
            .lua
            .load(format!(
                r#"return tostring(SharedTable.registry("seen").{half})"#
            ))
            .eval::<String>()
            .unwrap();
        assert_eq!(count, "3", "the {half} handler ran once with the payload");
    }
}

#[test]
fn connect_parallel_runs_at_barrier() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Name = "Listeners"
            group.ExecutionMode = Enum.ExecutionMode.Parallel
            group.Parent = world
            local binder = Instance.new("Script")
            binder.Source = [==[
                local Time = game:GetService("Time")
                local log = SharedTable.registry("log")
                Time.BeforeSimulation:ConnectParallel(function()
                    SharedTable.increment(log, "parallel", 1)
                end)
                Time.BeforeSimulation:Connect(function()
                    SharedTable.increment(log, "serial", 1)
                end)
            ]==]
            binder.Parent = group
            "#,
        "connect-parallel",
    );
    host.step_simulation(1.0 / 60.0);
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "connect-parallel");
    let stats = host.parallel_barrier_stats();
    assert!(
        stats.items >= 1,
        "the parallel handler was queued for the barrier"
    );
    for half in ["serial", "parallel"] {
        let count: String = host
            .lua
            .load(format!(
                r#"return tostring(SharedTable.registry("log").{half})"#
            ))
            .eval::<String>()
            .unwrap();
        assert_ne!(count, "nil", "the {half} handler ran");
    }
}

#[test]
fn connect_parallel_outside_group_rejected() {
    let (_world, host) = host();
    host.run(
        r#"game:GetService("Time").BeforeSimulation:ConnectParallel(function() end)"#,
        "loose-connect",
    )
    .unwrap();
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors.iter().any(|error| error.contains("ConnectParallel")),
        "expected the connect itself to be refused, got {errors:?}"
    );
}

#[test]
fn execution_groups_have_separate_globals() {
    let (_world, host) = host();
    run_checked(&host, "_G.owner = 'outside'", "outside");
    parallel_group(&host, "First", "_G.owner = 'first'");
    parallel_group(&host, "Second", "_G.owner = 'second'");
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "group globals");
    let outside: String = host
        .lua
        .load("return tostring(_G.owner)")
        .eval::<String>()
        .unwrap();
    assert_eq!(outside, "outside", "a group's writes stay inside the group");
}

#[test]
fn single_barrier_runs_groups() {
    let (_world, host) = host();
    for name in ["Alpha", "Beta", "Gamma"] {
        parallel_group(
            &host,
            name,
            r#"
                task.desynchronize()
                SharedTable.increment(SharedTable.registry("tally"), "ran", 1)
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "three groups");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 3, "three groups had work");
    assert_eq!(stats.items, 3, "one thread each");
    let ran: String = host
        .lua
        .load(r#"return tostring(SharedTable.registry("tally").ran)"#)
        .eval::<String>()
        .unwrap();
    assert_eq!(ran, "3", "and all three ran in the one barrier");
}

#[test]
fn message_rejects_unshareable_argument() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Parent = world
            local ok, err = pcall(function()
                group:Message("ping", world)
            end)
            _G.refused = not ok and string.find(tostring(err), "cannot hold") ~= nil
            "#,
        "unshareable-message",
    );
    assert_eq!(
        host.lua
            .load("return tostring(_G.refused)")
            .eval::<String>()
            .unwrap(),
        "true",
        "an Instance is not a thing a second group can be handed"
    );
}

#[test]
fn ungated_parallel_datamodel_write_rejected() {
    let (world, host) = host();
    run_checked(&host, r#"Object.block().Parent = world"#, "a-part");
    let part = world
        .borrow()
        .instances()
        .iter()
        .find(|node| node.class == ClassId::Object)
        .map(|node| node.id)
        .expect("the part is there");
    let original = world.borrow().node(part).unwrap().name.clone();

    {
        let mut world = world.borrow_mut();
        let _phase = PhaseGuard::parallel();
        let instances = world.instances_mut();
        assert!(
            instances.set_name(part, "Renamed".into()).is_err(),
            "a rename inside the phase must be refused"
        );
        assert!(
            instances.get_mut(part).is_none(),
            "and every component mutation with it — `get_mut` is the door they all pass"
        );
        assert!(
            instances.set_parent(part, None).is_err(),
            "and so is reparenting, which is the tree every other worker is reading"
        );
    }

    assert_eq!(
        world.borrow().node(part).unwrap().name,
        original,
        "the refused write must not have landed"
    );
    {
        let _phase = PhaseGuard::parallel();
        let world = world.borrow();
        assert!(world.node(part).is_some(), "reads still work");
    }

    host.step_simulation(1.0 / 60.0);
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("wrote to the DataModel")),
        "a refusal the creator cannot see is a place that mysteriously does \
             nothing; expected a report, got {errors:?}"
    );
}

#[test]
fn group_serial_scripts_unchanged() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Ordinary",
        r#"
            local brick = Object.block()
            brick.Name = "MadeInAGroup"
            brick.Parent = world
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "serial in a group");
    assert_eq!(
        host.lua
            .load(r#"return tostring(world:FindFirstChild("MadeInAGroup") ~= nil)"#)
            .eval::<String>()
            .unwrap(),
        "true",
    );
}

#[test]
fn parallel_message_and_defer() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Name = "Reporters"
            group.ExecutionMode = Enum.ExecutionMode.Parallel
            group.Parent = world
            group:OnMessage("done", function(total)
                SharedTable.registry("out").messaged = total
            end)
            local worker = Instance.new("Script")
            worker.Source = [==[
                local group = script.Parent
                task.desynchronize()
                group:Message("done", 41 + 1)
                task.defer(function()
                    SharedTable.registry("out").deferred = true
                end)
            ]==]
            worker.Parent = group
            "#,
        "message-out",
    );
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "message-out");
    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("out").messaged)"#)
            .eval::<String>()
            .unwrap(),
        "42",
        "the message reached the serial handler",
    );
    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("out").deferred)"#)
            .eval::<String>()
            .unwrap(),
        "true",
        "and task.defer ran the closure back in serial",
    );
}

#[test]
fn thread_safety_queryable_from_astra() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local Reflection = game:GetService("Reflection")
            _G.raycast = Reflection:GetThreadSafety("World", "Raycast").Name
            _G.destroy = Reflection:GetThreadSafety("Instance", "Destroy").Name
            _G.transparency = Reflection:GetThreadSafety("Renderable", "Transparency").Name
            _G.message = Reflection:GetThreadSafety("ExecutionGroup", "Message").Name
            _G.unknown = Reflection:GetThreadSafety("World", "NotAMember").Name
            "#,
        "ask-the-engine",
    );
    for (name, expected) in [
        ("raycast", "ReadParallel"),
        ("destroy", "SerialOnly"),
        ("transparency", "ReadParallel"),
        ("message", "WriteParallel"),
        ("unknown", "Unsafe"),
    ] {
        assert_eq!(
            host.lua
                .load(format!("return tostring(_G.{name})"))
                .eval::<String>()
                .unwrap(),
            expected,
            "_G.{name}",
        );
    }
}

#[test]
fn shared_table_iteration_and_group_ownership() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local board = SharedTable.new({ a = 1, b = 2, c = 3 })
            local total, keys = 0, 0
            for key, value in board do
                total = total + value
                keys = keys + 1
            end
            _G.total, _G.keys = total, keys

            local outer = Instance.new("ExecutionGroup")
            outer.Name = "Outer"
            outer.Parent = world
            local inner = Instance.new("ExecutionGroup")
            inner.Name = "Inner"
            inner.Parent = outer
            local brick = Object.block()
            brick.Parent = inner
            _G.nearest = brick:GetExecutionGroup().Name
            _G.none = tostring(world:GetExecutionGroup())
            "#,
        "iterate-and-nest",
    );
    for (name, expected) in [
        ("total", "6"),
        ("keys", "3"),
        ("nearest", "Inner"),
        ("none", "nil"),
    ] {
        assert_eq!(
            host.lua
                .load(format!("return tostring(_G.{name})"))
                .eval::<String>()
                .unwrap(),
            expected,
            "_G.{name}",
        );
    }
}

fn place_with_every_cache(host: &ScriptHost) {
    run_checked(
        host,
        r#"
            local floor = Object.block()
            floor.Name = "Floor"
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(64, 4, 64)
            floor.Position = Vector3.new(0, -2, 0)
            floor.Parent = world

            local pond = Object.block()
            pond.Name = "Pond"
            pond:RemoveComponent(RigidBody)
            pond:GetComponent(Renderable).Material = Enum.Material.Water
            pond:GetComponent(Geometry).Size = Vector3.new(16, 2, 16)
            pond.Position = Vector3.new(30, 0, 0)
            pond.Parent = world

            local screen = Instance.new("ScreenGui")
            screen.Name = "Hud"
            screen.Parent = world
            local label = Instance.new("TextLabel")
            label.Name = "Score"
            label.Size = UDim2.new(0, 120, 0, 40)
            label.Position = UDim2.new(0, 10, 0, 10)
            label.Parent = screen
            "#,
        "place-with-every-cache",
    );
}

fn read_every_cache(world: &World) {
    let _ = world.instances().component_ids(ComponentClass::Object);
    let _ = world.instances().builtin_ids(ComponentKind::Movement);
    let _ = world.primitive_colliders();
    let _ = world.player_body(7);
    let _ = world.water_surface_at(glam::Vec3::new(30.0, 0.0, 0.0));
    let (viewport, inset) = world.gui_viewport();
    let gui_ids = world.instances().component_ids(ComponentClass::Gui);
    for id in gui_ids.iter() {
        let Some((canvas, enabled)) = gui::screen_canvas(world.instances(), *id, viewport, inset)
        else {
            continue;
        };
        let _ = gui::resolve_gui_layout_shared(world.instances(), *id, canvas, enabled);
    }
}

#[track_caller]
fn assert_no_cache_rebuilds(host: &ScriptHost, what: &str) {
    let rebuilds: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.message.contains("rebuilt itself during the phase"))
        .map(|log| log.message)
        .collect();
    assert!(
        rebuilds.is_empty(),
        "{what}: a cache rebuilt inside the parallel phase, which is a data race on a \
             threaded backend. The barrier is supposed to warm it first:\n{}",
        rebuilds.join("\n")
    );
}

#[test]
fn parallel_phase_rebuilds_no_cache() {
    let (_world, host) = host();
    place_with_every_cache(&host);
    parallel_group(
        &host,
        "Readers",
        r#"
            task.desynchronize()
            _G.hit = world:Raycast(Vector3.new(0, 20, 0), Vector3.new(0, -60, 0)) ~= nil
            _G.bounds = #world:OverlapBox(Transform.new(0, 0, 0), Vector3.new(80, 80, 80))
            _G.players = #game:GetService("Players"):GetPlayers()
            local label = world.Hud.Score
            _G.absolute = tostring(label.AbsolutePosition)
            task.synchronize()
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_cache_rebuilds(&host, "a script reading every cache");
    assert_no_script_errors(&host, "parallel cache reads");
}

#[test]
fn same_frame_changes_warm_caches() {
    let (_world, host) = host();
    place_with_every_cache(&host);
    host.step_simulation(1.0 / 60.0);
    host.drain_logs();
    parallel_group(
        &host,
        "Churn",
        r#"
            while true do
                local block = Object.block()
                block:RemoveComponent(RigidBody)
                block:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
                block.Position = Vector3.new(0, 10, 0)
                block.Parent = world
                task.desynchronize()
                _G.hit = world:Raycast(Vector3.new(0, 20, 0), Vector3.new(0, -60, 0)) ~= nil
                _G.near = #world:OverlapSphere(Vector3.new(0, 0, 0), 100)
                local label = world.Hud.Score
                _G.absolute = tostring(label.AbsolutePosition)
                task.synchronize()
                task.wait()
            end
            "#,
    );
    for frame in 0..8 {
        host.step_simulation(1.0 / 60.0);
        assert_no_cache_rebuilds(&host, &format!("frame {frame} after a topology change"));
    }
    assert_no_script_errors(&host, "churn");
}

#[test]
fn caches_warm_at_phase_start() {
    let (world, host) = host();
    place_with_every_cache(&host);
    {
        let mut world = world.borrow_mut();
        world.add_player_with_body(7, "Tester", glam::Vec3::new(0.0, 5.0, 0.0));
        world.spawn(crate::world_api::Object::block().at(glam::Vec3::X * 50.0));
    }
    let world = world.borrow();
    {
        let _phase = PhaseGuard::parallel();
        read_every_cache(&world);
    }
    let (cold, _) = phase::drain_cache_rebuilds();
    for expected in [
        "the component index",
        "the collider array",
        "the water list",
        "the GUI layout memo",
    ] {
        assert!(
            cold.iter().any(|seen| seen == expected),
            "{expected} was already warm before warming, so this test proves nothing \
                 about it; saw {cold:?}"
        );
    }

    world.warm_parallel_caches();
    let _ = phase::drain_cache_rebuilds();

    {
        let _phase = PhaseGuard::parallel();
        read_every_cache(&world);
    }

    let (rebuilds, _) = phase::drain_cache_rebuilds();
    assert!(
        rebuilds.is_empty(),
        "warm_parallel_caches left {rebuilds:?} cold, so the parallel phase would build it"
    );
}

#[track_caller]
fn assert_lua_true(host: &ScriptHost, expression: &str) {
    let answer = host
        .lua
        .load(format!("return tostring({expression})"))
        .eval::<String>()
        .unwrap();
    assert_eq!(answer, "true", "{expression}");
}

#[test]
fn instance_handles_are_equal() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    run_checked(
        &host,
        r#"
            _G.part = Object.block({ Parent = world })
            _G.part.Name = "Probe"
            _G.same_part = world:FindFirstChild("Probe")

            _G.folder = Instance.new("Folder", world)
            _G.folder.Name = "Box"
            _G.same_folder = world:FindFirstChild("Box")

            _G.player = game:GetService("Players"):GetPlayers()[1]
            _G.same_player = game:GetService("Players"):GetPlayerByUserId(_G.player.UserId)

            _G.board = SharedTable.registry("scores")
            _G.same_board = SharedTable.registry("scores")

            _G.other_part = Object.block({ Parent = world })
            _G.other_part.Name = "Other"
            "#,
        "identity",
    );

    for (left, right) in [
        ("_G.part", "_G.part"),
        ("_G.folder", "_G.folder"),
        ("_G.player", "_G.player"),
        ("_G.board", "_G.board"),
        ("_G.part", "_G.same_part"),
        ("_G.folder", "_G.same_folder"),
        ("_G.player", "_G.same_player"),
        ("_G.board", "_G.same_board"),
    ] {
        assert_lua_true(&host, &format!("{left} == {right}"));
    }

    for (left, right) in [
        ("_G.part", "_G.other_part"),
        ("_G.part", "_G.folder"),
        ("_G.folder", "_G.part"),
        ("_G.part", "_G.board"),
        ("_G.part", "42"),
        ("_G.part", "nil"),
        ("_G.part", "'Probe'"),
    ] {
        assert_lua_true(&host, &format!("not ({left} == {right})"));
    }

    assert_lua_true(&host, "_G.part ~= _G.other_part");
    assert_lua_true(&host, "not (_G.part ~= _G.same_part)");
    assert_no_script_errors(&host, "identity");
}

#[test]
fn instance_table_key_stable() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local state = {}
            local part = Object.block({ Parent = world })
            part.Name = "Tracked"
            state[part] = "hello"

            local found = world:FindFirstChild("Tracked")
            _G.raw_hit = state[found] == "hello"
            _G.eq_hit = found == part

            local list = { part }
            _G.find_hit = table.find(list, found) == 1
            "#,
        "keyed",
    );
    for flag in ["raw_hit", "eq_hit", "find_hit"] {
        assert_lua_true(&host, &format!("_G.{flag}"));
    }
    assert_no_script_errors(&host, "keyed");
}

fn counting_module(host: &ScriptHost) {
    run_checked(
        host,
        r#"
            local module = Instance.new("ModuleScript")
            module.Name = "Counter"
            module.Source = [==[
                SharedTable.increment(SharedTable.registry("module-runs"), "n", 1)
                local state = { count = 0 }
                function state.bump()
                    state.count = state.count + 1
                    return state.count
                end
                return state
            ]==]
            module.Parent = game:GetService("Shared")
            "#,
        "counting-module",
    );
}

#[test]
fn group_module_copy() {
    let (_world, host) = host();
    counting_module(&host);
    parallel_group(
        &host,
        "Alpha",
        r#"
            local counter = require(game:GetService("Shared").Counter)
            counter.bump()
            counter.bump()
            _G.inside = counter.count
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "group module");

    run_checked(
        &host,
        r#"
            local counter = require(game:GetService("Shared").Counter)
            counter.bump()
            _G.outside = counter.count
            "#,
        "outside",
    );

    let outside = host
        .lua
        .load("return tostring(_G.outside)")
        .eval::<String>()
        .unwrap();
    assert_eq!(
        outside, "1",
        "code outside the group must not see the group's two bumps"
    );
}

#[test]
fn group_modules_isolated() {
    let (_world, host) = host();
    counting_module(&host);
    for name in ["Alpha", "Beta"] {
        parallel_group(
            &host,
            name,
            r#"
                local counter = require(game:GetService("Shared").Counter)
                counter.bump()
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "two groups");

    run_checked(
        &host,
        r#"
            local storage = game:GetService("Shared")
            local first = require(storage.Counter)
            local second = require(storage.Counter)
            _G.shared_outside = rawequal(first, second)
            "#,
        "outside-twice",
    );
    assert_lua_true(&host, "_G.shared_outside");
    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("module-runs").n)"#)
            .eval::<String>()
            .unwrap(),
        "3",
        "one copy per group, plus one for everything outside every group"
    );
}

#[test]
fn module_source_change_invalidates_group_copies() {
    let (_world, host) = host();
    counting_module(&host);
    parallel_group(
        &host,
        "Alpha",
        r#"
            local storage = game:GetService("Shared")
            require(storage.Counter)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    run_checked(
        &host,
        r#"
            local storage = game:GetService("Shared")
            require(storage.Counter)
            storage.Counter.Source = [==[
                return { count = 99 }
            ]==]
            _G.after = require(storage.Counter).count
            "#,
        "rewrite",
    );
    assert_eq!(
        host.lua
            .load("return tostring(_G.after)")
            .eval::<String>()
            .unwrap(),
        "99",
        "a rewritten Source must not be served from the cache"
    );
    assert_no_script_errors(&host, "rewrite");
}

#[test]
fn second_vm_shares_place() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local anchor = Object.block({ Parent = world })
            anchor.Name = "Anchor"
            anchor.Position = Vector3.new(1, 2, 3)
            "#,
        "main-vm",
    );

    let vm = host.open_vm().expect("a second VM installs");

    let seen: String = vm
        .load(r#"return tostring(world:FindFirstChild("Anchor").Position)"#)
        .eval()
        .unwrap();
    assert_eq!(seen, "1, 2, 3", "the second VM reads the same world");

    vm.load(
        r#"
            local made = Object.block({ Parent = world })
            made.Name = "FromSecondVm"
            world:FindFirstChild("Anchor"):GetComponent(Renderable).Transparency = 0.5
            "#,
    )
    .exec()
    .unwrap();

    let world = world.borrow();
    assert!(
        world
            .instances()
            .iter()
            .any(|node| node.name == "FromSecondVm"),
        "an instance made in the second VM is in the one arena"
    );
    let seen_from_main: String = host
        .lua
        .load(r#"return tostring(world:FindFirstChild("Anchor"):GetComponent(Renderable).Transparency)"#)
        .eval()
        .unwrap();
    assert_eq!(
        seen_from_main, "0.5",
        "the first VM sees the second VM's write"
    );
}

#[test]
fn vm_shared_table_isolation() {
    let (_world, host) = host();
    let vm = host.open_vm().expect("a second VM installs");

    host.lua.load("_G.mine = 'first'").exec().unwrap();
    vm.load("_G.mine = 'second'").exec().unwrap();
    let first: String = host.lua.load("return tostring(_G.mine)").eval().unwrap();
    let second: String = vm.load("return tostring(_G.mine)").eval().unwrap();
    assert_eq!((first.as_str(), second.as_str()), ("first", "second"));

    host.lua
        .load(r#"SharedTable.registry("scores").round = 3"#)
        .exec()
        .unwrap();
    let across: String = vm
        .load(r#"return tostring(SharedTable.registry("scores").round)"#)
        .eval()
        .unwrap();
    assert_eq!(across, "3", "a registry table is one table in both states");

    vm.load(r#"SharedTable.increment(SharedTable.registry("scores"), "round", 1)"#)
        .exec()
        .unwrap();
    let back: String = host
        .lua
        .load(r#"return tostring(SharedTable.registry("scores").round)"#)
        .eval()
        .unwrap();
    assert_eq!(back, "4", "and the increment is seen in the first state");
}

#[test]
fn second_vm_sandboxed() {
    let (_world, host) = host();
    let vm = host.open_vm().expect("a second VM installs");

    for probe in [
        "getfenv",
        "loadstring",
        "require",
        "game",
        "world",
        "SharedTable",
    ] {
        let expression = format!("return tostring({probe})");
        let main: String = host.lua.load(expression.clone()).eval().unwrap();
        let second: String = vm.load(expression).eval().unwrap();
        let kind = |value: &str| value.split(':').next().unwrap_or("").to_owned();
        assert_eq!(kind(&main), kind(&second), "{probe} differs between states");
    }
    let clobber = r#"local ok = pcall(function() string.format = nil end) return tostring(ok)"#;
    let main: String = host.lua.load(clobber).eval().unwrap();
    let second: String = vm.load(clobber).eval().unwrap();
    assert_eq!(
        main, second,
        "the second state must be sandboxed like the first"
    );

    let refused = {
        let _phase = PhaseGuard::parallel();
        vm.load(r#"local p = Object.block() p:GetComponent(Renderable).Transparency = 1"#)
            .exec()
    };
    let message = refused
        .expect_err("a parallel write must be refused")
        .to_string();
    assert!(
        message.contains("parallel phase"),
        "expected the usual refusal, got {message}"
    );
}

#[test]
fn missing_parallel_groups_skip_state_allocation() {
    let (_world, host) = host();
    run_checked(&host, r#"Object.block({ Parent = world })"#, "plain");
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        host.open_group_vm_count(),
        0,
        "a place that never asked for concurrency must not pay for a second state"
    );

    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Name = "Quiet"
            group.Parent = world
            local worker = Instance.new("Script")
            worker.Source = "local x = 1"
            worker.Parent = group
            "#,
        "serial-group",
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        host.open_group_vm_count(),
        0,
        "a Serial group stays in the main state"
    );
}

#[test]
fn parallel_group_state() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Alpha",
        r#"
            _G.mark = "alpha"
            SharedTable.registry("probe").alpha = _G.mark
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "own state");
    assert_eq!(
        host.open_group_vm_count(),
        1,
        "one state was opened for the group"
    );

    assert_eq!(
        host.lua
            .load("return tostring(_G.mark)")
            .eval::<String>()
            .unwrap(),
        "nil",
        "a group's globals must not leak into the main state"
    );
    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("probe").alpha)"#)
            .eval::<String>()
            .unwrap(),
        "alpha",
    );
}

#[test]
fn group_signal_connection_fires() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local event = Instance.new("BindableEvent")
            event.Name = "Bell"
            event.Parent = world
            "#,
        "bell",
    );
    parallel_group(
        &host,
        "Listeners",
        r#"
            local board = SharedTable.registry("heard")
            world.Bell.Event:Connect(function(number, text, flag)
                board.number = number
                board.text = text
                board.flag = flag
                SharedTable.increment(board, "calls", 1)
            end)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "connect in group");

    run_checked(&host, r#"world.Bell:Fire(7, "hello", true)"#, "fire");
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "fire");

    for (key, expected) in [
        ("number", "7"),
        ("text", "hello"),
        ("flag", "true"),
        ("calls", "1"),
    ] {
        assert_eq!(
            host.lua
                .load(format!(
                    r#"return tostring(SharedTable.registry("heard").{key})"#
                ))
                .eval::<String>()
                .unwrap(),
            expected,
            "the handler in the group's state saw {key}",
        );
    }
}

#[test]
fn signal_passes_instance_across_groups() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local event = Instance.new("BindableEvent")
            event.Name = "Handoff"
            event.Parent = world
            local subject = Object.block({ Parent = world })
            subject.Name = "Subject"
            "#,
        "handoff",
    );
    parallel_group(
        &host,
        "Receivers",
        r#"
            local board = SharedTable.registry("handoff")
            world.Handoff.Event:Connect(function(instance, sibling)
                board.name = instance and instance.Name or "<nil>"
                board.class = instance and instance.ClassName or "<nil>"
                board.same = (instance == world:FindFirstChild("Subject"))
                board.sibling = sibling and sibling.Name or "<nil>"
            end)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "connect");

    run_checked(
        &host,
        r#"world.Handoff:Fire(world.Subject, world.Handoff)"#,
        "fire-instance",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "fire-instance");

    for (key, expected) in [
        ("name", "Subject"),
        ("class", "Object"),
        ("same", "true"),
        ("sibling", "Handoff"),
    ] {
        assert_eq!(
            host.lua
                .load(format!(
                    r#"return tostring(SharedTable.registry("handoff").{key})"#
                ))
                .eval::<String>()
                .unwrap(),
            expected,
            "the receiving state saw {key}",
        );
    }
}

#[test]
fn unshareable_signal_argument_returns_error() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local event = Instance.new("BindableEvent")
            event.Name = "Impossible"
            event.Parent = world
            "#,
        "impossible",
    );
    parallel_group(
        &host,
        "Receivers",
        r#"
            world.Impossible.Event:Connect(function(callback)
                SharedTable.registry("impossible").called = true
            end)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    host.drain_logs();

    host.run(
        r#"world.Impossible:Fire(function() return 1 end)"#,
        "fire-function",
    )
    .unwrap();
    host.step_simulation(1.0 / 60.0);

    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("impossible").called)"#)
            .eval::<String>()
            .unwrap(),
        "nil",
        "the handler must not run with an argument that could not cross"
    );
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("cross a group boundary")),
        "expected the refusal to say what happened, got {errors:?}"
    );
}

fn barrier_with_groups(count: usize, body: &str) -> (ScriptHost, ParallelBarrierStats) {
    let (_world, host) = host();
    for index in 0..count {
        parallel_group(&host, &format!("Group{index}"), body);
    }
    host.step_simulation(1.0 / 60.0);
    let stats = host.parallel_barrier_stats();
    (host, stats)
}

#[test]
fn lanes_run_on_multiple_threads() {
    let body = r#"
            task.desynchronize()
            local board = SharedTable.registry("lanes")
            SharedTable.increment(board, "ran", 1)
            -- One thread could finish every short lane before a second wakes.
            local started = os.clock()
            while board.ran < 2 and os.clock() - started < 2 do end
            task.synchronize()
        "#;
    let (host, stats) = barrier_with_groups(4, body);
    assert_no_script_errors(&host, "lanes");
    assert_eq!(stats.groups, 4, "every group had work");
    assert_eq!(stats.resynchronized, 4, "and every one came back to serial");
    assert_eq!(
        host.lua
            .load(r#"return tostring(SharedTable.registry("lanes").ran)"#)
            .eval::<String>()
            .unwrap(),
        "4",
        "every group's parallel half ran exactly once"
    );

    if stats.lanes > 1 {
        assert!(
            stats.worker_threads > 1,
            "{} lanes had work but the barrier used {} thread(s): the pool is not being \
                 used, so the parallel phase is parallel in name only",
            stats.lanes,
            stats.worker_threads
        );
    }
}

#[test]
fn single_lane_runs_inline() {
    let (host, stats) = barrier_with_groups(
        1,
        r#"
            task.desynchronize()
            SharedTable.registry("single").ran = true
            task.synchronize()
            "#,
    );
    assert_no_script_errors(&host, "single");
    assert_eq!(stats.lanes, 1);
    assert_eq!(stats.worker_threads, 1, "one lane runs inline");
}

#[test]
fn threaded_reads_see_consistent_world() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local floor = Object.block()
            floor.Name = "Floor"
            floor:RemoveComponent(RigidBody)
            floor:GetComponent(Geometry).Size = Vector3.new(256, 4, 256)
            floor.Position = Vector3.new(0, -2, 0)
            floor.Parent = world
            for i = 1, 40 do
                local block = Object.block()
                block:RemoveComponent(RigidBody)
                block:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)
                block.Position = Vector3.new(i * 6, 2, 0)
                block.Parent = world
            end
            "#,
        "field",
    );
    for index in 0..6 {
        parallel_group(
            &host,
            &format!("Scanner{index}"),
            r#"
                task.desynchronize()
                local board = SharedTable.registry("scan")
                local hits = 0
                for i = 1, 40 do
                    local origin = Vector3.new(i * 6, 20, 0)
                    if world:Raycast(origin, Vector3.new(0, -60, 0)) then
                        hits += 1
                    end
                end
                SharedTable.increment(board, "checks", 1)
                local seen = board.hits
                if seen == nil then
                    board.hits = hits
                elseif seen ~= hits then
                    board.disagreed = true
                end
                task.synchronize()
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "scan");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 6);

    for (key, expected) in [("checks", "6"), ("hits", "40"), ("disagreed", "nil")] {
        assert_eq!(
            host.lua
                .load(format!(
                    r#"return tostring(SharedTable.registry("scan").{key})"#
                ))
                .eval::<String>()
                .unwrap(),
            expected,
            "{key}",
        );
    }
}

#[track_caller]
fn board(host: &ScriptHost, name: &str, key: &str) -> String {
    host.lua
        .load(format!(
            r#"return tostring(SharedTable.registry("{name}").{key})"#
        ))
        .eval::<String>()
        .unwrap()
}

#[test]
fn many_groups_many_frames_correct() {
    let (_world, host) = host();
    const GROUPS: usize = 12;
    const FRAMES: usize = 40;
    for index in 0..GROUPS {
        parallel_group(
            &host,
            &format!("Soak{index}"),
            r#"
                local board = SharedTable.registry("soak")
                while true do
                    task.desynchronize()
                    SharedTable.increment(board, "parallel", 1)
                    local hit = world:Raycast(Vector3.new(0, 20, 0), Vector3.new(0, -60, 0))
                    SharedTable.increment(board, "rays", 1)
                    task.synchronize()
                    SharedTable.increment(board, "serial", 1)
                    task.wait(0)
                end
                "#,
        );
    }
    for _ in 0..FRAMES {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "soak");

    let parallel: u64 = board(&host, "soak", "parallel").parse().unwrap();
    let serial: u64 = board(&host, "soak", "serial").parse().unwrap();
    let rays: u64 = board(&host, "soak", "rays").parse().unwrap();
    assert_eq!(
        parallel, rays,
        "every parallel half finished what it started"
    );
    assert_eq!(
        parallel, serial,
        "every parallel half came back to serial: {parallel} went out, {serial} returned"
    );
    let expected = (GROUPS * (FRAMES - 3)) as u64;
    assert!(
        parallel >= expected,
        "expected at least {expected} passes ({GROUPS} groups over {FRAMES} frames), \
             got {parallel}"
    );
}

#[test]
fn destroyed_group_drops_queued_work() {
    let (_world, host) = host();
    for index in 0..4 {
        parallel_group(
            &host,
            &format!("Doomed{index}"),
            r#"
                while true do
                    task.desynchronize()
                    SharedTable.increment(SharedTable.registry("doom"), "ran", 1)
                    task.synchronize()
                    task.wait()
                end
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    let before: u64 = board(&host, "doom", "ran").parse().unwrap();
    assert!(before > 0, "the groups ran at least once");

    run_checked(
        &host,
        r#"
            for _, child in world:GetChildren() do
                if child:IsA("ExecutionGroup") and (child.Name == "Doomed0" or child.Name == "Doomed2") then
                    child:Destroy()
                end
            end
            "#,
        "destroy-groups",
    );
    for _ in 0..5 {
        host.step_simulation(1.0 / 60.0);
    }

    let after: u64 = board(&host, "doom", "ran").parse().unwrap();
    assert!(after > before, "the surviving groups kept running");

    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .all(|error| error.contains("has been destroyed")),
        "every failure should be the destroyed-group refusal, got {errors:?}"
    );
    assert!(
        !errors
            .iter()
            .any(|error| error.contains("ExecutionMode Serial")),
        "a destroyed group must not be reported as a Serial one, got {errors:?}"
    );
}

#[test]
fn group_error_is_isolated() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Breaks",
        r#"
            task.desynchronize()
            SharedTable.registry("blast").reached = true
            error("this group is having a bad day")
            "#,
    );
    for index in 0..3 {
        parallel_group(
            &host,
            &format!("Fine{index}"),
            r#"
                task.desynchronize()
                SharedTable.increment(SharedTable.registry("blast"), "ok", 1)
                task.synchronize()
                SharedTable.increment(SharedTable.registry("blast"), "returned", 1)
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);

    assert_eq!(
        board(&host, "blast", "reached"),
        "true",
        "the failing group ran"
    );
    assert_eq!(board(&host, "blast", "ok"), "3", "so did all three others");
    assert_eq!(
        board(&host, "blast", "returned"),
        "3",
        "and all three came back"
    );

    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "exactly one failure was reported, got {errors:?}"
    );
    assert!(
        errors[0].contains("bad day"),
        "and it is the one that happened, got {errors:?}"
    );
}

#[test]
fn shared_table_concurrent_access() {
    let (_world, host) = host();
    const GROUPS: usize = 8;
    const PER_PASS: usize = 200;
    for index in 0..GROUPS {
        parallel_group(
            &host,
            &format!("Hammer{index}"),
            &format!(
                r#"
                    task.desynchronize()
                    local board = SharedTable.registry("hammer")
                    for _ = 1, {PER_PASS} do
                        SharedTable.increment(board, "count", 1)
                        SharedTable.update(board, "max", function(current)
                            return math.max(current or 0, {PER_PASS})
                        end)
                    end
                    task.synchronize()
                    "#
            ),
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "hammer");
    assert_eq!(
        board(&host, "hammer", "count"),
        (GROUPS * PER_PASS).to_string(),
        "an atomic increment loses nothing, however many lanes are running"
    );
    assert_eq!(board(&host, "hammer", "max"), PER_PASS.to_string());
}

#[test]
fn parallel_results_deterministic() {
    fn run_once() -> Vec<String> {
        let (_world, host) = host();
        for index in 0..6 {
            parallel_group(
                &host,
                &format!("Same{index}"),
                &format!(
                    r#"
                        task.desynchronize()
                        local board = SharedTable.registry("same")
                        local total = 0
                        for i = 1, 500 do
                            total += (i * {index}) % 13
                        end
                        board["group{index}"] = total
                        SharedTable.increment(board, "done", 1)
                        task.synchronize()
                        "#
                ),
            );
        }
        host.step_simulation(1.0 / 60.0);
        assert_no_script_errors(&host, "determinism");
        let mut seen: Vec<String> = (0..6)
            .map(|index| board(&host, "same", &format!("group{index}")))
            .collect();
        seen.push(board(&host, "same", "done"));
        seen
    }
    let first = run_once();
    for attempt in 0..4 {
        assert_eq!(run_once(), first, "run {attempt} differed from the first");
    }
    assert_eq!(first.last().unwrap(), "6", "all six groups finished");
}

#[test]
fn nested_group_uses_nearest() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local outer = Instance.new("ExecutionGroup")
            outer.Name = "Outer"
            outer.ExecutionMode = Enum.ExecutionMode.Parallel
            outer.Parent = world

            local inner = Instance.new("ExecutionGroup")
            inner.Name = "Inner"
            inner.ExecutionMode = Enum.ExecutionMode.Parallel
            inner.Parent = outer

            local outerScript = Instance.new("Script")
            outerScript.Source = [==[
                task.desynchronize()
                SharedTable.registry("nest").outer = script:GetExecutionGroup().Name
                task.synchronize()
            ]==]
            outerScript.Parent = outer

            local innerScript = Instance.new("Script")
            innerScript.Source = [==[
                task.desynchronize()
                SharedTable.registry("nest").inner = script:GetExecutionGroup().Name
                task.synchronize()
            ]==]
            innerScript.Parent = inner
            "#,
        "nested",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "nested");
    assert_eq!(board(&host, "nest", "outer"), "Outer");
    assert_eq!(
        board(&host, "nest", "inner"),
        "Inner",
        "the nearest group wins, not the outermost"
    );
}

#[test]
fn nested_serial_group_rejects_desynchronize() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local outer = Instance.new("ExecutionGroup")
            outer.Name = "Loud"
            outer.ExecutionMode = Enum.ExecutionMode.Parallel
            outer.Parent = world
            local inner = Instance.new("ExecutionGroup")
            inner.Name = "Quiet"
            inner.Parent = outer
            local worker = Instance.new("Script")
            worker.Source = "task.desynchronize()"
            worker.Parent = inner
            "#,
        "nested-serial",
    );
    host.step_simulation(1.0 / 60.0);
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(
        errors
            .iter()
            .any(|error| error.contains("'Quiet'") && error.contains("Serial")),
        "the inner Serial group is the one that refuses, got {errors:?}"
    );
}

#[test]
fn groups_added_and_removed_across_frames() {
    let (_world, host) = host();
    for frame in 0..24 {
        if frame % 3 == 0 {
            parallel_group(
                &host,
                &format!("Churn{frame}"),
                r#"
                    task.desynchronize()
                    SharedTable.increment(SharedTable.registry("churn"), "ran", 1)
                    task.synchronize()
                    SharedTable.increment(SharedTable.registry("churn"), "back", 1)
                    "#,
            );
        }
        if frame % 3 == 2 && frame > 3 {
            let victim = format!("Churn{}", frame - 5);
            host.run(
                &format!(
                    r#"
                        local group = world:FindFirstChild("{victim}")
                        if group then group:Destroy() end
                        "#
                ),
                "churn-destroy",
            )
            .unwrap();
        }
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "churn");
    let ran: u64 = board(&host, "churn", "ran").parse().unwrap();
    let back: u64 = board(&host, "churn", "back").parse().unwrap();
    assert_eq!(ran, 8, "one pass for each of the eight groups created");
    assert_eq!(back, ran, "and every one of them came back to serial");
}

#[test]
fn parallel_yield_resumes_serial() {
    let (_world, host) = host();
    parallel_group(
        &host,
        "Yielder",
        r#"
            task.desynchronize()
            local board = SharedTable.registry("yield")
            board.before = true
            task.wait(0)
            local part = Object.block()
            part.Name = "MadeAfterWait"
            part.Parent = world
            board.after = true
            "#,
    );
    for _ in 0..6 {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "yield");
    assert_eq!(board(&host, "yield", "before"), "true");
    assert_eq!(
        board(&host, "yield", "after"),
        "true",
        "the thread came back serial and could write the DataModel"
    );
    let made: String = host
        .lua
        .load(r#"return tostring(world:FindFirstChild("MadeAfterWait") ~= nil)"#)
        .eval()
        .unwrap();
    assert_eq!(made, "true");
}

#[test]
fn cross_group_messages_arrive_threaded() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local producers = {}
            for i = 1, 4 do
                local group = Instance.new("ExecutionGroup")
                group.Name = "Producer" .. i
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = world
                producers[i] = group
            end

            local sink = Instance.new("ExecutionGroup")
            sink.Name = "Sink"
            sink.ExecutionMode = Enum.ExecutionMode.Parallel
            sink.Parent = world

            local listener = Instance.new("Script")
            listener.Name = "Listener"
            listener.Source = [==[
                local board = SharedTable.registry("mail")
                script.Parent:OnMessage("result", function(from, value)
                    SharedTable.increment(board, "serial", 1)
                    SharedTable.increment(board, "sum", value)
                    board["from" .. from] = true
                end)
                script.Parent:OnMessageParallel("result", function(from, value)
                    SharedTable.increment(board, "parallel", 1)
                end)
            ]==]
            listener.Parent = sink

            for i = 1, 4 do
                local sender = Instance.new("Script")
                sender.Name = "Sender" .. i
                sender.Source = [==[
                    local index = tonumber(string.sub(script.Name, 7))
                    task.desynchronize()
                    world.Sink:Message("result", index, index * 10)
                    task.synchronize()
                ]==]
                sender.Parent = producers[i]
            end
            "#,
        "mail",
    );
    for _ in 0..4 {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "mail");

    assert_eq!(
        board(&host, "mail", "serial"),
        "4",
        "four serial handlers ran"
    );
    assert_eq!(
        board(&host, "mail", "parallel"),
        "4",
        "and four parallel ones"
    );
    assert_eq!(board(&host, "mail", "sum"), "100", "10 + 20 + 30 + 40");
    for index in 1..=4 {
        assert_eq!(
            board(&host, "mail", &format!("from{index}")),
            "true",
            "the message from producer {index} arrived"
        );
    }
}

#[test]
fn caches_safe_under_concurrent_reads() {
    let (world, host) = host();
    world
        .borrow_mut()
        .add_player_with_body(7, "tester", Vec3::new(0.0, 5.0, 0.0));
    place_with_every_cache(&host);
    for index in 0..8 {
        parallel_group(
            &host,
            &format!("Reader{index}"),
            r#"
                local board = SharedTable.registry("caches")
                while true do
                    task.desynchronize()
                    local hit = world:Raycast(Vector3.new(0, 20, 0), Vector3.new(0, -60, 0))
                    SharedTable.increment(board, "rays", 1)
                    board.hit = hit ~= nil
                    board.bounds = #world:OverlapBox(
                        Transform.new(0, 0, 0), Vector3.new(200, 200, 200))
                    board.players = #game:GetService("Players"):GetPlayers()
                    local label = world.Hud.Score
                    board.absolute = tostring(label.AbsolutePosition)
                    task.synchronize()
                    task.wait(0)
                end
                "#,
        );
    }
    for frame in 0..24 {
        host.run(
            &format!(
                r#"
                    local block = Object.block()
                    block.Name = "Block{frame}"
                    block:RemoveComponent(RigidBody)
                    block:GetComponent(Geometry).Size = Vector3.new(2, 2, 2)
                    block.Position = Vector3.new({frame} * 3, 10, 0)
                    block.Parent = world
                    "#
            ),
            "churn-world",
        )
        .unwrap();
        host.step_simulation(1.0 / 60.0);
        assert_no_cache_rebuilds(&host, &format!("frame {frame} with eight lanes reading"));
    }
    assert_no_script_errors(&host, "cache readers");
    let rays: u64 = board(&host, "caches", "rays").parse().unwrap();
    assert!(rays > 50, "the lanes did real work, got {rays} rays");
    assert_eq!(board(&host, "caches", "hit"), "true");
}

#[test]
fn worker_gate_matches_inline() {
    let (_world, host) = host();
    let forbidden = [
        (
            r#"local p = Object.block() p.Parent = world task.desynchronize() p:GetComponent(Renderable).Transparency = 0.5"#,
            "Renderable.Transparency cannot be written",
        ),
        (
            r#"local p = Object.block() p.Parent = world task.desynchronize() p:Destroy()"#,
            "Object.Destroy cannot be called",
        ),
        (
            r#"task.desynchronize() Object.block()"#,
            "cannot run in the parallel phase",
        ),
        (
            r#"task.desynchronize() game:GetService("Stats"):GetMemoryUsageMb()"#,
            "cannot be called in the parallel phase",
        ),
    ];
    for (index, (source, _)) in forbidden.iter().enumerate() {
        parallel_group(&host, &format!("Naughty{index}"), source);
    }
    host.step_simulation(1.0 / 60.0);

    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 4, "all four groups had work");
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    for (_, needle) in forbidden {
        assert!(
            errors.iter().any(|error| error.contains(needle)),
            "expected a refusal containing {needle:?}, got {errors:?}"
        );
    }
}

#[test]
fn groups_run_even_when_outnumbering_lanes() {
    let (_world, host) = host();
    const GROUPS: usize = 40;
    for index in 0..GROUPS {
        parallel_group(
            &host,
            &format!("Crowd{index}"),
            &format!(
                r#"
                    task.desynchronize()
                    local board = SharedTable.registry("crowd")
                    SharedTable.increment(board, "ran", 1)
                    board["seen{index}"] = true
                    task.synchronize()
                    SharedTable.increment(board, "back", 1)
                    "#
            ),
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "crowd");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, GROUPS);
    assert!(
        stats.lanes <= GROUPS,
        "lanes are bounded by the pool, not by the number of groups"
    );
    assert_eq!(board(&host, "crowd", "ran"), GROUPS.to_string());
    assert_eq!(board(&host, "crowd", "back"), GROUPS.to_string());
    for index in 0..GROUPS {
        assert_eq!(
            board(&host, "crowd", &format!("seen{index}")),
            "true",
            "group {index} never ran"
        );
    }
}

#[test]
fn connect_parallel_from_multiple_groups_fire() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local event = Instance.new("BindableEvent")
            event.Name = "Broadcast"
            event.Parent = world
            local subject = Object.block({ Parent = world })
            subject.Name = "Subject"
            "#,
        "broadcast",
    );
    for index in 0..5 {
        parallel_group(
            &host,
            &format!("Ear{index}"),
            r#"
                local board = SharedTable.registry("ears")
                world.Broadcast.Event:ConnectParallel(function(instance, number)
                    SharedTable.increment(board, "heard", 1)
                    SharedTable.increment(board, "sum", number)
                    board.name = instance and instance.Name or "<nil>"
                end)
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "connect parallel");

    run_checked(
        &host,
        r#"world.Broadcast:Fire(world.Subject, 3)"#,
        "broadcast-fire",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "broadcast-fire");

    assert_eq!(
        board(&host, "ears", "heard"),
        "5",
        "every group's handler ran"
    );
    assert_eq!(
        board(&host, "ears", "sum"),
        "15",
        "each with the right argument"
    );
    assert_eq!(
        board(&host, "ears", "name"),
        "Subject",
        "including the Instance"
    );
}

#[test]
fn serial_destroy_visible_to_parallel_readers() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            for i = 1, 20 do
                local part = Object.block()
                part.Name = "Doomed" .. i
                part:RemoveComponent(RigidBody)
                part.Position = Vector3.new(i * 4, 0, 0)
                part.Parent = world
            end
            "#,
        "doomed-parts",
    );
    for index in 0..6 {
        parallel_group(
            &host,
            &format!("Watcher{index}"),
            r#"
                local board = SharedTable.registry("doomed")
                while true do
                    task.desynchronize()
                    local alive = 0
                    for i = 1, 20 do
                        local part = world:FindFirstChild("Doomed" .. i)
                        if part then
                            local _ = part.Position
                            local _ = part.Name
                            alive += 1
                        end
                    end
                    SharedTable.update(board, "min", function(current)
                        return math.min(current or 100, alive)
                    end)
                    SharedTable.increment(board, "passes", 1)
                    task.synchronize()
                    task.wait(0)
                end
                "#,
        );
    }
    for frame in 1..=20 {
        host.run(
            &format!(
                r#"
                    local part = world:FindFirstChild("Doomed{frame}")
                    if part then part:Destroy() end
                    "#
            ),
            "destroy-one",
        )
        .unwrap();
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "watchers");
    let passes: u64 = board(&host, "doomed", "passes").parse().unwrap();
    assert!(
        passes > 20,
        "the watchers kept reading, got {passes} passes"
    );
}
fn parallel_group_of(host: &ScriptHost, name: &str, runs_on: &str, source: &str) {
    host.run(
        &format!(
            r#"
                local group = Instance.new("ExecutionGroup")
                group.Name = "{name}"
                group.ExecutionMode = Enum.ExecutionMode.Parallel
                group.Parent = world
                local script = Instance.new("Script")
                script.RunsOn = Enum.RunsOn.{runs_on}
                script.Name = "Worker"
                script.Source = [==[{source}]==]
                script.Parent = group
                "#
        ),
        "make-group",
    )
    .unwrap();
}

#[test]
fn script_identity_isolated_per_lane() {
    let (_world, host) = host();
    host.allow_local_scripts();
    let body = r#"
            local board = SharedTable.registry("who")
            local run = game:GetService("Time")
            local mine = script.RunsOn == Enum.RunsOn.Server and "server" or "client"
            while true do
                task.desynchronize()
                SharedTable.increment(board, "arrived", 1)
                local spins = 0
                while (board.arrived or 0) < 2 and spins < 2000 do
                    spins += 1
                end
                for _ = 1, 500 do
                    local saw = game:GetService('Network').IsServer and "server" or "client"
                    if saw ~= mine then
                        board.leaked = mine .. " saw " .. saw
                    end
                end
                SharedTable.increment(board, "checks", 1)
                task.synchronize()
                board.arrived = 0
                task.wait(0)
            end
            "#;
    for index in 0..4 {
        parallel_group_of(&host, &format!("Server{index}"), "Server", body);
        parallel_group_of(&host, &format!("Client{index}"), "Client", body);
    }
    for _ in 0..12 {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "identity");
    let checks: u64 = board(&host, "who", "checks").parse().unwrap();
    assert!(checks > 20, "the lanes actually ran, got {checks} passes");
    assert_eq!(
        board(&host, "who", "leaked"),
        "nil",
        "a script saw an identity that was not its own"
    );
}

#[test]
fn instance_self_argument() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local model = Instance.new("Object", world)
            model.Name = "Rig"
            local part = Object.block({ Parent = model })
            part.Name = "Limb"
            local folder = Instance.new("Folder", world)

            _G.r = {}
            _G.r.eq_self         = (part == part)
            _G.r.ne_self         = (part ~= part)
            _G.r.desc_self       = part:IsDescendantOf(part)
            _G.r.anc_self        = model:IsAncestorOf(model)
            _G.r.desc_parent     = part:IsDescendantOf(model)
            _G.r.anc_child       = model:IsAncestorOf(part)
            _G.r.find_self       = (model:FindFirstChild("Limb") == part)
            _G.r.tbl_self        = ({[part] = "x"})[part]
            _G.r.cycle_refused   = not pcall(function() model.Parent = model end)
            _G.r.self_parent_ok  = (part.Parent == model)
            _G.r.eq_other        = (part == folder)
            _G.r.clone_ne        = (part:Clone() ~= part)
            "#,
        "selfref",
    );
    for (key, expected) in [
        ("eq_self", "true"),
        ("ne_self", "false"),
        ("desc_self", "false"),
        ("anc_self", "false"),
        ("desc_parent", "true"),
        ("anc_child", "true"),
        ("find_self", "true"),
        ("tbl_self", "x"),
        ("cycle_refused", "true"),
        ("self_parent_ok", "true"),
        ("eq_other", "false"),
        ("clone_ne", "true"),
    ] {
        assert_eq!(
            host.lua
                .load(format!("return tostring(_G.r.{key})"))
                .eval::<String>()
                .unwrap(),
            expected,
            "{key}",
        );
    }
    assert_no_script_errors(&host, "selfref");
}

fn probe(host: &ScriptHost, expression: &str) -> String {
    host.lua
        .load(format!("return tostring({expression})"))
        .eval::<String>()
        .unwrap()
}

#[test]
fn switch_to_parallel_resets_globals() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local g = Instance.new("ExecutionGroup")
            g.Name = "Flip"
            g.ExecutionMode = Enum.ExecutionMode.Serial
            g.Parent = world
            local first = Instance.new("Script")
            first.Name = "First"
            first.Source = [==[ _G.mark = 1 ]==]
            first.Parent = g
            "#,
        "flip-setup",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "flip-serial-frame");
    run_checked(
        &host,
        r#"
            world.Flip.ExecutionMode = Enum.ExecutionMode.Parallel
            local second = Instance.new("Script")
            second.Name = "Second"
            second.Source = [==[ _G.mark = (_G.mark or 0) + 1 ]==]
            second.Parent = world.Flip
            "#,
        "flip-to-parallel",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "flip-parallel-frame");
}

#[test]
fn switch_to_serial_resets_globals() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local g = Instance.new("ExecutionGroup")
            g.Name = "Flip"
            g.ExecutionMode = Enum.ExecutionMode.Parallel
            g.Parent = world
            local first = Instance.new("Script")
            first.Name = "First"
            first.Source = [==[ _G.mark = 1 ]==]
            first.Parent = g
            "#,
        "flip-setup",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "flip-parallel-frame");
    run_checked(
        &host,
        r#"
            world.Flip.ExecutionMode = Enum.ExecutionMode.Serial
            local second = Instance.new("Script")
            second.Name = "Second"
            second.Source = [==[ _G.mark = (_G.mark or 0) + 1 ]==]
            second.Parent = world.Flip
            "#,
        "flip-to-serial",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "flip-serial-frame");
}

#[test]
fn switch_mode_reloads_modules() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local g = Instance.new("ExecutionGroup")
            g.Name = "Flip"
            g.Parent = world
            local module = Instance.new("ModuleScript")
            module.Name = "Shared"
            module.Source = [==[ return { n = 1 } ]==]
            module.Parent = g
            local first = Instance.new("Script")
            first.Name = "First"
            first.Source = [==[ _G.one = require(script.Parent.Shared).n ]==]
            first.Parent = g
            "#,
        "module-setup",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "module-serial-frame");
    run_checked(
        &host,
        r#"
            world.Flip.ExecutionMode = Enum.ExecutionMode.Parallel
            local second = Instance.new("Script")
            second.Name = "Second"
            second.Source = [==[ _G.two = require(script.Parent.Shared).n ]==]
            second.Parent = world.Flip
            "#,
        "module-flip",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "module-parallel-frame");
}

#[test]
fn switch_nested_group_resets_globals() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local outer = Instance.new("ExecutionGroup")
            outer.Name = "Outer"
            outer.ExecutionMode = Enum.ExecutionMode.Parallel
            outer.Parent = world
            local inner = Instance.new("ExecutionGroup")
            inner.Name = "Inner"
            inner.Parent = outer
            local first = Instance.new("Script")
            first.Name = "First"
            first.Source = [==[ _G.mark = 1 ]==]
            first.Parent = inner
            "#,
        "nested-setup",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "nested-first-frame");
    run_checked(
        &host,
        r#"
            world.Outer.Inner.ExecutionMode = Enum.ExecutionMode.Parallel
            local second = Instance.new("Script")
            second.Name = "Second"
            second.Source = [==[ _G.mark = (_G.mark or 0) + 1 ]==]
            second.Parent = world.Outer.Inner
            "#,
        "nested-flip",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "nested-second-frame");
}

#[test]
fn same_mode_assignment_preserves_globals() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local g = Instance.new("ExecutionGroup")
            g.Name = "Steady"
            g.Parent = world
            local worker = Instance.new("Script")
            worker.Name = "Worker"
            worker.Source = [==[
                _G.mark = (_G.mark or 0) + 1
                world.Steady.ExecutionMode = Enum.ExecutionMode.Serial
                _G.kept = _G.mark
            ]==]
            worker.Parent = g
            "#,
        "steady-setup",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "steady-frame");
}

#[test]
fn shared_table_update_reads_other_tables() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local t = SharedTable.new()
            t.n = 1
            local other = SharedTable.new()
            other.n = 2
            local runs = 0
            _G.r = {
                own_read = SharedTable.update(t, "n", function(cur) return cur + t.n end) == 2,
                own_size = SharedTable.update(t, "x", function() return SharedTable.size(t) end) == 1,
                other_read = SharedTable.update(t, "n", function(cur) return cur + other.n end) == 4,
                nested_ok = select(1, pcall(function()
                    SharedTable.update(t, "row", function() return SharedTable.new({ a = 1 }) end)
                end)),
                self_write = (function()
                    local ok, err = pcall(function()
                        SharedTable.update(t, "n", function(cur)
                            runs += 1
                            SharedTable.increment(t, "n", 1)
                            return cur
                        end)
                    end)
                    return not ok and string.find(tostring(err), "concurrent or self-modification", 1, true) ~= nil
                        and runs == 64
                end)(),
            }
            "#,
        "update-reentry",
    );
    for key in [
        "own_read",
        "own_size",
        "other_read",
        "nested_ok",
        "self_write",
    ] {
        assert_eq!(probe(&host, &format!("_G.r.{key}")), "true", "{key}");
    }
    assert_no_script_errors(&host, "update-reentry");
}

#[test]
fn shared_table_update_retries_on_conflict() {
    let table = SharedTable::new();
    table
        .set(SharedKey::Text("n".into()), Some(SharedValue::Number(1.0)))
        .unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
    let (written_tx, written_rx) = std::sync::mpsc::channel::<()>();
    let runs = std::sync::atomic::AtomicUsize::new(0);
    let result = std::thread::scope(|scope| {
        let writer = {
            let table = table.clone();
            scope.spawn(move || {
                started_rx.recv().unwrap();
                table
                    .set(SharedKey::Text("n".into()), Some(SharedValue::Number(10.0)))
                    .unwrap();
                written_tx.send(()).unwrap();
            })
        };
        let result = table.update(SharedKey::Text("n".into()), |current| {
            let attempt = runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if attempt == 0 {
                started_tx.send(()).unwrap();
                written_rx.recv().unwrap();
            }
            let current = match current {
                Some(SharedValue::Number(number)) => number,
                other => panic!("expected a number, got {other:?}"),
            };
            Ok(Some(SharedValue::Number(current * 2.0)))
        });
        writer.join().unwrap();
        result
    });
    assert_eq!(
        runs.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the transform ran again"
    );
    assert!(
        matches!(result, Ok(Some(SharedValue::Number(number))) if number == 20.0),
        "applied to what the writer wrote, got {result:?}"
    );
}

#[test]
fn frozen_shared_table_is_immutable() {
    let table = SharedTable::new();
    let row = SharedTable::new();
    row.set(SharedKey::Text("a".into()), Some(SharedValue::Number(1.0)))
        .unwrap();
    table
        .set(SharedKey::Text("row".into()), Some(SharedValue::Table(row)))
        .unwrap();
    let frozen = table.copy(true, true).unwrap();
    assert!(matches!(frozen.repr, Repr::Frozen(_)));
    let nested = match frozen.get(&SharedKey::Text("row".into())) {
        Some(SharedValue::Table(nested)) => nested,
        other => panic!("expected the nested table, got {other:?}"),
    };
    assert!(
        matches!(nested.repr, Repr::Frozen(_)),
        "a deep freeze freezes the rows"
    );
    assert!(frozen.set(SharedKey::Text("x".into()), None).is_err());
    let shallow = table.copy(false, true).unwrap();
    let row = match shallow.get(&SharedKey::Text("row".into())) {
        Some(SharedValue::Table(row)) => row,
        other => panic!("expected the nested table, got {other:?}"),
    };
    assert!(matches!(row.repr, Repr::Mutable(_)));
}

#[test]
fn shared_table_cycle_rejected() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local a, b = SharedTable.new(), SharedTable.new()
            a.b = b
            local function refused(body)
                local ok, err = pcall(body)
                return not ok and string.find(tostring(err), "would make a cycle", 1, true) ~= nil
            end
            local row = SharedTable.new({ hp = 3 })
            local left, right = SharedTable.new(), SharedTable.new()
            left.row = row
            right.row = row
            local top = SharedTable.new()
            top.left = left
            top.right = right
            local copy = SharedTable.clone(top, true)
            _G.r = {
                knot = refused(function() b.a = a end),
                deep_knot = refused(function()
                    local c = SharedTable.new()
                    b.c = c
                    c.a = a
                end),
                via_new = refused(function() a.x = { back = a } end),
                via_update = refused(function()
                    SharedTable.update(b, "a", function() return a end)
                end),
                not_closed = SharedTable.size(b) == 1 and b.a == nil,
                after_unlink = (function()
                    a.b = nil
                    b.a = a
                    return b.a == a
                end)(),
                diamond = copy.left.row == copy.right.row and copy.left.row ~= row,
                diamond_frozen = (function()
                    local frozen = SharedTable.cloneAndFreeze(top, true)
                    return frozen.left.row == frozen.right.row and SharedTable.isFrozen(frozen.left.row)
                end)(),
            }
            "#,
        "cycle",
    );
    for key in [
        "knot",
        "deep_knot",
        "via_new",
        "via_update",
        "not_closed",
        "after_unlink",
        "diamond",
        "diamond_frozen",
    ] {
        assert_eq!(probe(&host, &format!("_G.r.{key}")), "true", "{key}");
    }
    assert_no_script_errors(&host, "cycle");
}

#[test]
fn shared_table_graph_freed_on_drop() {
    let a = SharedTable::new();
    let b = SharedTable::new();
    a.set(
        SharedKey::Text("b".into()),
        Some(SharedValue::Table(b.clone())),
    )
    .unwrap();
    assert!(
        b.set(
            SharedKey::Text("a".into()),
            Some(SharedValue::Table(a.clone()))
        )
        .is_err(),
        "the knot is refused"
    );
    assert!(
        a.set(
            SharedKey::Text("me".into()),
            Some(SharedValue::Table(a.clone()))
        )
        .is_err(),
        "and so is the shortest one"
    );
    let Repr::Mutable(inner) = &a.repr else {
        panic!("a fresh table is mutable")
    };
    let watch = std::sync::Arc::downgrade(inner);
    drop(a);
    drop(b);
    assert!(
        watch.upgrade().is_none(),
        "the graph was freed with its last handle"
    );
}

#[test]
fn shared_table_self_assign_rejected() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local t = SharedTable.new()
            local ok, err = pcall(function() t.me = t end)
            local outer, inner = SharedTable.new(), SharedTable.new()
            outer.inner = inner
            _G.r = {
                refused = not ok,
                as_a_cycle = string.find(tostring(err), "cannot hold itself", 1, true) ~= nil,
                empty = SharedTable.size(t) == 0,
                other_still_works = outer.inner == inner,
            }
            "#,
        "self-assign",
    );
    for key in ["refused", "as_a_cycle", "empty", "other_still_works"] {
        assert_eq!(probe(&host, &format!("_G.r.{key}")), "true", "{key}");
    }
    assert_no_script_errors(&host, "self-assign");
}

#[test]
fn out_of_range_integer_key_rejected() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local t = SharedTable.new()
            local function refused(body)
                local ok, err = pcall(body)
                return not ok and string.find(tostring(err), "64-bit integer", 1, true) ~= nil
            end
            _G.r = {
                big = refused(function() t[1e30] = "a" end),
                bigger = refused(function() t[2e30] = "b" end),
                negative = refused(function() t[-1e30] = "c" end),
                empty = SharedTable.size(t) == 0,
                in_range = select(1, pcall(function() t[2 ^ 40] = "d" end)),
                reads_back = t[2 ^ 40],
            }
            "#,
        "key-range",
    );
    for key in ["big", "bigger", "negative", "empty", "in_range"] {
        assert_eq!(probe(&host, &format!("_G.r.{key}")), "true", "{key}");
    }
    assert_eq!(probe(&host, "_G.r.reads_back"), "d");
    assert_no_script_errors(&host, "key-range");
}

#[test]
fn parallel_rng_deterministic() {
    fn rolls() -> Vec<String> {
        let (_world, host) = host();
        for name in ["G0", "G1", "G2"] {
            parallel_group(
                &host,
                name,
                r#"
                    task.desynchronize()
                    local registry = SharedTable.registry("rolls")
                    registry[script.Parent.Name] = math.random(1, 1000000)
                    "#,
            );
        }
        host.step_simulation(1.0 / 60.0);
        assert_no_script_errors(&host, "lane-rng");
        run_checked(
            &host,
            r#"
                local registry = SharedTable.registry("rolls")
                _G.rolls = table.concat({
                    tostring(registry.G0), tostring(registry.G1), tostring(registry.G2),
                }, ",")
                "#,
            "read-rolls",
        );
        vec![probe(&host, "_G.rolls")]
    }
    let first = rolls();
    assert_eq!(
        first,
        rolls(),
        "the same place rolls the same numbers twice"
    );
    assert!(
        !first[0].contains("nil"),
        "every group rolled something, got {first:?}"
    );
}

#[test]
fn group_rng_independent_of_lane() {
    fn last_group_rolls(noisy_neighbours: bool) -> (String, String, String) {
        let (_world, host) = host();
        let count = host.lane_count() + 1;
        for index in 0..count {
            let last = index + 1 == count;
            let source = if last {
                r#"
                    task.desynchronize()
                    local board = SharedTable.registry("rng")
                    board.last = math.random(1, 1000000)
                    board.unit = math.random()
                    math.randomseed(7)
                    board.seeded = math.random(1, 1000000)
                    "#
                .to_owned()
            } else if noisy_neighbours {
                r#"
                    task.desynchronize()
                    math.randomseed(1)
                    for _ = 1, 100 do
                        math.random()
                    end
                    "#
                .to_owned()
            } else {
                "task.desynchronize()".to_owned()
            };
            parallel_group(&host, &format!("Rng{index}"), &source);
        }
        host.step_simulation(1.0 / 60.0);
        assert_no_script_errors(&host, "group-rng");
        (
            board(&host, "rng", "last"),
            board(&host, "rng", "unit"),
            board(&host, "rng", "seeded"),
        )
    }
    let quiet = last_group_rolls(false);
    let noisy = last_group_rolls(true);
    assert_eq!(
        quiet, noisy,
        "what the neighbours roll or seed does not reach the group"
    );
    assert_ne!(quiet.0, "nil");
    let unit: f64 = quiet.1.parse().expect("math.random() is a number");
    assert!((0.0..1.0).contains(&unit), "in [0, 1), got {unit}");
}

#[test]
fn same_seed_groups_match() {
    let (_world, host) = host();
    host.run("math.randomseed(99)", "serial-seed").unwrap();
    for name in ["SeedA", "SeedB"] {
        parallel_group(
            &host,
            name,
            r#"
                task.desynchronize()
                math.randomseed(1234)
                local board = SharedTable.registry("seeded")
                board[script.Parent.Name] = table.concat({
                    math.random(1, 1000000), math.random(10), math.random(-5, 5),
                }, ",")
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "seeded");
    let a = board(&host, "seeded", "SeedA");
    assert_eq!(a, board(&host, "seeded", "SeedB"));
    assert_ne!(a, "nil");
}

#[test]
fn groups_balanced_across_lanes() {
    let (world, host) = host();
    let lanes = host.lane_count();
    if lanes < 2 {
        return;
    }
    run_checked(
        &host,
        r#"
            for _ = 1, 16 do
                Instance.new("Folder").Parent = world
            end
            "#,
        "pad",
    );
    parallel_group(&host, "First", "task.desynchronize()");
    run_checked(
        &host,
        r#"
            for _ = 1, 7 do
                Instance.new("Folder").Parent = world
            end
            "#,
        "pad-more",
    );
    parallel_group(&host, "Second", "task.desynchronize()");
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "spread");
    let groups: Vec<InstanceId> = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::ExecutionGroup)
        .map(|node| node.id)
        .collect();
    assert_eq!(groups.len(), 2);
    let first = host.lane_of_group(groups[0]).expect("placed");
    let second = host.lane_of_group(groups[1]).expect("placed");
    assert_ne!(
        first, second,
        "two groups on a machine with {lanes} lanes share none"
    );
    assert_eq!(host.parallel_barrier_stats().lanes, 2);

    parallel_group(&host, "Third", "task.desynchronize()");
    host.step_simulation(1.0 / 60.0);
    assert_eq!(host.lane_of_group(groups[0]), Some(first));
    assert_eq!(host.lane_of_group(groups[1]), Some(second));
    let third = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::ExecutionGroup)
        .map(|node| node.id)
        .max()
        .unwrap();
    let third_lane = host.lane_of_group(third).expect("placed");
    if lanes > 2 {
        assert!(third_lane != first && third_lane != second);
    }
    host.run(r#"world.First:Destroy()"#, "destroy").unwrap();
    host.step_simulation(1.0 / 60.0);
    assert_eq!(host.lane_of_group(groups[0]), None);
    parallel_group(&host, "Fourth", "task.desynchronize()");
    host.step_simulation(1.0 / 60.0);
    let fourth = world
        .borrow()
        .instances()
        .iter()
        .filter(|node| node.class == ClassId::ExecutionGroup)
        .map(|node| node.id)
        .max()
        .unwrap();
    if lanes == 2 {
        assert_eq!(
            host.lane_of_group(fourth),
            Some(first),
            "the freed lane is reused"
        );
    }
}

#[test]
fn lane_count_is_fixed() {
    let (_world, host) = host();
    let count = host.lane_count();
    assert!((1..=8).contains(&count));
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
        assert_eq!(host.lane_count(), count);
    }
}

#[test]
fn worker_error_reported_after_barrier() {
    let (_world, host) = host();
    if host.lane_count() < 2 {
        return;
    }
    run_checked(
        &host,
        r#"
            local probe = Object.block()
            probe.Name = "Probe"
            probe.Parent = world
            _G.listener = {}
            game:GetService("Scripts").Error:Connect(function(message)
                world.Probe.Name = "AfterError"
                table.insert(_G.listener, message)
            end)
            "#,
        "listener",
    );
    parallel_group(
        &host,
        "Breaks",
        r#"
            task.desynchronize()
            error("the lane failed")
            "#,
    );
    parallel_group(
        &host,
        "Reads",
        r#"
            task.desynchronize()
            local seen = SharedTable.registry("seen")
            local other = 0
            for i = 1, 20000 do
                if world.Probe.Name ~= "Probe" then
                    other += 1
                end
            end
            seen.other = other
            seen.done = true
            "#,
    );
    host.step_simulation(1.0 / 60.0);

    assert_eq!(board(&host, "seen", "done"), "true", "the reading lane ran");
    assert_eq!(
        board(&host, "seen", "other"),
        "0",
        "no parallel read saw the listener's write"
    );
    assert_eq!(
        probe(&host, r#"world:FindFirstChild("AfterError") ~= nil"#),
        "true",
        "and the listener ran, after the join"
    );
    assert_eq!(probe(&host, "#_G.listener"), "1");
    assert!(probe(&host, "_G.listener[1]").contains("the lane failed"));
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert_eq!(
        errors.len(),
        1,
        "the failure reached the console once, got {errors:?}"
    );
    assert!(errors[0].contains("the lane failed"));
}

#[test]
fn inline_lane_error_reported_after_phase() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            _G.phase_at_listener = nil
            game:GetService("Scripts").Error:Connect(function()
                _G.phase_at_listener = task.isParallel and tostring(task.isParallel()) or "unknown"
                _G.write_ok = pcall(function()
                    Instance.new("Folder").Parent = world
                end)
            end)
            "#,
        "listener",
    );
    parallel_group(
        &host,
        "Breaks",
        r#"
            task.desynchronize()
            error("inline failure")
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        host.parallel_barrier_stats().worker_threads,
        1,
        "one lane runs inline"
    );
    assert_eq!(
        probe(&host, "_G.write_ok"),
        "true",
        "the listener could write the DataModel"
    );
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert_eq!(errors.len(), 1, "got {errors:?}");
    assert!(errors[0].contains("inline failure"));
}

#[test]
fn declared_queries_run_in_parallel_phase() {
    let errors = parallel_errors(
        r#"
            local part = Object.block()
            part.Parent = world
            local model = Instance.new("Object")
            local brick = Object.block()
            brick.Parent = model
            model.Parent = world
            local player = game:GetService("Players"):GetPlayers()[1]
            local movement = player.Controlled:GetComponent(Movement)
            local camera = world.CurrentCamera
            local settings = game:GetService("Settings")
            task.desynchronize()
            assert(part:GetComponent(RigidBody).Mass > 0)
            assert(typeof(part:GetComponent(RigidBody):GetVelocityAtPosition(Vector3.zero)) == "Vector3")
            local _, size = model:GetBoundingBox()
            assert(size.X > 0 and model:GetExtentsSize().X > 0 and model:GetScale() == 1)
            assert(movement.Mode ~= nil)
            assert(typeof(camera:GetRenderTransform()) == "Transform" and camera:GetRoll() == 0)
            assert(settings:Get("Physics.Gravity") > 0 and settings.Physics.Gravity > 0)
            task.synchronize()
            _G.queried = true
            "#,
    );
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn builtin_addition_shares_handle_across_groups() {
    let (world, host) = host();
    parallel_group(
        &host,
        "Listeners",
        r#"
            Geometry.Added:Connect(function(object, geometry)
                world:SetAttribute("GeometryHandle", tostring(geometry.Kind))
            end)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        local thing = Instance.new("Object")
        thing.Parent = world
        thing:AddComponent(Geometry)
        "#,
        "add",
    );
    for _ in 0..3 {
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "listen");
    assert_eq!(
        world
            .borrow()
            .instances()
            .attribute(world.borrow().world_root_id(), "GeometryHandle")
            .cloned(),
        Some(crate::reflection::Variant::String("Geometry".into()))
    );
}

#[test]
fn component_handle_is_not_constructor_child() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
        local body = Object.block()
        body.Parent = world
        local look = body:GetComponent(Renderable)
        local ok = pcall(function()
            Instance.new("Folder", { look })
        end)
        assert(not ok, "a handle is refused")
        assert(body.Parent == world, "and the Object stays")
        "#,
        "constructor",
    );
}
