use crate::WorldRef;
use crate::instance::{ClassId, InstanceComponent};
use crate::providers::{Providers, Side};
use crate::reflection::Variant;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::tests::{assert_no_script_errors, host, run_checked};
use crate::session::HttpResponse;
use crate::world::World;

fn group_with_script(host: &ScriptHost, name: &str, mode: &str, source: &str) {
    run_checked(
        host,
        &format!(
            r#"
                local group = Instance.new("ExecutionGroup")
                group.Name = "{name}"
                group.ExecutionMode = Enum.ExecutionMode.{mode}
                group.Parent = world
                local script = Instance.new("Script")
                script.Name = "Worker"
                script.Source = [==[{source}]==]
                script.Parent = group
                "#
        ),
        "make-group",
    );
}

fn errors_of(host: &ScriptHost) -> Vec<String> {
    host.drain_logs()
        .into_iter()
        .filter(|log| log.level == ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect()
}

fn attribute_number(world: &WorldRef, name: &str) -> Option<f64> {
    let world = world.borrow();
    let world_root = world.world_root_id();
    match world.node(world_root)?.attributes.get(name)? {
        Variant::Float(value) => Some(*value),
        Variant::Int(value) => Some(*value as f64),
        _ => None,
    }
}

fn attribute_is_true(world: &WorldRef, name: &str) -> bool {
    let world = world.borrow();
    let world_root = world.world_root_id();
    matches!(
        world
            .node(world_root)
            .and_then(|node| node.attributes.get(name)),
        Some(Variant::Bool(true))
    )
}

#[test]
fn coroutines_share_lane_per_state() {
    let (world, host) = host();
    for name in ["Left", "Right"] {
        group_with_script(
            &host,
            name,
            "Serial",
            r#"
                while world:GetAttribute("go") ~= true do task.wait() end
                task.desynchronize()
                task.synchronize()
                world:SetAttribute("finished", (world:GetAttribute("finished") or 0) + 1)
                "#,
        );
    }
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "serial-start");
    run_checked(
        &host,
        r#"
            world.Left.ExecutionMode = Enum.ExecutionMode.Parallel
            world.Right.ExecutionMode = Enum.ExecutionMode.Parallel
            world:SetAttribute("go", true)
            "#,
        "flip",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "after-flip");
    let stats = host.parallel_barrier_stats();
    assert_eq!(stats.groups, 2, "both groups had work");
    assert_eq!(stats.items, 2, "one desynchronized coroutine each");
    assert_eq!(
        stats.lanes, 1,
        "two coroutines of the main state are one lane, whatever their groups' lanes are"
    );
    assert_eq!(stats.worker_threads, 1);
    assert_eq!(
        attribute_number(&world, "finished"),
        Some(2.0),
        "and both came back"
    );
}

#[test]
fn group_signal_wait_state() {
    let (world, host) = host();
    group_with_script(
        &host,
        "Watcher",
        "Parallel",
        r#"
            local child = world.ChildAdded:Wait()
            world:SetAttribute("saw", child.Name)
            local late = world:WaitForChild("Later")
            world:SetAttribute("waited", late.Name == "Later")
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        host.open_group_vm_count(),
        1,
        "the group's script runs in a lane state"
    );
    run_checked(
        &host,
        r#"Instance.new("Folder", world).Name = "Arrived""#,
        "add",
    );
    host.step_simulation(1.0 / 60.0);
    run_checked(
        &host,
        r#"Instance.new("Folder", world).Name = "Later""#,
        "add-later",
    );
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "group-wait");
    let world = world.borrow();
    let world_root = world.world_root_id();
    let saw = world
        .node(world_root)
        .unwrap()
        .attributes
        .get("saw")
        .cloned();
    assert!(
        matches!(saw, Some(Variant::String(ref name)) if name == "Arrived"),
        "the waiter got the child as its own state's userdata, got {saw:?}"
    );
    drop(world);
}

