use super::SeenObjects;
use super::{run_checked, world_attribute};
use std::collections::HashSet;

use glam::Vec3;

use crate::WorldRef;
use crate::datamodel::RuntimeContext;
use crate::instance::{ClassId, InstanceComponent};
use crate::place;
use crate::reflection::Variant;
use crate::scripting::host::setup::{ScriptHost, ScriptLogLevel};
use crate::scripting::tests::host;
use crate::session::{ContentResponse, DataStoreRequestKind, DataStoreResponse};
use crate::world::World;

#[test]
fn storage_yields_validates_and_retries_updates() {
    let (world, host) = host();
    host.world_ref()
        .borrow_mut()
        .places_mut()
        .set_place_id(1234);
    run_checked(
        &host,
        r#"
            local service = game:GetService("Storage")
            assert(not pcall(function() service:Open("") end))
            assert(not pcall(function() service:Open("scores", "") end))
            local store = service:Open("scores", "season-1")
            assert(not pcall(function() store:Get("") end))
            assert(not pcall(function() store:Get(string.rep("x", 50)) end))
            assert(not pcall(function() store:Set("bad", world) end))

            world:SetAttribute("SI_B12_Storage_Marker", "get-pending")
            assert(store:Get("Tester") == nil)
            world:SetAttribute("SI_B12_Storage_Marker", "set-pending")
            store:Set("Tester", { score = 41, active = true })
            world:SetAttribute("SI_B12_Storage_Marker", "update-pending")
            local transforms = 0
            local updated = store:Update("Tester", function(old)
                transforms = transforms + 1
                return { score = old.score + 1, active = old.active }
            end)
            assert(updated.score == 51 and transforms == 2,
                "a CAS conflict must rerun the transform with the latest value")
            world:SetAttribute("SI_B12_Storage_Marker", "increment-pending")
            assert(store:Increment("Counter", 2) == 2)
            world:SetAttribute("SI_B12_Storage_Marker", "delete-pending")
            store:Delete("Tester")
            world:SetAttribute("SI_B12_Storage_Marker", "complete")
            "#,
        "si-b12-storage",
    );

    let get = world.borrow_mut().drain_data_store_requests();
    assert_eq!(get.len(), 1);
    assert_eq!(get[0].place_id, 1234);
    assert_eq!(get[0].store_name, "scores");
    assert_eq!(get[0].scope, "season-1");
    assert_eq!(get[0].key, "Tester");
    assert!(matches!(get[0].kind, DataStoreRequestKind::Get));
    answer_store(
        &host,
        &world,
        &get[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::Value::Null,
            version: 0,
        }),
    );

    let set = world.borrow_mut().drain_data_store_requests();
    assert_eq!(set.len(), 1);
    assert!(matches!(
        &set[0].kind,
        DataStoreRequestKind::Set { value }
            if value == &serde_json::json!({"score": 41, "active": true})
    ));
    answer_store(
        &host,
        &world,
        &set[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::json!({"score": 41, "active": true}),
            version: 1,
        }),
    );

    let update_get = world.borrow_mut().drain_data_store_requests();
    assert_eq!(update_get.len(), 1);
    answer_store(
        &host,
        &world,
        &update_get[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::json!({"score": 41, "active": true}),
            version: 1,
        }),
    );
    let first_cas = world.borrow_mut().drain_data_store_requests();
    assert!(matches!(
        &first_cas[0].kind,
        DataStoreRequestKind::CompareAndSwap { expected_version: 1, value }
            if value == &serde_json::json!({"score": 42, "active": true})
    ));
    answer_store(
        &host,
        &world,
        &first_cas[0],
        Ok(DataStoreResponse::Conflict {
            value: serde_json::json!({"score": 50, "active": true}),
            version: 2,
        }),
    );
    let retry_cas = world.borrow_mut().drain_data_store_requests();
    assert!(matches!(
        &retry_cas[0].kind,
        DataStoreRequestKind::CompareAndSwap { expected_version: 2, value }
            if value == &serde_json::json!({"score": 51, "active": true})
    ));
    answer_store(
        &host,
        &world,
        &retry_cas[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::json!({"score": 51, "active": true}),
            version: 3,
        }),
    );

    let increment = world.borrow_mut().drain_data_store_requests();
    assert_eq!(increment.len(), 1);
    assert!(matches!(
        increment[0].kind,
        DataStoreRequestKind::Increment { delta: 2 }
    ));
    answer_store(
        &host,
        &world,
        &increment[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::json!(2),
            version: 1,
        }),
    );

    let delete = world.borrow_mut().drain_data_store_requests();
    assert_eq!(delete.len(), 1);
    assert_eq!(delete[0].key, "Tester");
    assert!(matches!(delete[0].kind, DataStoreRequestKind::Delete));
    answer_store(
        &host,
        &world,
        &delete[0],
        Ok(DataStoreResponse::Value {
            value: serde_json::Value::Null,
            version: 4,
        }),
    );

    let world = world.borrow();
    assert!(
        matches!(world_attribute(&world, "SI_B12_Storage_Marker"), Some(Variant::String(value)) if value == "complete")
    );
    assert!(host.drain_logs().is_empty());
}

