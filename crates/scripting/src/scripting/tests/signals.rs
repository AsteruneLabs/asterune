use glam::Vec3;

use crate::instance::{ClassId, InstanceComponent};
use crate::scripting::instances::tree::cached_instance_value;
use crate::scripting::tests::{host, run_checked};

#[test]
fn signal_wait_returns_arguments() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        _G.result = nil
        local part = Object.block()
        part.Name = "Trigger"
        part:RemoveComponent(RigidBody)
        part:GetComponent(Geometry).Size = Vector3.new(8, 8, 8)
        part.Position = Vector3.new(0, 2, 0)
        part.Parent = world
        task.spawn(function()
            local hit = part.Touched:Wait()
            _G.result = hit.Name
        end)
        "#,
        "wait-test",
    );
    world
        .borrow_mut()
        .add_player_with_body(1, "alice", Vec3::ZERO);
    for _ in 0..4 {
        world.borrow_mut().step(1.0 / 240.0);
        host.dispatch_touches();
    }
    run_checked(
        &host,
        r#"assert(_G.result ~= nil, "Touched:Wait() never resumed its thread")"#,
        "wait-assert",
    );
}

#[test]
fn signal_lowercase_wait_aliases_wait() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        local part = Object.block()
        assert(part.Touched.Wait == part.Touched.wait,
            "the lowercase alias must resolve to the same function")
        "#,
        "lowercase-wait",
    );
}

#[test]
fn signal_once_fires_once() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.calls = 0
        local event = Instance.new("BindableEvent")
        event.Event:Once(function()
            _G.calls = _G.calls + 1
            if _G.calls < 5 then
                event:Fire()
            end
        end)
        event:Fire()
        assert(_G.calls == 1, "Once fired " .. tostring(_G.calls) .. " times")
        "#,
        "once-test",
    );
}

#[test]
fn repeated_wait_parks_for_next_fire() {
    let (_, host) = host();
    run_checked(
        &host,
        r#"
        _G.wakes = 0
        RewaitEvent = Instance.new("BindableEvent")
        task.spawn(function()
            while true do
                RewaitEvent.Event:Wait()
                _G.wakes = _G.wakes + 1
            end
        end)
        RewaitEvent:Fire()
        "#,
        "rewait-test",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        assert(_G.wakes == 1, "one fire woke the waiter " .. tostring(_G.wakes) .. " times")
        RewaitEvent:Fire()
        "#,
        "rewait-again",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(_G.wakes == 2, "two fires woke the waiter " .. tostring(_G.wakes) .. " times")"#,
        "rewait-check",
    );
}

#[test]
fn unobserved_events_lazy() {
    let (world, host) = host();
    host.lua.gc_stop();
    let world_root = world.borrow().world_root_id();
    run_checked(
        &host,
        "world.ChildAdded:Connect(function() end):Disconnect()",
        "disconnect",
    );
    let add = |name| {
        let mut world = world.borrow_mut();
        let arena = world.instances_mut();
        let id = arena.allocate(ClassId::Folder, name, InstanceComponent::None);
        arena.set_parent(id, Some(world_root)).unwrap();
        id
    };
    let silent = add("Unobserved");
    host.dispatch_instance_events();
    assert!(
        cached_instance_value(&host.lua, &host.ctx, silent)
            .unwrap()
            .is_none(),
        "unused event payloads must not populate the Lua instance cache"
    );
    run_checked(
        &host,
        r#"
        world.DescendantAdded:Connect(function(child) _G.observed = child.Name end)
        task.spawn(function() _G.waited = world.ChildAdded:Wait().Name end)
    "#,
        "subscribe",
    );
    add("Observed");
    host.dispatch_instance_events();
    run_checked(
        &host,
        "assert(_G.observed == 'Observed' and _G.waited == 'Observed')",
        "delivery",
    );
}

fn ping_event(
    world: &crate::WorldRef,
) -> crate::world_api::Handle<crate::world_api::BindableEvent> {
    let world = world.borrow();
    let read = crate::world_api::WorldRead::new(&world);
    let shared = read.shared().unwrap();
    read.find_first_child(shared, "Ping").unwrap().unwrap()
}

const PING: &str = r#"
    _G.heard = {}
    local event = Instance.new("BindableEvent")
    event.Name = "Ping"
    event.Parent = game:GetService("Shared")
    event.Event:Connect(function(...)
        table.insert(_G.heard, { ... })
    end)
"#;

#[test]
fn bindable_event_receives_rust_dispatch() {
    let (world, host) = host();
    run_checked(&host, PING, "ping");
    let event = ping_event(&world);
    world.borrow_mut().add_player(1, "Ann");
    let player = world.borrow().data_model.player_instance(1).unwrap();
    {
        let mut world = world.borrow_mut();
        let mut scene = crate::world_api::WorldEdit::new(&mut world);
        scene
            .fire_bindable(
                event,
                (
                    crate::world_api::RemoteValue::Instance(player),
                    "hi".to_owned(),
                    3.0,
                ),
            )
            .unwrap();
    }
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"
        assert(#_G.heard == 1, "heard " .. #_G.heard)
        local who, text, n = table.unpack(_G.heard[1])
        assert(who == game:GetService("Players"):GetPlayerByUserId(1), tostring(who))
        assert(text == "hi" and n == 3, tostring(text) .. " " .. tostring(n))
        "#,
        "heard",
    );
}