#[test]
fn group_service_result_state() {
    let (world, host) = host();
    host.run(
        "game:GetService(\"Http\").HttpEnabled = true",
        "enable-http",
    )
    .unwrap();
    group_with_script(
        &host,
        "Fetcher",
        "Parallel",
        r#"
            local Http = game:GetService("Http")
            local response = Http:Request({ Url = "https://example.com/data" })
            world:SetAttribute("http", response.Headers["Content-Type"] .. ":" .. response.Body)
            local store = game:GetService("Storage"):Open("scores")
            store:Set("Tester", { nested = { value = 41 } })
            local updated = store:Update("Tester", function(old)
                old.nested.value = old.nested.value + 1
                return old
            end)
            world:SetAttribute("store", updated.nested.value)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    assert_eq!(requests.len(), 1);
    complete_http(
        &host,
        requests[0].call_id,
        Ok(HttpResponse {
            status_code: 200,
            status_message: "OK".to_owned(),
            headers: vec![("Content-Type".to_owned(), "text/plain".to_owned())],
            body: "hello".to_owned(),
        }),
    );
    let mut stores = Providers::in_memory();
    for _ in 0..8 {
        host.settle_service_requests(&mut stores, Side::Authority);
        host.step_simulation(1.0 / 60.0);
    }
    assert_no_script_errors(&host, "group-services");
    let world = world.borrow();
    let world_root = world.world_root_id();
    let node = world.node(world_root).unwrap();
    assert!(
        matches!(node.attributes.get("http"), Some(Variant::String(s)) if s == "text/plain:hello"),
        "the HTTP response table was built in the lane state, got {:?}",
        node.attributes.get("http")
    );
    assert!(
        matches!(node.attributes.get("store"), Some(Variant::Float(n)) if *n == 42.0)
            || matches!(node.attributes.get("store"), Some(Variant::Int(42))),
        "the store's value and the Update transform's argument were built in the lane state, got {:?}",
        node.attributes.get("store")
    );
}

#[test]
fn group_close_callback_state() {
    let (world, host) = host();
    group_with_script(
        &host,
        "Saver",
        "Parallel",
        r#"
            game:BindToClose(function()
                task.wait(0.05)
                world:SetAttribute("closed", true)
            end)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(host.open_group_vm_count(), 1);
    host.close();
    assert_no_script_errors(&host, "close");
    assert!(
        attribute_is_true(&world, "closed"),
        "the lane-state callback ran to its end"
    );
}

#[test]
fn group_render_binding_state() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
            local group = Instance.new("ExecutionGroup")
            group.Name = "Hud"
            group.ExecutionMode = Enum.ExecutionMode.Parallel
            group.Parent = world
            local script = Instance.new("Script")
            script.RunsOn = Enum.RunsOn.Client
            script.StartsEarly = true
            script.Source = [==[
                game:GetService("Time"):BindRender(100, function(dt)
                    world:SetAttribute("rendered", (world:GetAttribute("rendered") or 0) + 1)
                end)
            ]==]
            script.Parent = game:GetService("Client")
            "#,
        "bind",
    );
    host.step(1.0 / 60.0);
    host.step(1.0 / 60.0);
    assert_no_script_errors(&host, "render");
    assert_eq!(attribute_number(&world, "rendered"), Some(2.0));
}

#[test]
fn remote_callback_uses_registering_identity() {
    let (world, host) = host();
    host.allow_local_scripts();
    run_checked(
        &host,
        r#"
            local remote = Instance.new("RemoteFunction", game:GetService("Shared"))
            remote.Name = "Ask"
            local script = Instance.new("Script")
            script.RunsOn = Enum.RunsOn.Client
            script.StartsEarly = true
            script.Source = [==[
                game:GetService("Shared").Ask.OnClientInvoke = function()
                    return game:GetService("Network").IsClient
                end
            ]==]
            script.Parent = game:GetService("Client")
            "#,
        "register",
    );
    host.step_simulation(1.0 / 60.0);
    let remote = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child(storage, "Ask", false)
            .unwrap()
    };
    let call = host.begin_remote_invocation(remote, None, &[]);
    let answer = host
        .drain_remote_invocation_results()
        .into_iter()
        .find(|finished| finished.call_id == call)
        .expect("a callback that does not yield answers at once");
    assert_eq!(
        answer.result,
        Ok(vec![asterune_game_protocol::RemoteValue::Bool(true)])
    );
}