#[test]
fn asset_preload_deduplicates_and_caches() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local assets = game:GetService("Assets")
            assert(not pcall(function()
                assets:Preload({"not-a-content-id"})
            end))
            -- An instance's content is loaded; the world has none.
            assets:Preload({world})
            assert(not pcall(function()
                assets:Preload({"astassetid://10"})
            end))
            assert(not pcall(function()
                assets:Preload({"https://example.test/hat.png"})
            end))

            world:SetAttribute("SI_B13_Preload_Marker", "queued")
            assert(assets:GetStatus("asset://images/one.png") == Enum.AssetStatus.None)
            assets:Preload({
                "asset://images/one.png",
                "asset://images/two.png",
                "asset://images/one.png",
            })
            world:SetAttribute("SI_B13_Preload_Marker", "complete")
            "#,
        "si-b13-asset-preload",
    );

    let requests = world.borrow_mut().drain_content_requests();
    assert_eq!(
        requests.len(),
        2,
        "duplicate and concurrent ids are coalesced"
    );
    assert_eq!(
        requests
            .iter()
            .map(|request| request.content_id.as_str())
            .collect::<HashSet<_>>(),
        HashSet::from(["asset://images/one.png", "asset://images/two.png"])
    );
    run_checked(
        &host,
        r#"
            local assets = game:GetService("Assets")
            assert(assets:GetStatus("asset://images/one.png") == Enum.AssetStatus.Loading)
            assert(assets:GetStatus("asset://images/two.png") == Enum.AssetStatus.Loading)
            "#,
        "si-b13-live-queue",
    );

    let success = requests
        .iter()
        .find(|request| request.content_id.ends_with("one.png"))
        .unwrap();
    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    png.resize(24, 0);
    world.borrow_mut().complete_content_request(
        success,
        Ok(ContentResponse {
            bytes: png.clone(),
            content_type: Some("image/png".to_owned()),
        }),
    );
    host.resume_content_preloads();
    assert!(
        world
            .borrow_mut()
            .cached_content("asset://images/one.png")
            .is_some_and(|value| value.bytes == png)
    );
    assert!(
        matches!(world_attribute(&world.borrow(), "SI_B13_Preload_Marker"), Some(Variant::String(value)) if value == "queued"),
        "Preload waits for every request, not merely the first"
    );

    let failure = requests
        .iter()
        .find(|request| request.content_id.ends_with("two.png"))
        .unwrap();
    world
        .borrow_mut()
        .complete_content_request(failure, Err("development asset is unavailable".to_owned()));
    host.resume_content_preloads();
    assert!(
        world.borrow_mut().drain_content_requests().is_empty(),
        "cache hits do not refetch"
    );
    assert!(
        matches!(world_attribute(&world.borrow(), "SI_B13_Preload_Marker"), Some(Variant::String(value)) if value == "complete")
    );
    run_checked(
        &host,
        r#"
            local assets = game:GetService("Assets")
            assert(assets:GetStatus("asset://images/one.png") == Enum.AssetStatus.Loaded)
            assert(assets:GetStatus("asset://images/two.png") == Enum.AssetStatus.Failed)
            "#,
        "si-b13-final-status",
    );
    assert!(host.drain_logs().is_empty());
}

#[test]
fn stats_tree_tracks_memory() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local stats = game:GetService("Stats")
            local memory = stats:FindFirstChild("Memory")
            local worldStats = stats:FindFirstChild("World")
            local scripts = stats:FindFirstChild("Scripts")
            assert(memory and worldStats and scripts, "live stat groups exist")

            local luaHeap = memory:FindFirstChild("Lua Heap")
            local resident = memory:FindFirstChild("Process Resident")
            local instances = worldStats:FindFirstChild("Instances")
            assert(luaHeap:GetValue() > 0, "Lua heap is measured")
            assert(resident:GetValue() >= luaHeap:GetValue(), "resident memory includes Lua")
            assert(string.find(luaHeap:GetValueString(), "KB") or string.find(luaHeap:GetValueString(), "MB"), "memory is formatted")
            assert(instances:GetValue() >= 10, "instance count is live")

            local before = stats:GetMemoryUsageMb()
            local allocation = string.rep("x", 2 * 1024 * 1024)
            assert(stats:GetMemoryUsageMb() > before + 1, "Lua allocation changes measured memory")
            assert(stats:GetTotalMemoryUsageMb() >= stats:GetMemoryUsageMb())

            stats:Report("SI-B14", {instances = instances:GetValue(), ok = true}, 100)
            stats:Report("SI-B14", {duplicate = true}, 100)

            world:SetAttribute("SI_B14_Stats_Marker", true)
            "#,
        "si-b14-stats",
    );

    let reports = host.drain_stats_reports();
    assert_eq!(
        reports.len(),
        1,
        "same-category reports are throttled for 10s"
    );
    assert_eq!(reports[0].category, "SI-B14");
    assert_eq!(reports[0].data["ok"], serde_json::json!(true));
    assert!(matches!(
        world_attribute(&world.borrow(), "SI_B14_Stats_Marker"),
        Some(Variant::Bool(true))
    ));
    assert!(host.drain_logs().is_empty());

    host.step(10.0);
    run_checked(
        &host,
        r#"game:GetService("Stats"):Report("SI-B14", {afterThrottle = true}, 100)"#,
        "si-b14-stats-after-throttle",
    );
    let reports = host.drain_stats_reports();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0].data["afterThrottle"], serde_json::json!(true));
}