#[test]
fn bindable_event_fires_reach_rust_once() {
    let (world, host) = host();
    run_checked(&host, PING, "ping");
    let event = ping_event(&world);
    run_checked(
        &host,
        r#"
        local event = game:GetService("Shared").Ping
        event:Fire("one", 1)
        event:Fire(function() end)
        "#,
        "fire",
    );
    host.step(1.0 / 60.0);
    run_checked(
        &host,
        r#"assert(#_G.heard == 2, "heard " .. #_G.heard)"#,
        "heard",
    );
    let world = world.borrow();
    let (fired, _) = crate::world_api::WorldRead::new(&world).bindable_fires_since(0);
    let fired: Vec<_> = fired.iter().filter(|fired| fired.is(event)).collect();
    assert_eq!(fired.len(), 1, "a function does not cross to Rust");
    assert_eq!(fired[0].arguments[0].as_str(), Some("one"));
    assert_eq!(
        fired[0].arguments[1],
        crate::world_api::RemoteValue::Number(1.0)
    );
}

fn function_named(
    world: &crate::WorldRef,
    name: &str,
) -> crate::world_api::Handle<crate::world_api::BindableFunction> {
    let world = world.borrow();
    let read = crate::world_api::WorldRead::new(&world);
    let shared = read.shared().unwrap();
    read.find_first_child(shared, name).unwrap().unwrap()
}

fn invoke(
    world: &crate::WorldRef,
    function: crate::world_api::Handle<crate::world_api::BindableFunction>,
    arguments: impl crate::world_api::IntoRemoteArgs,
) -> u64 {
    let mut world = world.borrow_mut();
    crate::world_api::WorldEdit::new(&mut world)
        .invoke_bindable(function, arguments)
        .unwrap()
}

fn answer(world: &crate::WorldRef, call: u64) -> Option<crate::world_api::InvocationResult> {
    let world = world.borrow();
    let (results, _) = crate::world_api::WorldRead::new(&world).invocation_results_since(0);
    results.into_iter().find(|result| result.call == call)
}

#[test]
fn bindable_function_handles_rust_calls() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local double = Instance.new("BindableFunction")
        double.Name = "Double"
        double.Parent = game:GetService("Shared")
        double.OnInvoke = function(n, label)
            return n * 2, label .. "!"
        end
        local bare = Instance.new("BindableFunction")
        bare.Name = "Bare"
        bare.Parent = game:GetService("Shared")
        "#,
        "functions",
    );
    let doubled = invoke(
        &world,
        function_named(&world, "Double"),
        (21.0, "ok".to_owned()),
    );
    let bare = invoke(&world, function_named(&world, "Bare"), ());
    host.step(1.0 / 60.0);
    let doubled = answer(&world, doubled).expect("Double answered");
    assert_eq!(
        doubled.values::<(f64, String)>(),
        Some((42.0, "ok!".to_owned()))
    );
    let bare = answer(&world, bare).expect("Bare answered");
    assert_eq!(
        bare.result,
        Err("BindableFunction has no OnInvoke callback".to_owned())
    );
}

#[test]
fn yielding_invoke_returns_after_resume() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local slow = Instance.new("BindableFunction")
        slow.Name = "Slow"
        slow.Parent = game:GetService("Shared")
        slow.OnInvoke = function(text)
            task.wait(0.2)
            return string.upper(text)
        end
        "#,
        "slow",
    );
    let call = invoke(&world, function_named(&world, "Slow"), ("hi".to_owned(),));
    host.step(1.0 / 60.0);
    assert!(answer(&world, call).is_none(), "still waiting");
    let mut answered = None;
    for _ in 0..30 {
        host.step(1.0 / 60.0);
        if let Some(result) = answer(&world, call) {
            answered = Some(result);
            break;
        }
    }
    assert_eq!(
        answered
            .expect("answered once it returned")
            .values::<(String,)>(),
        Some(("HI".to_owned(),))
    );
}

#[test]
fn failed_invoke_returns_and_logs_error() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
        local broken = Instance.new("BindableFunction")
        broken.Name = "Broken"
        broken.Parent = game:GetService("Shared")
        broken.OnInvoke = function()
            error("no such word")
        end
        "#,
        "broken",
    );
    let call = invoke(&world, function_named(&world, "Broken"), ());
    host.step(1.0 / 60.0);
    let error = answer(&world, call).expect("answered").result.unwrap_err();
    assert!(error.contains("no such word"), "{error}");
    let logged: Vec<String> = host
        .drain_logs()
        .into_iter()
        .map(|log| log.message)
        .collect();
    assert!(
        logged
            .iter()
            .any(|line| line.contains("OnInvoke failed") && line.contains("no such word")),
        "{logged:?}"
    );
}