#[test]
fn bindable_rejects_cross_state_callback() {
    let (_world, host) = host();
    group_with_script(
        &host,
        "Provider",
        "Parallel",
        r#"
            local bindable = Instance.new("BindableFunction")
            bindable.Name = "Ask"
            bindable.OnInvoke = function() return 1 end
            bindable.Parent = world
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    host.run("world.Ask:Invoke()", "cross-invoke").unwrap();
    let errors = errors_of(&host);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("another ExecutionGroup's Astra state")),
        "expected a refusal that names the boundary, got {errors:?}"
    );
}

#[test]
fn reenabled_script_restarts() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local script = Instance.new("Script")
            script.Name = "Counter"
            script.Source = 'world:SetAttribute("runs", (world:GetAttribute("runs") or 0) + 1)'
            script.Parent = game:GetService("Server")
            "#,
        "make-script",
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(attribute_number(&world, "runs"), Some(1.0));
    let topology = world.borrow().instances().topology_revision();
    run_checked(
        &host,
        r#"
            local script = game:GetService("Server").Counter
            script.Disabled = true
            script.Disabled = false
            "#,
        "toggle",
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        world.borrow().instances().topology_revision(),
        topology,
        "the toggle is not a topology change"
    );
    assert_eq!(
        attribute_number(&world, "runs"),
        Some(2.0),
        "re-enabling starts the script"
    );
    run_checked(
        &host,
        r#"
            game:GetService("Server").Counter.Source =
                'world:SetAttribute("runs", (world:GetAttribute("runs") or 0) + 10)'
            "#,
        "rewrite",
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        attribute_number(&world, "runs"),
        Some(12.0),
        "a Source edit runs the new source"
    );
    {
        let mut world = world.borrow_mut();
        let service = world.data_model.get_service(ClassId::Server).unwrap();
        let id = world
            .instances()
            .find_first_child(service, "Counter", false)
            .unwrap();
        if let Some(node) = world.node_mut(id)
            && let InstanceComponent::Script(script) = &mut node.component
        {
            script.disabled = true;
        }
        world.instances_mut().notify_changed(id, "Disabled");
        if let Some(node) = world.node_mut(id)
            && let InstanceComponent::Script(script) = &mut node.component
        {
            script.disabled = false;
        }
        world.instances_mut().notify_changed(id, "Disabled");
    }
    host.step_simulation(1.0 / 60.0);
    assert_eq!(
        attribute_number(&world, "runs"),
        Some(22.0),
        "a reflection write counts"
    );
}

#[test]
fn spawned_thread_budget() {
    let (world, host) = host();
    host.set_instruction_budget(100_000);
    run_checked(
        &host,
        r#"
            for i = 1, 60000 do end
            task.spawn(function()
                for i = 1, 60000 do end
                world:SetAttribute("child", true)
            end)
            for i = 1, 30000 do end
            world:SetAttribute("parent", true)
            "#,
        "budgets",
    );
    assert!(
        attribute_is_true(&world, "child"),
        "the child was not charged for the parent"
    );
    assert!(
        attribute_is_true(&world, "parent"),
        "nor the parent for the child"
    );
}