#[test]
fn gui_service_inset_and_focus() {
    let world = WorldRef::new(World::new_with_context(RuntimeContext::Client));
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    host.set_gui_viewport((1366, 768));
    run_checked(
        &host,
        r#"
            local gui = game:GetService("UI")
            local resolution = gui:GetScreenResolution()
            assert(resolution == Vector2.new(1366, 768), "viewport comes from the embedding display")

            gui:SetGlobalGuiInset(8, 36, 12, 4)
            local topLeft, bottomRight = gui:GetGuiInset()
            assert(topLeft == Vector2.new(8, 36) and bottomRight == Vector2.new(12, 4))

            local first = Instance.new("Frame")
            first.Focusable = true
            local second = Instance.new("TextButton")
            local invalid = Object.block({ Parent = world })

            local gained, lost = 0, 0
            first.FocusLost:Connect(function() lost += 1 end)
            second.Focused:Connect(function() gained += 1 end)
            gui.FocusedObject = first
            gui.FocusedObject = second
            assert(gui.FocusedObject == second)
            assert(gained == 1 and lost == 1)
            assert(not pcall(function() gui.FocusedObject = invalid end))
            gui.KeyboardNavigation = false
            assert(not gui.KeyboardNavigation)
            gui.FocusRingColor = Color.new(1, 0.5, 0)

            local opened, closed = 0, 0
            gui.MenuOpened:Connect(function() opened = opened + 1 end)
            gui.MenuClosed:Connect(function() closed = closed + 1 end)
            gui:SetMenuIsOpen(true)
            gui:SetMenuIsOpen(true)
            assert(gui.MenuIsOpen)
            gui:SetMenuIsOpen(false)
            assert(opened == 1 and closed == 1)
            assert(not pcall(function() gui.MenuIsOpen = true end), "MenuIsOpen is read-only")

            world:SetAttribute("SI_B15_GuiService_Marker", true)
            "#,
        "si-b15-gui-service",
    );
    let errors: Vec<String> = host
        .drain_logs()
        .into_iter()
        .filter(|log| log.level == crate::scripting::ScriptLogLevel::Error)
        .map(|log| log.message)
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));

    let world = world.borrow();
    let gui_id = world.data_model.get_service(ClassId::UI).unwrap();
    let InstanceComponent::UI(gui) = &world.node(gui_id).unwrap().component else {
        panic!("UI component is present");
    };
    assert_eq!(gui.screen_resolution, [1366.0, 768.0]);
    assert_eq!(gui.gui_inset, [8.0, 36.0, 12.0, 4.0]);
    assert!(!gui.keyboard_navigation);
    assert_eq!(gui.focus_ring_color, [1.0, 0.5, 0.0]);
    assert!(matches!(
        world_attribute(&world, "SI_B15_GuiService_Marker"),
        Some(Variant::Bool(true))
    ));
    assert!(host.drain_logs().is_empty());
}

#[test]
fn client_render_step_is_identity_aware() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Client").unwrap();
    run_checked(
        &host,
        r#"
            local Time = game:GetService("Time")
            assert(game:GetService('Network').IsClient)
            assert(not game:GetService('Network').IsServer)
            renderCount = 0
            boundCount = 0
            Time.Render:Connect(function(dt)
                assert(dt > 0)
                renderCount = renderCount + 1
            end)
            _G.binding = Time:BindRender(10, function(dt)
                assert(dt > 0)
                boundCount = boundCount + 1
            end)
            assert(_G.binding.Connected, "a fresh binding is connected")
            assert(not pcall(function() return Time.BindToRenderStep end),
                "BindToRenderStep must be withdrawn")
            "#,
        "render-step",
    );
    for _ in 0..4 {
        host.step_simulation(1.0 / 240.0);
    }
    let globals = host.lua.globals();
    assert_eq!(globals.get::<i64>("renderCount").unwrap(), 0);
    assert_eq!(globals.get::<i64>("boundCount").unwrap(), 0);
    host.render_step(1.0 / 60.0);
    assert_eq!(globals.get::<i64>("renderCount").unwrap(), 1);
    assert_eq!(globals.get::<i64>("boundCount").unwrap(), 1);

    let solo_world = WorldRef::new(World::new());
    let solo = ScriptHost::new(solo_world, "Solo").unwrap();
    solo.allow_local_scripts();
    solo.run(
        r#"
            soloRenderCount = 0
            game:GetService("Time").Render:Connect(function()
                soloRenderCount = soloRenderCount + 1
            end)
            "#,
        "solo-render-step",
    )
    .unwrap();
    solo.step_simulation(1.0 / 240.0);
    solo.render_step(1.0 / 60.0);
    assert_eq!(solo.lua.globals().get::<i64>("soloRenderCount").unwrap(), 1);
}