#[test]
fn host_callback_budget_reset() {
    let world = WorldRef::new(World::new());
    let client = ScriptHost::new_client(world.clone(), "Client").unwrap();
    client.set_instruction_budget(100_000);
    run_checked(
        &client,
        r#"
            game:GetService("Time"):BindRender(1, function()
                for i = 1, 60000 do end
                world:SetAttribute("rendered", true)
            end)
            "#,
        "bind",
    );
    client.run("for i = 1, 60000 do end", "heavy").unwrap();
    client.render_step(1.0 / 60.0);
    assert_no_script_errors(&client, "render-after-heavy");
    assert!(attribute_is_true(&world, "rendered"));
}

#[test]
fn spawned_error_reaches_console_and_script_context() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            game:GetService("Scripts").Error:Connect(function(message)
                world:SetAttribute("reported", message)
            end)
            "#,
        "listen",
    );
    host.run(
        r#"task.spawn(function() error("spawned failure") end)"#,
        "spawn",
    )
    .unwrap();
    let errors = errors_of(&host);
    assert!(
        errors.iter().any(|error| error.contains("spawned failure")),
        "the error is in the script log, got {errors:?}"
    );
    let reported = {
        let world = world.borrow();
        let world_root = world.world_root_id();
        world
            .node(world_root)
            .unwrap()
            .attributes
            .get("reported")
            .cloned()
    };
    assert!(
        matches!(reported, Some(Variant::String(ref s)) if s.contains("spawned failure")),
        "and reached Scripts.Error, got {reported:?}"
    );
}

#[test]
fn networked_invoke_callback_yields() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local remote = Instance.new("RemoteFunction", game:GetService("Shared"))
            remote.Name = "Slow"
            remote.OnServerInvoke = function(player, value)
                task.wait(0.1)
                local Http = game:GetService("Http")
                return player.UserId, value * 2
            end
            local missing = Instance.new("RemoteFunction", game:GetService("Shared"))
            missing.Name = "Unset"
            "#,
        "register",
    );
    let (slow, unset) = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        (
            world
                .instances()
                .find_first_child(storage, "Slow", false)
                .unwrap(),
            world
                .instances()
                .find_first_child(storage, "Unset", false)
                .unwrap(),
        )
    };
    let call = host.begin_remote_invocation(
        slow,
        Some(7),
        &[asterune_game_protocol::RemoteValue::Number(21.0)],
    );
    assert!(
        host.drain_remote_invocation_results().is_empty(),
        "the callback is waiting; nothing has answered"
    );
    let mut answer = None;
    for _ in 0..30 {
        host.step_simulation(1.0 / 60.0);
        if let Some(finished) = host
            .drain_remote_invocation_results()
            .into_iter()
            .find(|finished| finished.call_id == call)
        {
            answer = Some(finished.result);
            break;
        }
    }
    assert_eq!(
        answer,
        Some(Ok(vec![
            asterune_game_protocol::RemoteValue::Number(7.0),
            asterune_game_protocol::RemoteValue::Number(42.0),
        ])),
        "the answer came once the callback finished yielding"
    );
    let call = host.begin_remote_invocation(unset, Some(7), &[]);
    let missing = host
        .drain_remote_invocation_results()
        .into_iter()
        .find(|finished| finished.call_id == call)
        .expect("a missing callback answers at once");
    assert_eq!(
        missing.result,
        Err("RemoteFunction has no OnServerInvoke callback".to_owned())
    );
}

#[test]
fn networked_invoke_times_out() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local remote = Instance.new("RemoteFunction", game:GetService("Shared"))
            remote.Name = "Forever"
            remote.OnServerInvoke = function() task.wait(1e9) end
            "#,
        "register",
    );
    let remote = {
        let world = world.borrow();
        let storage = world.data_model.get_service(ClassId::Shared).unwrap();
        world
            .instances()
            .find_first_child(storage, "Forever", false)
            .unwrap()
    };
    let call = host.begin_remote_invocation(remote, Some(7), &[]);
    host.step_simulation(1.0);
    assert!(host.drain_remote_invocation_results().is_empty());
    host.step_simulation(700.0);
    let finished = host
        .drain_remote_invocation_results()
        .into_iter()
        .find(|finished| finished.call_id == call)
        .expect("the deadline answers");
    assert!(
        finished
            .result
            .as_ref()
            .is_err_and(|error| error.contains("did not answer")),
        "got {:?}",
        finished.result
    );
    assert!(
        host.ctx.invocations.borrow().is_empty(),
        "and the record of the call is gone"
    );
}