#[test]
fn core_classes_scriptable_and_persisted() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local camera = world.CurrentCamera
            assert(camera and camera:IsA("Camera"))
            camera.FieldOfView = 82
            camera.Transform = Transform.new(0.28, 0.56, 0.84)
            camera.Focus = Transform.new(1.12, 1.4, 1.68)
            camera.HeadLocked = false
            assert(camera.ViewDistance == 2400)
            camera.ViewDistance = 14000000
            assert(camera.ViewDistance == 280000, "the far plane is held to its range")
            assert(not pcall(function() camera.ViewDistance = 0/0 end))
            camera.ViewDistance = 42000

            local part = Object.block()
            part.Name = "CoreClassesPart"
            part:RemoveComponent(RigidBody)
            part.Parent = world

            local a0 = Instance.new("Object")
            a0.Name = "A0"
            a0.LocalPosition = Vector3.new(1, 0, 0)
            a0.LocalTransform = Transform.fromMatrix(a0.LocalPosition, Vector3.new(0, 1, 0), Vector3.new(1, 0, 0))
            a0.Parent = part
            assert((a0.LocalTransform.XVector - Vector3.new(0, 1, 0)).Magnitude < 1e-5)

            local freeAttachment = Instance.new("Object")
            freeAttachment.Parent = world
            assert(freeAttachment.Parent == world)

            part.Position = Vector3.new(2.8, 5.6, 8.4)
            local carried = Instance.new("Object")
            carried.LocalPosition = Vector3.new(0.28, 0.56, 0.84)
            carried.Parent = part
            local worldPos = carried.Position
            assert(worldPos == Vector3.new(3.08, 6.16, 9.24))
            carried.Locked = true
            part.Position = Vector3.new(11.2, 5.6, 8.4)
            assert(carried.LocalPosition == Vector3.new(0.28, 0.56, 0.84), "a point on the part rides along")
            assert((carried.Position - Vector3.new(11.48, 6.16, 9.24)).Magnitude < 1e-4)

            local a1 = Instance.new("Object")
            a1.Name = "A1"
            a1.LocalPosition = Vector3.new(0, 1, 0)
            a1.Parent = part

            local beam = Instance.new("Beam")
            beam.Name = "Beam"
            beam.Attachment0 = a0
            beam.Attachment1 = a1
            beam.Width0 = 0.14
            beam.Width1 = 0.42
            beam.Texture = "astassetid://beam"
            beam.Parent = part

            local trail = Instance.new("Trail")
            trail.Name = "Trail"
            trail.Attachment0 = a0
            trail.Attachment1 = a1
            trail.Lifetime = 3
            trail.MinLength = 0.07
            trail.Parent = part

            local click = part:AddComponent(Clickable, { MaxActivationDistance = 12.32 })
            click.Clicked:Connect(function() end)

            local prompt = a0:AddComponent(ProximityPrompt)
            prompt.ActionText = "Use"
            prompt.ObjectText = "Panel"
            prompt.HoldDuration = 0.4
            prompt.MaxActivationDistance = 3.36
            prompt.Triggered:Connect(function() end)
            assert(prompt.Object == a0)

            local event = Instance.new("BindableEvent")
            event.Parent = game:GetService("Shared")
            eventCount = 0
            event.Event:Connect(function(a, b)
                eventCount = eventCount + a + b
            end)
            event:Fire(2, 5)
            assert(eventCount == 7)

            local fn = Instance.new("BindableFunction")
            fn.Parent = game:GetService("Shared")
            fn.OnInvoke = function(a, b)
                return a * b, "ok"
            end
            local product, status = fn:Invoke(6, 7)
            assert(product == 42 and status == "ok")
            "#,
        "core-classes",
    );

    let saved = place::save_place(world.borrow().instances()).unwrap();
    let loaded = place::load_place(&saved).unwrap();
    assert!(
            loaded
                .iter()
                .any(|node| node.class == ClassId::Camera
                    && matches!(&node.component, InstanceComponent::Camera(camera) if (camera.field_of_view - 82.0).abs() < 0.001 && !camera.head_locked && camera.view_distance == 42_000.0))
        );
    assert!(
            loaded
                .iter()
                .any(|node| node.class == ClassId::Object
                    && matches!(&node.component, InstanceComponent::Object(frame) if frame.geometry.is_none() && (frame.frame.position.x - 1.0).abs() < 0.001))
        );
    assert!(
            loaded
                .iter()
                .any(|node| node.class == ClassId::Beam
                    && matches!(&node.component, InstanceComponent::Beam(beam) if (beam.width1 - 0.42).abs() < 0.001 && beam.texture == "astassetid://beam"))
        );
    assert!(
            loaded
                .iter()
                .any(|node| node.class == ClassId::Trail
                    && matches!(&node.component, InstanceComponent::Trail(trail) if (trail.lifetime - 3.0).abs() < 0.001))
        );
    assert!(
            loaded.iter().any(|node| matches!(&node.component, InstanceComponent::Object(object)
                if object.clickable().is_some_and(|click| (click.max_activation_distance - 12.32).abs() < 0.001)))
        );
    assert!(
            loaded.iter().any(|node| matches!(&node.component, InstanceComponent::Object(object)
                if object.proximity_prompt().is_some_and(|prompt| prompt.action_text == "Use" && prompt.object_text == "Panel")))
        );
}