#[test]
fn memory_cap_includes_lane_states() {
    let (_world, host) = host();
    let limit = host.used_memory() + 3 * 1024 * 1024;
    host.set_state_memory_limit(limit).unwrap();
    let before = host.used_memory();
    group_with_script(
        &host,
        "Hoarder",
        "Parallel",
        r#"
            local ok, err = pcall(function()
                _G.keep = string.rep("x", 8 * 1024 * 1024)
            end)
            world:SetAttribute("refused", not ok)
            _G.small = string.rep("y", 256 * 1024)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    assert_eq!(host.open_group_vm_count(), 1);
    assert_no_script_errors(&host, "hoard");
    assert!(
        attribute_is_true(&_world, "refused"),
        "an allocation past the cap is refused in the lane state too"
    );
    let by_state = host.used_memory_by_state();
    assert_eq!(by_state.len(), 2, "main and one lane: {by_state:?}");
    assert!(
        by_state[1].1 > 256 * 1024,
        "the lane's own heap is counted: {by_state:?}"
    );
    assert!(
        host.used_memory() >= before + 256 * 1024,
        "and the total includes it"
    );
    host.set_state_memory_limit(0).unwrap();
    run_checked(&host, r#"world:SetAttribute("refused", false)"#, "reset");
    run_checked(
        &host,
        r#"
            local script = Instance.new("Script")
            script.Source = [==[
                local ok = pcall(function() _G.big = string.rep("x", 8 * 1024 * 1024) end)
                world:SetAttribute("allowed", ok)
            ]==]
            script.Parent = world.Hoarder
            "#,
        "hoard-again",
    );
    host.step_simulation(1.0 / 60.0);
    assert!(attribute_is_true(&_world, "allowed"));
}

#[test]
fn module_compile_error_not_cycle() {
    let (_world, host) = host();
    run_checked(
        &host,
        r#"
            local module = Instance.new("ModuleScript", game:GetService("Shared"))
            module.Name = "Broken"
            module.Source = "return { value = "
            "#,
        "make-module",
    );
    for _ in 0..2 {
        host.run(
            r#"require(game:GetService("Shared").Broken)"#,
            "require-broken",
        )
        .unwrap();
        let errors = errors_of(&host);
        assert!(!errors.is_empty(), "the compile error is reported");
        assert!(
            errors.iter().all(|error| !error.contains("cyclic")),
            "and it is the compile error, not a cycle: {errors:?}"
        );
    }
    run_checked(
        &host,
        r#"
            game:GetService("Shared").Broken.Source = "return { value = 5 }"
            assert(require(game:GetService("Shared").Broken).value == 5)
            "#,
        "require-fixed",
    );
    host.run(
        r#"
            local storage = game:GetService("Shared")
            local a = Instance.new("ModuleScript", storage)
            a.Name = "A"
            a.Source = "return require(game:GetService('Shared').B)"
            local b = Instance.new("ModuleScript", storage)
            b.Name = "B"
            b.Source = "return require(game:GetService('Shared').A)"
            require(a)
            "#,
        "cycle",
    )
    .unwrap();
    let errors = errors_of(&host);
    assert!(
        errors.iter().any(|error| error.contains("cyclic")),
        "got {errors:?}"
    );
}

#[test]
fn destroy_releases_callbacks_and_group_state() {
    let (_world, host) = host();
    let hubs_before = host.ctx.instance_events.borrow().len();
    let keyed_before = host.ctx.keyed_instance_events.borrow().len();
    run_checked(
        &host,
        r#"
            for i = 1, 200 do
                local part = Object.block({ Parent = world })
                part.Touched:Connect(function() end)
                part:GetPropertyChangedSignal("Name"):Connect(function() end)
                part.ChildAdded:Connect(function() end)
                task.spawn(function() part.Destroying:Wait() end)
                local remote = Instance.new("BindableFunction", part)
                remote.OnInvoke = function() end
                local group = Instance.new("ExecutionGroup", part)
                local script = Instance.new("Script", group)
                script.Source = "_G.mine = true"
                part:Destroy()
            end
            "#,
        "churn",
    );
    host.step_simulation(1.0 / 60.0);
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "churn");
    assert_eq!(
        host.ctx.instance_events.borrow().len(),
        hubs_before,
        "ordinary hubs"
    );
    assert_eq!(
        host.ctx.keyed_instance_events.borrow().len(),
        keyed_before,
        "keyed hubs"
    );
    assert!(host.ctx.touched.borrow().is_empty(), "touch hubs");
    assert!(host.ctx.remote_callbacks.borrow().is_empty(), "callbacks");
    assert!(
        host.ctx.signal_waits.borrow().is_empty(),
        "the cancel registry follows the hubs"
    );
    assert!(
        host.ctx.parallel.globals.borrow().is_empty(),
        "group globals"
    );
    assert!(
        host.ctx.auto_started_scripts.borrow().is_empty(),
        "started scripts"
    );
}

#[test]
fn close_waits_for_parked_callback() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            game:BindToClose(function()
                local child = world:WaitForChild("Never", 0.5)
                world:SetAttribute("closed", child == nil)
            end)
            "#,
        "bind",
    );
    host.close();
    assert!(
        attribute_is_true(&world, "closed"),
        "the callback ran to its end"
    );
    assert!(!host.close_pending());
}