#[test]
fn server_showcase_boots() {
    let (world, host) = host();
    host.run(
        include_str!("../../../../../tests/places/server-showcase.astra"),
        "server-showcase",
    )
    .unwrap();
    host.step(1.0 / 60.0);

    let world = world.borrow();
    let storage = world
        .data_model
        .get_service(ClassId::Shared)
        .expect("Shared should exist");
    assert!(
        world
            .instances()
            .find_first_child(storage, "ReviewRemoteEvent", false)
            .is_some(),
        "showcase should publish its RemoteEvent endpoint"
    );
    assert!(
        world
            .instances()
            .find_first_child(storage, "ReviewRemoteFunction", false)
            .is_some(),
        "showcase should publish its RemoteFunction endpoint"
    );
    for class in [
        ClassId::Camera,
        ClassId::Object,
        ClassId::Beam,
        ClassId::Trail,
        ClassId::BindableEvent,
        ClassId::BindableFunction,
    ] {
        assert!(
            world.instances().iter().any(|node| node.class == class),
            "showcase should instantiate {}",
            class.name()
        );
    }
}

#[test]
fn services_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local text = game:GetService("Text")
            local textSize = text:GetTextSize("Asterune", 24, Enum.FontWeight.Regular, Vector2.new(200, 100))
            assert(textSize.X > 0 and textSize.Y >= 24)

            assert(not pcall(function() return game:GetService("GameSettings") end))

            local stats = game:GetService("Stats")
            assert(stats:GetMemoryUsageMb() > 0 and stats:GetTotalMemoryUsageMb() >= stats:GetMemoryUsageMb())
            local statChildren = stats:GetChildren()
            assert(#statChildren >= 4)
            statChildren[1].Value = 12
            assert(statChildren[1].StringValue == "12")
            statChildren[1].StringValue = "12 ms"
            assert(statChildren[1].StringValue == "12 ms")

            local assets = game:GetService("Assets")
            assets:Preload({})
            assert(assets:GetStatus("astassetid://999") == Enum.AssetStatus.None)
            assert(not pcall(function()
                return game:GetService("ContentProvider")
            end), "ContentProvider must not resolve")
            assert(not pcall(function()
                return game:GetService("InsertService")
            end), "InsertService must not resolve")

            assert(not pcall(function()
                return game:GetService("JointsService")
            end), "JointsService must not resolve")
            local part = Object.block({ Parent = world })

            local Animations = game:GetService("Animations")
            local sequence = Instance.new("KeyframeSequence")
            local key = Animations:Register(sequence)
            assert(key == "clip://1", key)
            assert(Animations:Clip(key) == sequence)
            assert(Animations:Register(sequence, "swing") == "clip://swing")
            assert(Animations:Clip("clip://swing") == sequence)
            assert(Animations:Clip("clip://nothing") == nil)
            local listed = Animations:Clips()
            assert(#listed == 2 and listed[1] == "clip://1" and listed[2] == "clip://swing")
            assert(Animations:Unregister("clip://swing") == true)
            assert(Animations:Unregister("clip://swing") == false)
            assert(not pcall(function() Animations:Register(sequence, "has space") end))
            assert(not pcall(function() Animations:Register(part) end), "a clip is a KeyframeSequence")
            assert(not pcall(function() return game:GetService("KeyframeSequenceProvider") end))

            assert(not pcall(function()
                return game:GetService("TimerService")
            end), "TimerService must not resolve")
            world:SetAttribute("ServicesTimerFired", false)
            task.delay(0, function()
                world:SetAttribute("ServicesTimerFired", true)
            end)

            assert(game:GetService("Stats") ~= nil, "reporting is not gated")

            assert(not pcall(function() return Instance.new("CustomEvent") end))
            assert(not pcall(function() return Instance.new("CustomEventReceiver") end))
            local bindable = Instance.new("BindableEvent", part)
            local lastValue = 0
            bindable.Event:Connect(function(value)
                lastValue = value
            end)
            bindable:Fire(0.42)
            assert(math.abs(lastValue - 0.42) < 0.001)
            world:SetAttribute("ServicesComplete", true)
            "#,
        "core-services",
    );
    host.step(1.0 / 60.0);

    let world = world.borrow();
    let marker =
        world_attribute(&world, "ServicesTimerFired").expect("task.delay marker should exist");
    assert!(
        matches!(&marker, Variant::Bool(true)),
        "task.delay should resume the delayed callback"
    );
    let complete = world_attribute(&world, "ServicesComplete")
        .expect("service script should run to completion");
    assert!(
        matches!(&complete, Variant::Bool(true)),
        "service script completion marker should be true"
    );
}