#[test]
fn close_ignores_unrelated_sleepers() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            task.spawn(function() task.wait(20) end)
            game:BindToClose(function() world:SetAttribute("quick", true) end)
            "#,
        "bind-quick",
    );
    let started = host.ctx.scheduler.borrow().time;
    host.close();
    assert!(attribute_is_true(&world, "quick"));
    assert!(
        host.ctx.scheduler.borrow().time - started < 1.0,
        "a finished callback does not keep close stepping for a sleeper it never waited on"
    );

    run_checked(
        &host,
        r#"
            game:BindToClose(function()
                local store = game:GetService("Storage"):Open("saves")
                store:Set("last", 1)
                world:SetAttribute("saved", true)
            end)
            "#,
        "bind-store",
    );
    host.close();
    assert!(
        host.close_pending(),
        "a callback waiting on the embedder's answer is handed back to the embedder"
    );
    let mut stores = Providers::in_memory();
    host.settle_service_requests(&mut stores, Side::Authority);
    host.step_simulation(1.0 / 60.0);
    assert!(!host.close_pending());
    assert!(attribute_is_true(&world, "saved"));
}

#[test]
fn task_cancel_finds_parked_coroutine() {
    let (world, host) = host();
    host.run(
        "game:GetService(\"Http\").HttpEnabled = true",
        "enable-http",
    )
    .unwrap();
    run_checked(
        &host,
        r#"
            local function mark(name) world:SetAttribute(name, true) end
            local waits = {
                signal = task.spawn(function() world.ChildAdded:Wait() mark("signal") end),
                child = task.spawn(function() world:WaitForChild("Late") mark("child") end),
                http = task.spawn(function()
                    game:GetService("Http"):Request({ Url = "https://example.com" })
                    mark("http")
                end),
                store = task.spawn(function()
                    game:GetService("Storage"):Open("s"):Get("k")
                    mark("store")
                end),
                sleep = task.spawn(function() task.wait(0.01) mark("sleep") end),
                deferred = task.defer(function() mark("deferred") end),
            }
            for _, thread in pairs(waits) do
                task.cancel(thread)
                assert(coroutine.status(thread) == "suspended")
            end
            "#,
        "park-and-cancel",
    );
    assert!(
        host.ctx.signal_waits.borrow().is_empty(),
        "the signal wait is forgotten"
    );
    assert!(host.ctx.pending_child_waits.borrow().is_empty());
    assert!(host.ctx.pending_http.borrow().is_empty());
    assert!(host.ctx.pending_data_stores.borrow().is_empty());
    assert!(host.ctx.data_store_operations.borrow().is_empty());
    assert!(host.ctx.scheduler.borrow().sleeping.is_empty());
    assert!(host.ctx.scheduler.borrow().deferred.is_empty());
    let requests = crate::scripting::tests::drain_http_requests(&mut host.world_ref().borrow_mut());
    for request in &requests {
        complete_http(
            &host,
            request.call_id,
            Ok(HttpResponse {
                status_code: 200,
                status_message: "OK".to_owned(),
                headers: Vec::new(),
                body: String::new(),
            }),
        );
    }
    let mut stores = Providers::in_memory();
    host.settle_service_requests(&mut stores, Side::Authority);
    run_checked(
        &host,
        r#"Instance.new("Folder", world).Name = "Late""#,
        "late",
    );
    host.step_simulation(1.0 / 60.0);
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "after-cancel");
    for name in ["signal", "child", "http", "store", "sleep", "deferred"] {
        assert!(
            !attribute_is_true(&world, name),
            "{name} was cancelled and must not wake"
        );
    }
}

#[test]
fn task_cancel_finds_barrier_coroutine() {
    let (world, host) = host();
    group_with_script(
        &host,
        "Cancelled",
        "Parallel",
        r#"
            local worker = task.spawn(function()
                task.desynchronize()
                task.synchronize()
                world:SetAttribute("ran", true)
            end)
            task.cancel(worker)
            "#,
    );
    host.step_simulation(1.0 / 60.0);
    host.step_simulation(1.0 / 60.0);
    assert_no_script_errors(&host, "cancel-parallel");
    assert_eq!(
        host.parallel_barrier_stats().items,
        0,
        "nothing reached the barrier"
    );
    assert!(!attribute_is_true(&world, "ran"));
}

#[test]
fn coroutine_resume_via_executor() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scripting");
    let mut offenders = Vec::new();
    fn walk(dir: &std::path::Path, offenders: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("scripting sources are readable") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name == "tests") {
                    continue;
                }
                walk(&path, offenders);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs")
                || path
                    .file_name()
                    .is_some_and(|name| name == "executor.rs" || name == "tests.rs")
            {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("source is readable");
            for (number, line) in source.lines().enumerate() {
                if line.contains(".resume::<") || line.contains(".resume(") {
                    offenders.push(format!(
                        "{}:{}: {}",
                        path.display(),
                        number + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    walk(&root, &mut offenders);
    assert!(
        offenders.is_empty(),
        "coroutines are resumed through Ctx::resume_thread and nowhere else:\n{}",
        offenders.join("\n")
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
fn pattern_steps_are_counted_as_safepoints() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local found = 0
            for i = 1, 200000 do
                if string.match("let x = 42;", "^%a+", 1) then
                    found += 1
                end
            end
            world:SetAttribute("found", found)
            "#,
        "quick",
    );
    assert_eq!(attribute_number(&world, "found"), Some(200000.0));
    host.set_instruction_budget(100_000);
    host.run(
        r#"string.match(string.rep("a", 30000), string.rep("a?", 30000) .. string.rep("a", 30000))"#,
        "runaway",
    )
    .unwrap();
    let logs: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    assert!(
        logs.iter()
            .any(|message| message.contains("Game script timeout")
                || message.contains("pattern too complex")),
        "the runaway match was stopped: {logs:?}"
    );
}