#[test]
fn value_types_and_enums_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            assert(Enum.VibrationMotor.None.Value == 4)

            local range = NumberRange.new(3, 7)
            assert(range.Min == 3 and range.Max == 7)
            assert(not pcall(function()
                NumberRange.new(7, 3)
            end))

            local numberSeq = NumberSequence.new({
                NumberSequenceKeypoint.new(0, 2, 0.5),
                NumberSequenceKeypoint.new(1, 6, 1.5),
            })
            assert(numberSeq.Keypoints[1].Envelope == 0.5)
            assert(numberSeq:Evaluate(0.25) == 3)

            local colorSeq = ColorSequence.new({
                ColorSequenceKeypoint.new(0, Color.new(1, 0, 0)),
                ColorSequenceKeypoint.new(1, Color.new(0, 0, 1)),
            })
            assert(math.abs(colorSeq:Evaluate(0.5).R - 0.5) < 0.001)

            local region = Region2.new(Vector2.new(-4, -2), Vector2.new(8, 6))
            assert(region.Min.X == -4 and region.Max.Y == 6)

            local sequence = Instance.new("KeyframeSequence", world)
            local keyframe = Instance.new("Keyframe")
            local pose = Instance.new("Pose")
            pose.Name = "Torso"
            assert(pose:IsA("Pose") and pose.Weight == 1 and pose.MaskWeight == 0)
            pose.Transform = Transform.new(1, 2, 3)
            pose.Weight = 0.75
            pose.MaskWeight = 0.25

            local subPose = Instance.new("Pose")
            subPose.Name = "Left Arm"
            pose:AddSubPose(subPose)
            assert(#pose:GetSubPoses() == 1 and pose:GetSubPoses()[1] == subPose)
            pose:RemoveSubPose(subPose)
            assert(#pose:GetSubPoses() == 0)
            pose:AddSubPose(subPose)

            sequence:AddKeyframe(keyframe)
            keyframe:AddPose(pose)
            assert(#keyframe:GetPoses() == 1 and keyframe:GetPoses()[1] == pose)
            assert(not pcall(function()
                Instance.new("Pose", world)
            end))

            world:SetAttribute("ValueTypesComplete", true)
            "#,
        "value-types",
    );

    let world_ref = world.borrow();
    let complete = world_attribute(&world_ref, "ValueTypesComplete")
        .expect("value types script should run to completion");
    assert!(
        matches!(&complete, Variant::Bool(true)),
        "value types completion marker should be true"
    );
    let saved = place::save_place(world_ref.instances()).unwrap();
    drop(world_ref);

    let loaded = place::load_place(&saved).unwrap();
    let pose = loaded
        .iter()
        .find(|node| node.name == "Torso" && node.class == ClassId::Pose)
        .expect("Pose should survive place round trip");
    let InstanceComponent::Pose(pose) = &pose.component else {
        panic!("Pose component should survive place round trip");
    };
    assert!((pose.position - Vec3::new(1.0, 2.0, 3.0)).length() < 0.001);
    assert!((pose.weight - 0.75).abs() < 0.001);
    assert!((pose.mask_weight - 0.25).abs() < 0.001);
}

#[test]
fn audio_dsp_effects_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local sound = Instance.new("Sound", world)
            local group = Instance.new("SoundGroup", world)

            local chorus = Instance.new("ChorusSoundEffect", sound)
            assert(chorus:IsA("SoundEffect") and chorus.Enabled == true)
            assert(chorus.Depth == 0.5 and chorus.Rate == 0.5 and chorus.Mix == 0.5)
            chorus.Depth = 0.75
            chorus.Rate = 1.25
            chorus.Mix = 0.35
            chorus.Priority = 4
            chorus.Enabled = false

            local echo = Instance.new("EchoSoundEffect", sound)
            assert(echo.Delay == 1 and echo.Feedback == 0.5)
            echo.Delay = 0.2
            echo.Decay = 0.7
            echo.DryLevel = -3
            echo.WetLevel = -6
            echo.Feedback = 0.4

            local equalizer = Instance.new("EqualizerSoundEffect", group)
            equalizer.LowGain = -4
            equalizer.MidGain = 2
            equalizer.HighGain = 6
            equalizer.LowFrequency = 250
            equalizer.MidFrequency = 1250
            equalizer.HighFrequency = 7000

            local flange = Instance.new("FlangeSoundEffect", sound)
            assert(flange.Depth == 1 and flange.Rate == 1)
            flange.Depth = 0.8
            flange.Rate = 1.5
            flange.Mix = 0.45

            local pitch = Instance.new("PitchShiftSoundEffect", sound)
            assert(pitch.Octave == 1)
            pitch.Octave = 1.5

            local tremolo = Instance.new("TremoloSoundEffect", sound)
            assert(tremolo.Depth == 0.5 and tremolo.Duty == 0.5 and tremolo.Frequency == 5)
            tremolo.Depth = 0.6
            tremolo.Duty = 0.4
            tremolo.Frequency = 8

            local distortion = Instance.new("DistortionSoundEffect", sound)
            distortion.Drive = 0.9
            distortion.Tone = 0.65
            distortion.Mix = 0.5

            local compressor = Instance.new("CompressorSoundEffect", group)
            assert(compressor.Threshold == -20 and compressor.Ratio == 2)
            compressor.Threshold = -18
            compressor.Ratio = 3
            compressor.Attack = 0.03
            compressor.Release = 0.25
            compressor.GainMakeup = 5

            assert(not pcall(function()
                Instance.new("EchoSoundEffect", world)
            end))
            assert(not pcall(function()
                return chorus.Delay
            end))

            world:SetAttribute("AudioDspComplete", true)
            "#,
        "audio-dsp",
    );

    let world_ref = world.borrow();
    let complete = world_attribute(&world_ref, "AudioDspComplete")
        .expect("audio DSP script should run to completion");
    assert!(
        matches!(&complete, Variant::Bool(true)),
        "audio DSP completion marker should be true"
    );
    let chorus = world_ref
        .instances()
        .iter()
        .find(|node| node.class == ClassId::ChorusSoundEffect)
        .expect("ChorusSoundEffect should exist");
    let InstanceComponent::SoundEffect(effect) = &chorus.component else {
        panic!("ChorusSoundEffect should use SoundEffect component");
    };
    assert!(!effect.enabled);
    assert_eq!(effect.priority, 4);
    assert!((effect.depth - 0.75).abs() < 0.001);

    let registry = &world_ref.data_model.reflection;
    assert!(registry.member("EchoSoundEffect", "WetLevel").is_some());
    assert!(
        registry
            .member("CompressorSoundEffect", "GainMakeup")
            .is_some()
    );

    let saved = place::save_place(world_ref.instances()).unwrap();
    drop(world_ref);

    let loaded = place::load_place(&saved).unwrap();
    let compressor = loaded
        .iter()
        .find(|node| node.class == ClassId::CompressorSoundEffect)
        .expect("CompressorSoundEffect should survive place round trip");
    let InstanceComponent::SoundEffect(effect) = &compressor.component else {
        panic!("CompressorSoundEffect should keep SoundEffect component");
    };
    assert!((effect.threshold + 18.0).abs() < 0.001);
    assert!((effect.ratio - 3.0).abs() < 0.001);
    assert!((effect.gain_makeup - 5.0).abs() < 0.001);
}

#[test]
fn audio_dsp_showcase_boots() {
    let (world, host) = host();
    host.run(
        include_str!("../../../../../tests/places/audio-dsp-showcase.astra"),
        "audio-dsp-showcase",
    )
    .unwrap();

    let world = world.borrow();
    let Some(crate::reflection::Variant::String(value)) = world
        .instances()
        .attribute(world.world_root_id(), "AudioDspShowcaseReady")
    else {
        panic!("showcase should publish its ready marker");
    };
    assert!(value.contains("Compressor"));
    let effect_count = world
        .instances()
        .iter()
        .filter(|node| node.class.is_a("SoundEffect"))
        .count();
    assert!(
        effect_count >= 8,
        "showcase should create every audio DSP effect"
    );
    assert!(
        world
            .instances()
            .iter()
            .any(|node| node.name == "Effect Toggle Beacon"),
        "showcase should create the effect-chain toggle marker"
    );
    let click_detectors = world
        .instances()
        .iter()
        .filter(|node| {
            matches!(
                &node.component,
                InstanceComponent::Object(object)
                    if object.clickable().is_some_and(|click| (click.max_activation_distance - 32.0).abs() < 0.001)
            )
        })
        .count();
    assert_eq!(
        click_detectors, 7,
        "showcase should make each audition pad Clickable"
    );
    let auto_playing = world
        .instances()
        .iter()
        .filter(|node| {
            matches!(
                &node.component,
                InstanceComponent::Sound(sound) if sound.is_playing || sound.play_count > 0
            )
        })
        .count();
    assert_eq!(
        auto_playing, 0,
        "showcase sounds should be opt-in via clicks"
    );
}

#[cfg(feature = "navigation")]
#[test]
fn value_type_showcase_boots() {
    let (world, host) = host();
    host.run(
        include_str!("../../../../../tests/places/value-types-showcase.astra"),
        "value-types-showcase",
    )
    .unwrap();
    host.finish_navigation();

    let world = world.borrow();
    let Some(crate::reflection::Variant::String(value)) = world
        .instances()
        .attribute(world.world_root_id(), "ValueTypesShowcaseReady")
    else {
        panic!("showcase should publish its ready marker");
    };
    assert!(value.contains("Vector3int16"));
    let runner = world
        .seen()
        .find(|part| part.name == "PathWaypoint Runner")
        .expect("showcase should create its animated path runner");
    assert!(
        !runner.can_collide,
        "animated runner should not carry players through its exhibit loop"
    );
    let title = world
        .seen()
        .find(|part| part.name == "Value Type Title")
        .expect("showcase should create its title panel");
    assert!(
        title.position.z > -5.0,
        "title panel should stay in front of spawn instead of occluding the follow camera"
    );
}

#[test]
fn render_services_api() {
    let (world, host) = host();
    run_checked(
        &host,
        r#"
            local gui = game:GetService("UI")

            local a = Object.block({ Parent = world })
            a.Name = "A"
            a:RemoveComponent(RigidBody)
            a.Position = Vector3.new(0, 10, 0)
            a:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)

            local b = Object.block({ Parent = world })
            b.Name = "B"
            b:RemoveComponent(RigidBody)
            b.Position = Vector3.new(2, 10, 0)
            b:GetComponent(Geometry).Size = Vector3.new(4, 4, 4)

            assert(not pcall(function()
                return game:GetService("GeometryService")
            end), "GeometryService must not resolve")
            assert(game:FindService("GeometryService") == nil)

            assert(not pcall(function() return gui.CreateListView end),
                "CreateListView must be withdrawn")
            local list = Instance.new("ScrollingFrame")
            list.Parent = Instance.new("ScreenGui")
            list:AddComponent(Layout, { Flow = Enum.Flow.Column })
            for _, name in ipairs({"Builder", "Runner", "Guest"}) do
                local row = Instance.new("TextLabel")
                row.Text = name
                row.Parent = list
            end
            assert(#list:GetChildren() == 3, "a list is a frame with a Layout, and its rows")

            b.Position = Vector3.new(4, 10, 0)
            local weld = Instance.new("Weld", a)
            weld.Object0 = a
            weld.Object1 = b
            assert(weld.Object0 == a and weld.Object1 == b)

            world:SetAttribute("RenderPolishComplete", true)
            "#,
        "render-polish",
    );

    let world_ref = world.borrow();
    let complete = world_attribute(&world_ref, "RenderPolishComplete")
        .expect("render polish script should run to completion");
    assert_eq!(
        complete,
        Variant::Bool(true),
        "render polish script completion marker should be true"
    );
}

#[test]
fn instruction_budget_kills_infinite_loop() {
    let (world, host) = host();
    host.set_instruction_budget(100_000);
    host.run("while true do end", "runaway").unwrap();

    let logs = host.drain_logs();
    assert!(
        logs.iter()
            .any(|log| log.level == ScriptLogLevel::Error
                && log.message.contains("Game script timeout")),
        "runaway loop should abort with the reference timeout message, got: {logs:?}"
    );

    run_checked(
        &host,
        r#"
            world:SetAttribute("InstructionBudgetSurvivorComplete", true)
            "#,
        "runaway-survivor",
    );
    let world_ref = world.borrow();
    let complete = world_attribute(&world_ref, "InstructionBudgetSurvivorComplete")
        .expect("runtime should survive a killed runaway loop");
    assert!(
        matches!(complete, Variant::Bool(true)),
        "post-runaway marker should be set"
    );
}

#[test]
fn memory_budget_aborts_oversized_allocation() {
    let (_world, host) = host();
    let limit = host.used_memory() + 16 * 1024 * 1024;
    host.set_state_memory_limit(limit).unwrap();
    host.run("local huge = string.rep(\"x\", 64 * 1024 * 1024)", "oom")
        .unwrap();

    let logs = host.drain_logs();
    assert!(
        logs.iter().any(|log| log.level == ScriptLogLevel::Error
            && log.message.to_lowercase().contains("memory")),
        "oversized allocation should abort with a memory error, got: {logs:?}"
    );

    host.set_state_memory_limit(0).unwrap();
    run_checked(
        &host,
        r#"
            world:SetAttribute("MemoryBudgetSurvivorComplete", true)
            "#,
        "oom-survivor",
    );
    let world_ref = _world.borrow();
    assert!(
        world_attribute(&world_ref, "MemoryBudgetSurvivorComplete").is_some(),
        "runtime should survive a memory-limited allocation failure"
    );
}

#[test]
fn invoke_server_yields_until_reply() {
    let world = WorldRef::new(World::new());
    let host = ScriptHost::new_client(world.clone(), "Test").unwrap();
    run_checked(
        &host,
        r#"
            rf = Instance.new("RemoteFunction")
            rf.Name = "Rf"
            rf.Parent = world
            local sum = rf:InvokeServer(5, 6)
            world:SetAttribute("InvokeServerResult", sum)
            "#,
        "invoke-server",
    );

    {
        let w = world.borrow();
        assert!(
            world_attribute(&w, "InvokeServerResult").is_none(),
            "InvokeServer must yield before the reply arrives"
        );
    }

    let messages = host.drain_remote_messages();
    assert_eq!(messages.len(), 1, "one function invocation queued");
    let message = &messages[0];
    assert!(message.function, "the invoke is flagged as a function call");
    assert_eq!(message.player_id, None, "InvokeServer targets the server");
    assert_ne!(message.call_id, 0, "a call id was allocated");
    assert_eq!(message.arguments.len(), 2, "both arguments were forwarded");

    host.complete_remote_invocation(
        message.call_id,
        Ok(vec![asterune_game_protocol::RemoteValue::Number(11.0)]),
    );

    let w = world.borrow();
    let complete = world_attribute(&w, "InvokeServerResult")
        .expect("InvokeServer coroutine resumes once the reply arrives");
    assert!(
        complete
            .as_number()
            .is_some_and(|v| (v - 11.0).abs() < 1e-6),
        "the invoke returns the replied value, got {complete:?}"
    );
}

fn answer_store(
    host: &crate::scripting::ScriptHost,
    world: &crate::WorldRef,
    request: &crate::session::DataStoreRequestMessage,
    result: Result<crate::session::DataStoreResponse, String>,
) {
    world
        .borrow_mut()
        .complete_data_store_request(request.call_id, result);
    host.resume_data_stores();
}
